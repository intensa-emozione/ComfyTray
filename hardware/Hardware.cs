using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;
using LibreHardwareMonitor.Hardware;

internal static class Hardware
{
    const string Panel = "ComfyTray.Secondary";
    const uint CpuMessage = 0x8003, GpuMessage = 0x8004;

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindow(string cls, string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool PostMessage(IntPtr hwnd, uint message, UIntPtr value, IntPtr extra);

    static IntPtr Target()
    {
        IntPtr panel = FindWindow(Panel, null);
        for (IntPtr bar = IntPtr.Zero; panel == IntPtr.Zero; )
        {
            bar = FindWindowEx(IntPtr.Zero, bar, "Shell_SecondaryTrayWnd", null);
            if (bar == IntPtr.Zero) break;
            panel = FindWindowEx(bar, IntPtr.Zero, Panel, null);
        }
        return panel;
    }

    static int Rank(string name, bool cpu)
    {
        if (!cpu) return name == "GPU Core" ? 2 : name == "GPU Hot Spot" ? 1 : 0;
        if (name == "CPU Package" || name == "Core (Tctl/Tdie)" || name == "Core (Tdie)") return 4;
        if (name == "Core (Tctl)" || name == "Core Max") return 3;
        if (name.Contains("Distance") || name.Contains("TjMax")) return 0;
        if (name.StartsWith("CPU Core") || name.StartsWith("Core #") || name == "CPU Cores") return 2;
        return name.StartsWith("CCD") || name == "Core Average" || name == "CPU" ? 1 : 0;
    }

    static int PackageDeciwatts(IHardware device)
    {
        foreach (ISensor sensor in device.Sensors)
        {
            if (sensor.SensorType != SensorType.Power || !sensor.Value.HasValue) continue;
            if (sensor.Name != "Package" && sensor.Name != "CPU Package") continue;
            float watts = sensor.Value.Value;
            if (watts > 0 && watts <= 1000)
                return (int)Math.Round(watts * 10, MidpointRounding.AwayFromZero);
        }
        return 0;
    }

    // Same device and update as the temperature. Zero fields are unavailable.
    static long GpuDetails(IHardware device)
    {
        long load = 0, mhz = 0, power = 0, used = -1, total = 0;
        foreach (ISensor s in device.Sensors)
        {
            if (!s.Value.HasValue) continue;
            double v = s.Value.Value;
            if (!(v >= 0 && v < 1000000)) continue;
            if (s.SensorType == SensorType.Load && s.Name == "GPU Core" && v <= 100)
                load = 1 + (long)Math.Round(v);
            if (s.SensorType == SensorType.Clock && s.Name == "GPU Core" && v <= 8191)
                mhz = (long)Math.Round(v);
            if (s.SensorType == SensorType.Power && v <= 1638 &&
                (s.Name == "GPU Package" || s.Name == "GPU Board Power" || s.Name == "GPU Power"))
                power = (long)Math.Round(v * 10);
            if (s.SensorType == SensorType.SmallData && v <= 65534)
            {
                if (s.Name == "GPU Memory Used") used = (long)Math.Round(v / 2);
                if (s.Name == "GPU Memory Total") total = (long)Math.Round(v / 2);
            }
        }
        if (used < 0 || used > total) total = used = 0;
        return load | (mhz << 7) | (power << 20) | (used << 34) | (total << 49);
    }

    static int Read(IHardware device, bool cpu)
    {
        device.Update();
        int best = 0, temperature = 0;
        foreach (ISensor sensor in device.Sensors)
        {
            if (sensor.SensorType != SensorType.Temperature || !sensor.Value.HasValue) continue;
            int rank = Rank(sensor.Name, cpu);
            if (rank == 0 || rank < best) continue;
            double value = Math.Round(sensor.Value.Value, MidpointRounding.AwayFromZero);
            if (!(value >= 1 && value <= 125)) continue;
            temperature = rank > best ? (int)value : Math.Max(temperature, (int)value);
            best = rank;
        }
        return temperature;
    }

    static int Sample(Computer computer, IntPtr panel, bool probe, bool gpuOnly, bool powerReady)
    {
        int cpu = 0, gpu = 0, power = 0;
        long details = 0;
        foreach (IHardware device in computer.Hardware)
        {
            HardwareType type = device.HardwareType;
            bool processor = type == HardwareType.Cpu;
            if (!processor && type != HardwareType.GpuIntel && type != HardwareType.GpuAmd &&
                type != HardwareType.GpuNvidia) continue;
            try
            {
                int t = Read(device, processor);
                if (processor && t > cpu)
                {
                    cpu = t;
                    if (!gpuOnly && powerReady) power = PackageDeciwatts(device);
                }
                if (!processor && t > gpu)
                {
                    details = GpuDetails(device);
                    gpu = t;
                }
                if (probe) Console.WriteLine("{0}: {1} {2}", type, device.Name, t == 0 ? "N/A" : t + " C");
            }
            catch (Exception ex)
            {
                if (probe) Console.WriteLine("{0}: {1}", type, ex.Message);
            }
        }
        if (probe && power != 0) Console.WriteLine("CPU package: {0}.{1} W", power / 10, power % 10);
        if (probe) return (cpu == 0 && !gpuOnly ? 1 : 0) | (gpu == 0 ? 2 : 0);
        if (!gpuOnly && cpu > 0) PostMessage(panel, CpuMessage, (UIntPtr)cpu, (IntPtr)(-power));
        if (gpu > 0) PostMessage(panel, GpuMessage, (UIntPtr)gpu, (IntPtr)details);
        return 0;
    }

    static int Main(string[] args)
    {
        bool probe = Array.IndexOf(args, "--probe") >= 0;
        bool gpuOnly = Array.IndexOf(args, "--gpu-only") >= 0;
        Computer computer = null;
        try
        {
            while (true)
            {
                Stopwatch timer = Stopwatch.StartNew();
                IntPtr panel = probe ? IntPtr.Zero : Target();
                if (probe || panel != IntPtr.Zero)
                {
                    bool powerReady = computer != null;
                    if (computer == null)
                    {
                        // LHM also requires CPU enumeration to discover Intel GPUs.
                        computer = new Computer { IsCpuEnabled = true, IsGpuEnabled = true };
                        computer.Open();
                        if (probe && !gpuOnly)
                        {
                            foreach (IHardware device in computer.Hardware)
                                if (device.HardwareType == HardwareType.Cpu) device.Update();
                            Thread.Sleep(500);
                            powerReady = true;
                        }
                    }
                    int result = Sample(computer, panel, probe, gpuOnly, powerReady);
                    if (probe) return result;
                }
                else if (computer != null)
                {
                    computer.Close();
                    computer = null;
                }
                int remaining = 2000 - (int)timer.ElapsedMilliseconds;
                Thread.Sleep(remaining > 0 ? remaining : 2000);
            }
        }
        catch (Exception ex)
        {
            if (probe) Console.WriteLine(ex);
            return 4;
        }
        finally
        {
            if (computer != null) computer.Close();
        }
    }
}

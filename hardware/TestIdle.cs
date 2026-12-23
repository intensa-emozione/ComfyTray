using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

// Launch the real executable on a new, invisible desktop with no ComfyTray windows.
class TestIdle
{
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Startup
    {
        public int size;
        public string reserved, desktop, title;
        public int x, y, width, height, cols, rows, fill, flags;
        public short show, length;
        public IntPtr bytes, input, output, error;
    }
    struct Info { public IntPtr process, thread; public int pid, tid; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr security);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern bool CreateProcess(string file, string command, IntPtr process, IntPtr thread,
        bool inherit, int flags, IntPtr env, string dir, ref Startup startup, out Info info);

    static int Main()
    {
        Startup startup = new Startup { size = Marshal.SizeOf(typeof(Startup)), desktop = Guid.NewGuid().ToString("N") };
        IntPtr desktop = CreateDesktop(startup.desktop, IntPtr.Zero, IntPtr.Zero, 0, 0x1ff, IntPtr.Zero);
        if (desktop == IntPtr.Zero) return 1;
        try
        {
            Info info;
            string exe = AppDomain.CurrentDomain.BaseDirectory + @"dist\ComfyTrayHardware.exe";
            if (!CreateProcess(exe, null, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref startup, out info)) return 2;
            CloseHandle(info.thread);
            CloseHandle(info.process);
            using (Process p = Process.GetProcessById(info.pid))
            {
                try
                {
                    Thread.Sleep(1500);
                    TimeSpan before = p.TotalProcessorTime;
                    Thread.Sleep(12000);
                    p.Refresh();
                    double ms = (p.TotalProcessorTime - before).TotalMilliseconds;
                    Console.WriteLine("Idle 12 s: CPU {0} ms, private {1} KiB, WS {2} KiB",
                        ms, p.PrivateMemorySize64 / 1024, p.WorkingSet64 / 1024);
                    return ms < 120 ? 0 : 3;
                }
                finally { if (!p.HasExited) { p.Kill(); p.WaitForExit(); } }
            }
        }
        finally { CloseDesktop(desktop); }
    }
}

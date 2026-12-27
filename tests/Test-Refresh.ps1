param([ValidateRange(1,10000)][int]$Rounds = 50)
$ErrorActionPreference = 'Stop'
if (-not ('RefreshTest' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;

public static class RefreshTest {
    struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    static IntPtr FindPanel(string cls) {
        IntPtr bar = FindWindow(cls == "ComfyTray.Battery" ? "Shell_TrayWnd" : "Shell_SecondaryTrayWnd", null);
        IntPtr child = bar == IntPtr.Zero ? IntPtr.Zero : FindWindowExW(bar, IntPtr.Zero, cls, null);
        return child != IntPtr.Zero ? child : FindWindow(cls, null);
    }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr process, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, UIntPtr wp, IntPtr lp,
                                           uint flags, uint timeout, out UIntPtr result);

    static uint Owner(IntPtr hwnd, string cls) {
        uint pid;
        if (hwnd == IntPtr.Zero || GetWindowThreadProcessId(hwnd, out pid) == 0)
            throw new Exception("Window missing: " + cls);
        return pid;
    }

    static Rect Check(Process p, IntPtr hwnd, string cls) {
        Rect r;
        if (p.HasExited || FindPanel(cls) != hwnd || Owner(hwnd, cls) != p.Id ||
            !IsWindowVisible(hwnd) || !GetWindowRect(hwnd, out r) ||
            r.Right <= r.Left || r.Bottom <= r.Top)
            throw new Exception("Window lost, replaced, hidden or invalid: " + cls);
        return r;
    }

    static int Gdi(Process p) {
        int count = (int)GetGuiResources(p.Handle, 0);
        if (count <= 0) throw new Exception("Cannot read GDI object count.");
        return count;
    }

    public static string Run(int rounds) {
        string[] names = { "ComfyTray.Battery", "ComfyTray.Secondary" };
        IntPtr[] windows = Array.ConvertAll(names, cls => FindPanel(cls));
        using (Process p = Process.GetProcessById((int)Owner(windows[0], names[0]))) {
            if (!String.Equals(p.MainModule.ModuleName, "ComfyTray.exe", StringComparison.OrdinalIgnoreCase))
                throw new Exception("Unexpected owner: " + p.MainModule.ModuleName);
            Rect[] initial = new Rect[2];
            for (int i = 0; i < 2; i++) initial[i] = Check(p, windows[i], names[i]);
            int before = Gdi(p);
            for (int round = 1; round <= rounds; round++) {
                for (int i = 0; i < 2; i++) {
                    Check(p, windows[i], names[i]);
                    UIntPtr result;
                    // WM_SETTINGCHANGE; SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT
                    if (SendMessageTimeout(windows[i], 0x001A, UIntPtr.Zero, IntPtr.Zero,
                                           0x22, 2000, out result) == IntPtr.Zero)
                        throw new Exception("Refresh failed: " + names[i] + ", round " + round);
                    Rect r = Check(p, windows[i], names[i]);
                    // Readings can change the width of these right-aligned windows.
                    if (r.Right != initial[i].Right || r.Top != initial[i].Top || r.Bottom != initial[i].Bottom)
                        throw new Exception("Bounds changed: " + names[i] + ", round " + round);
                }
            }
            // Let the coalesced WM_SETTINGCHANGE timer and geometry scan run.
            System.Threading.Thread.Sleep(450);
            for (int i = 0; i < 2; i++) Check(p, windows[i], names[i]);
            int after = Gdi(p);
            if (after - before > 10) throw new Exception("GDI growth: " + before + " -> " + after);
            return "PASS: " + rounds + " settings notifications per window; GDI: " + before + " -> " + after;
        }
    }
}
'@
}
[RefreshTest]::Run($Rounds)

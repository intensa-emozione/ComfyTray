$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TaskbarOrder {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string name, IntPtr title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, IntPtr title);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int w, int h, uint flags);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd, uint cmd);
    public static bool TopVisibleChild(IntPtr overlay, IntPtr bar) {
        if (GetAncestor(overlay, 1) != bar || !IsWindowVisible(overlay)) return false;
        // GW_HWNDPREV walks only siblings above the panel.
        for (IntPtr h = GetWindow(overlay, 3); h != IntPtr.Zero; h = GetWindow(h, 3))
            if (IsWindowVisible(h)) return false;
        return true;
    }
    public static bool Above(IntPtr overlay, IntPtr bar) {
        for (int i=0; i<512 && bar!=IntPtr.Zero; i++) {
            bar=GetWindow(bar,3);
            if (bar==overlay) return IsWindowVisible(overlay);
        }
        return false;
    }
}
'@
function Test-Order($panel, $shell) {
    $bar=[TaskbarOrder]::FindWindow($shell,[IntPtr]::Zero)
    if ($bar -eq [IntPtr]::Zero) { throw "$shell unavailable" }
    $overlay=[TaskbarOrder]::FindWindowExW($bar,[IntPtr]::Zero,$panel,[IntPtr]::Zero)
    $child=$overlay -ne [IntPtr]::Zero
    if (!$child) { $overlay=[TaskbarOrder]::FindWindow($panel,[IntPtr]::Zero) }
    if (![TaskbarOrder]::IsWindowVisible($overlay)) { throw "$panel unavailable" }
    # Raise Explorer without sending clicks to the user's taskbar buttons.
    if (![TaskbarOrder]::SetWindowPos($bar,[IntPtr](-1),0,0,0,0,0x213)) { throw 'Cannot raise taskbar' }
    if ($child) {
        if (![TaskbarOrder]::TopVisibleChild($overlay,$bar)) {
            throw "$panel hidden, reparented or behind a visible sibling immediately after raising $shell"
        }
        Write-Host "$panel remains the top visible child of $shell"
        return
    }
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while (![TaskbarOrder]::Above($overlay,$bar)) {
        if ($timer.ElapsedMilliseconds -gt 100) { throw "$panel still behind taskbar after 100 ms" }
        Start-Sleep -Milliseconds 5
    }
    Write-Host "$panel above taskbar after $($timer.ElapsedMilliseconds) ms"
}
Test-Order 'ComfyTray.Secondary' 'Shell_SecondaryTrayWnd'
Test-Order 'ComfyTray.Battery' 'Shell_TrayWnd'

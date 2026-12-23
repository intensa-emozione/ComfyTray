$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Placement {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string name, IntPtr title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, IntPtr title);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
}
'@
[void][Placement]::SetProcessDpiAwarenessContext([IntPtr](-4))
function Get-Bounds($hwnd, $class) {
    $bounds = New-Object Placement+Rect
    if ($hwnd -eq [IntPtr]::Zero -or ![Placement]::GetWindowRect($hwnd, [ref]$bounds)) { throw "Test window not found: $class" }
    $bounds
}
$exe = 'C:\Soft\ComfyTray.exe'
$p = Get-Process ComfyTray -ErrorAction SilentlyContinue | Select-Object -First 1
$started = !$p
if ($started) { $p = Start-Process $exe -PassThru }
try {
    Start-Sleep -Milliseconds 1200
    $parent = [Placement]::FindWindow('Shell_SecondaryTrayWnd', [IntPtr]::Zero)
    $bar = Get-Bounds $parent 'Shell_SecondaryTrayWnd'
    $panel = [Placement]::FindWindowExW($parent, [IntPtr]::Zero, 'ComfyTray.Secondary', [IntPtr]::Zero)
    if ($panel -eq [IntPtr]::Zero) { $panel = [Placement]::FindWindow('ComfyTray.Secondary', [IntPtr]::Zero) }
    $mirror = Get-Bounds $panel 'ComfyTray.Secondary'
    $actual = $mirror.Bottom - $mirror.Top
    $expected = $bar.Bottom - $bar.Top
    Write-Host "Mirror: y=$($mirror.Top)..$($mirror.Bottom), height=$actual; second taskbar: y=$($bar.Top)..$($bar.Bottom), height=$expected"
    if ($mirror.Right -ne $bar.Right -or $mirror.Top -ne $bar.Top -or $mirror.Bottom -ne $bar.Bottom) {
        throw 'Mirror must share the secondary taskbar right edge and vertical bounds.'
    }
} finally {
    if ($started -and !$p.HasExited) { Start-Process $exe -Wait; [void]$p.WaitForExit(2000) }
}

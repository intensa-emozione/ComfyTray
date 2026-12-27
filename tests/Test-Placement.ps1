param([switch]$Hover)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Placement {
    [StructLayout(LayoutKind.Sequential)] public struct Point {public int X,Y;}
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point pt);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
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
$exe = Join-Path (Split-Path -Parent $PSScriptRoot) 'ComfyTray.exe'
$p = Get-Process ComfyTray -ErrorAction SilentlyContinue | Select-Object -First 1
$started = !$p
if ($started) { $p = Start-Process $exe -ArgumentList '--start' -WindowStyle Hidden -PassThru }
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
    # The app must leave the entire native clock and notification button free.
    Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
    $root = [Windows.Automation.AutomationElement]::FromHandle($parent)
    $filter = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ClassNameProperty, 'SystemTray.OmniButton')
    $clock = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter) |
        Where-Object { !$_.Current.IsOffscreen -and $_.Current.BoundingRectangle.Width -gt 0 } |
        Sort-Object { $_.Current.BoundingRectangle.Right } -Descending | Select-Object -First 1
    if (!$clock) {throw 'Native clock not found'}
    $r=$clock.Current.BoundingRectangle
    if ($mirror.Right -gt $r.Left -or $mirror.Top -ne $bar.Top -or $mirror.Bottom -ne $bar.Bottom) {
        throw "Expected panel ending before $($r.Left), got $($mirror.Right)"
    }
    "PASS: panel ends at $($mirror.Right), native clock starts at $($r.Left)"
    if ($Hover) {
        $tip=[Placement]::FindWindow('ComfyTray.Tooltip',[IntPtr]::Zero)
        if (!$tip.ToInt64()) {throw 'No tooltip window'}
        $old=New-Object Placement+Point
        if (![Placement]::GetCursorPos([ref]$old)) {throw 'No pointer'}
        try {
            $y=[int]($r.Top+$r.Height/2)
            [void][Placement]::SetCursorPos($mirror.Right-35,$y)
            Start-Sleep -Milliseconds 1100
            if (![Placement]::IsWindowVisible($tip)) {throw 'Expected tooltip on last card'}
            foreach ($x in @(([int]$r.Left+2), [int]($r.Left+$r.Width/2), ([int]$r.Right-2))) {
                if (![Placement]::SetCursorPos($x,$y)) {throw 'Cannot move pointer'}
                Start-Sleep -Milliseconds 1100
                $pt=New-Object Placement+Point
                if (![Placement]::GetCursorPos([ref]$pt) -or $pt.X -ne $x -or $pt.Y -ne $y) {throw 'Pointer moved'}
                if ([Placement]::IsWindowVisible($tip)) {throw 'Duplicate clock tooltip'}
            }
            'PASS: no ComfyTray tooltip over left, center and right of Windows clock'
        } finally { [void][Placement]::SetCursorPos($old.X,$old.Y) }
    }
} finally {
    if ($started -and !$p.HasExited) { Start-Process $exe -ArgumentList '--stop' -WindowStyle Hidden -Wait; [void]$p.WaitForExit(2000) }
}

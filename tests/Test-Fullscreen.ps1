$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FullscreenTest {
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string name, IntPtr title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, IntPtr title);
    public static IntPtr FindPanel(string shell, string cls) {
        IntPtr bar = FindWindow(shell, IntPtr.Zero);
        IntPtr child = bar == IntPtr.Zero ? IntPtr.Zero : FindWindowExW(bar, IntPtr.Zero, cls, IntPtr.Zero);
        return child != IntPtr.Zero ? child : FindWindow(cls, IntPtr.Zero);
    }
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
}
'@
[void][FullscreenTest]::SetProcessDpiAwarenessContext([IntPtr](-4))
$mirror = [FullscreenTest]::FindPanel('Shell_SecondaryTrayWnd', 'ComfyTray.Secondary')
$battery = [FullscreenTest]::FindPanel('Shell_TrayWnd', 'ComfyTray.Battery')
if ($mirror -eq [IntPtr]::Zero -or $battery -eq [IntPtr]::Zero) { throw 'Start ComfyTray first.' }
$screen = [System.Windows.Forms.Screen]::AllScreens | Where-Object { !$_.Primary } | Select-Object -First 1
if (!$screen) { throw 'Requires a second monitor.' }
function Test-Screen($screen, $overlay, $other) {
    if (![FullscreenTest]::IsWindowVisible($overlay)) { throw 'Overlay must be visible before the test.' }
    $otherWasVisible = [FullscreenTest]::IsWindowVisible($other)
    $form = New-Object System.Windows.Forms.Form
    try {
        $form.StartPosition = 'Manual'
        $form.FormBorderStyle = 'None'
        $form.TopMost = $true
        $form.Bounds = $screen.Bounds
        $form.Show()
        $form.Activate()
        [System.Windows.Forms.Application]::DoEvents()
        if ($form.Bounds -ne $screen.Bounds) { throw 'Test window did not cover the monitor.' }
        Start-Sleep -Milliseconds 850
        if ([FullscreenTest]::IsWindowVisible($overlay)) { throw 'Overlay remains visible over a borderless fullscreen window.' }
        if ($otherWasVisible -and ![FullscreenTest]::IsWindowVisible($other)) { throw 'Overlay on the other monitor disappeared.' }
        if ($screen.Primary -and $otherWasVisible) {
            # Include a second UI Automation scan while the first display is fullscreen.
            & "$PSScriptRoot\Test-Placement.ps1"
        }
        $form.Bounds = $screen.WorkingArea
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 2300
        if (![FullscreenTest]::IsWindowVisible($overlay)) { throw 'Overlay did not return in working-area mode.' }
        Write-Host "Pass: fullscreen hides only its own overlay; working-area mode restores it ($($screen.DeviceName))."
    } finally { $form.Dispose() }
}
Test-Screen $screen $mirror $battery
if ([FullscreenTest]::IsWindowVisible($battery)) { Test-Screen ([System.Windows.Forms.Screen]::PrimaryScreen) $battery $mirror }

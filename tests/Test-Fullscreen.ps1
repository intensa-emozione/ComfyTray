param(
    [Parameter(ParameterSetName='Standard')][switch]$Extended,
    [Parameter(ParameterSetName='Move')][switch]$MoveOnly
)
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
# Move a single HWND between taskbars. Creating a second form would also
# trigger a shell rescan, masking failures in fullscreen transition handling.
if ($MoveOnly) {
    $screen = [System.Windows.Forms.Screen]::FromHandle($mirror)
    if ($screen.Primary) { throw 'Secondary panel is on the wrong screen.' }
    $primary = [System.Windows.Forms.Screen]::PrimaryScreen
    function Wait-PanelPair([bool]$main, [bool]$second) {
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $stable = 0
        do {
            [System.Windows.Forms.Application]::DoEvents()
            $a = [FullscreenTest]::IsWindowVisible($battery)
            $b = [FullscreenTest]::IsWindowVisible($mirror)
            if ($a -eq $main -and $b -eq $second) {
                if (++$stable -ge 4) { return }
            } else { $stable = 0 }
            Start-Sleep -Milliseconds 80
        } while ($clock.ElapsedMilliseconds -lt 3000)
        throw "Expected primary=$main secondary=$second, found primary=$a secondary=$b"
    }
    Wait-PanelPair $true $true
    $form = New-Object System.Windows.Forms.Form
    try {
        $form.StartPosition = 'Manual'
        $form.FormBorderStyle = 'None'
        $form.BackColor = [Drawing.Color]::FromArgb(30,34,41)
        $form.TopMost = $true
        $form.Bounds = $primary.Bounds
        $form.Show()
        $form.Activate()
        $original = $form.Handle
        foreach ($target in @($primary,$screen)) {
            $form.Bounds = $target.Bounds
            [System.Windows.Forms.Application]::DoEvents()
            # WinForms can apply a suggested size on WM_DPICHANGED.
            if ($form.Bounds -ne $target.Bounds) { $form.Bounds = $target.Bounds }
            Wait-PanelPair (!$target.Primary) $target.Primary
            if ($form.Handle -ne $original -or $form.Bounds -ne $target.Bounds) {
                throw 'Expected the same fullscreen window on the target monitor.'
            }
        }
    } finally { $form.Dispose() }
    Wait-PanelPair $true $true
    'PASS: moved one fullscreen window between monitors, both panels restored'
    return
}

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
        if ($Extended) {
            # No clicks, no browser automation. Use local windows with the
            # same layered, maximized and restored styles as media apps.
            $form.Opacity=0
            $form.Bounds=$screen.Bounds
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 900
            if (![FullscreenTest]::IsWindowVisible($overlay)) {throw 'Invisible layered window hid the panel'}
            $form.Opacity=0.8
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 850
            if ([FullscreenTest]::IsWindowVisible($overlay)) {throw 'Layered fullscreen did not hide the panel'}
            $form.WindowState='Minimized'
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 1500
            if (![FullscreenTest]::IsWindowVisible($overlay)) {throw 'Minimizing fullscreen did not restore the panel'}
            $form.WindowState='Normal'
            $form.Opacity=1
            $form.FormBorderStyle='Sizable'
            $work=$screen.WorkingArea
            $form.Bounds=[Drawing.Rectangle]::new($work.Left+100,$work.Top+100,500,350)
            $form.WindowState='Maximized'
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 1300
            if (![FullscreenTest]::IsWindowVisible($overlay)) {throw 'Maximized framed window hid the panel'}
            if ($otherWasVisible -and ![FullscreenTest]::IsWindowVisible($other)) {throw 'Other panel missing'}
            "PASS: invisible and translucent fullscreen, minimize, framed maximization ($($screen.DeviceName))"
        }
        Write-Host "Pass: fullscreen hides only its own overlay; working-area mode restores it ($($screen.DeviceName))."
    } finally { $form.Dispose() }
}
Test-Screen $screen $mirror $battery
if ([FullscreenTest]::IsWindowVisible($battery)) { Test-Screen ([System.Windows.Forms.Screen]::PrimaryScreen) $battery $mirror }

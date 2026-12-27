# A stale mouse must not trigger the red warning wave. Check automatic
# expiry on two panels with the mouse and headset cards enabled.
$ErrorActionPreference='Stop'
$original=Get-Process ComfyTray
$exe=$original.Path
$portable = Join-Path (Split-Path -Parent $PSScriptRoot) 'ComfyTray.exe'
if ($exe -ne $portable -and $exe -ne "$env:LOCALAPPDATA\Programs\ComfyTray\ComfyTray.exe") {throw 'Unexpected application path'}
$scratch=Join-Path "$env:TEMP\opencode" ("ComfyTray-TestWave-"+[guid]::NewGuid())
$null=New-Item -ItemType Directory -Path "$scratch\ComfyTray"
$now=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$cache="$scratch\ComfyTray\battery.txt"
[IO.File]::WriteAllText($cache,"ComfyTray batteries v3`nTest Mouse`t12`t$($now-86400+13)`tUSB`t`nTest Headset`t75`t$($now-120)`tUSB`t`nOld Keyboard`t13`t$($now-86401)`tUSB`t`n")
$launch=[Diagnostics.ProcessStartInfo]::new($exe,'--start')
$launch.UseShellExecute=$false
$launch.EnvironmentVariables['LOCALAPPDATA']=$scratch
$app=$null
try {
    Start-Process $exe '--stop' -WindowStyle Hidden -Wait
    if (!$original.WaitForExit(5000)) {throw 'Shutdown timeout'}
    $app=[Diagnostics.Process]::Start($launch)
    Start-Sleep -Seconds 5
    if ($app.HasExited) {throw 'Test launch failed'}
    & "$PSScriptRoot\Test-Visible.ps1"
    $oldDpi=[PanelCapture]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        $widths=@{}
        foreach($label in 'Battery','Secondary'){
            $shell=if ($label -eq 'Battery') {'Shell_TrayWnd'} else {'Shell_SecondaryTrayWnd'}
            $bar=[PanelCapture]::FindWindow($shell,[IntPtr]::Zero)
            $h=[PanelCapture]::FindWindowEx($bar,[IntPtr]::Zero,"ComfyTray.$label",[IntPtr]::Zero)
            $bounds=New-Object Drawing.Rectangle
            if (![PanelCapture]::GetWindowRect($h,[ref]$bounds)) {throw 'No panel'}
            $bmp=[Drawing.Bitmap]::new(($bounds.Width-$bounds.X),($bounds.Height-$bounds.Y))
            $g=[Drawing.Graphics]::FromImage($bmp)
            try {
                $g.CopyFromScreen($bounds.X,$bounds.Y,0,0,$bmp.Size)
                $y=[int]($bmp.Height/2)
                $red=[Drawing.Color]::FromArgb(255,32,45).ToArgb()
                $edges=@(0..($bmp.Width-1) | Where-Object {$bmp.GetPixel($_,$y).ToArgb() -eq $red})
                if ($edges.Count -ge 2){throw "Stale charge triggered a red outline on $label"}
                $widths[$label]=@($h,$bmp.Width)
                "PASS: $label no stale alert"
            } finally { $g.Dispose(); $bmp.Dispose() }
        }
        $before=[IO.File]::ReadAllText($cache)
        if ($before -notmatch 'Test Mouse' -or $before -match 'Old Keyboard'){throw 'Invalid initial visibility'}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 500
            $after=[IO.File]::ReadAllText($cache)
        } while ($after -match 'Test Mouse' -and $timer.Elapsed.TotalSeconds -lt 32)
        if ($after -match 'Test Mouse|Old Keyboard' -or $after -notmatch 'Test Headset'){throw 'Wrong expiry'}
        Start-Sleep -Milliseconds 1500
        foreach ($label in $widths.Keys) {
            $handle,$oldWidth=$widths[$label]
            $bounds=New-Object Drawing.Rectangle
            if (![PanelCapture]::GetWindowRect($handle,[ref]$bounds)) {throw 'No panel'}
            $width=$bounds.Width-$bounds.X
            if ($width -ge $oldWidth -or $width -le 0){throw "$label did not shrink"}
            "PASS: $label shrank from $oldWidth to $width after expiry"
        }
    } finally { [void][PanelCapture]::SetThreadDpiAwarenessContext($oldDpi) }
} finally {
    if ($app -and !$app.HasExited) {
        Start-Process $exe '--stop' -WindowStyle Hidden -Wait
        if (!$app.WaitForExit(5000)){throw 'Test shutdown timeout'}
    }
    if($original.HasExited){Start-Process $exe '--start' -WindowStyle Hidden}
    # Only remove files belonging to this test. Never recurse into an unexpected entry.
    foreach ($name in 'battery.txt','battery.tmp') {
        $file = Join-Path $scratch "ComfyTray\$name"
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    [IO.Directory]::Delete((Join-Path $scratch 'ComfyTray'))
    [IO.Directory]::Delete($scratch)
}

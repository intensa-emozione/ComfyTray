# Displays a synthetic low battery on both taskbars using a private cache.
# Requires the mouse card on both panels and animated charge highlighting.
$ErrorActionPreference='Stop'
$original=Get-Process ComfyTray
$exe=$original.Path
$portable = Join-Path (Split-Path -Parent $PSScriptRoot) 'ComfyTray.exe'
if ($exe -ne $portable -and $exe -ne "$env:LOCALAPPDATA\Programs\ComfyTray\ComfyTray.exe") {throw 'Unexpected application path'}
$scratch=Join-Path "$env:TEMP\opencode" ("ComfyTray-TestWave-"+[guid]::NewGuid())
$null=New-Item -ItemType Directory -Path "$scratch\ComfyTray"
[IO.File]::WriteAllText("$scratch\ComfyTray\battery.txt","Test Mouse`t12`n")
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
                if ($edges.Count -lt 2){throw "Missing red outline on $label. Check the mouse card and battery alerts."}
                $left=$edges[0]
                $right=$edges[-1]
                # Cover a full cycle even with the slowest (3.2 s) preset.
                $values=for($i=0;$i -lt 25;$i++){
                    $g.CopyFromScreen($bounds.X,$bounds.Y,0,0,$bmp.Size)
                    if ($bmp.GetPixel($left,$y).ToArgb() -ne $red -or $bmp.GetPixel($right,$y).ToArgb() -ne $red) {throw 'Unstable border or panel moved'}
                    $sampleY=$y-[int]($bmp.Height*0.21)
                    $sampleX=[int](($left+$right)/2)
                    $bmp.GetPixel($sampleX,$sampleY).R
                    if ($i -eq 6) {$bmp.Save("$env:TEMP\opencode\Wave-$label.png",[Drawing.Imaging.ImageFormat]::Png)}
                    Start-Sleep -Milliseconds 140
                }
                $range=$values | Measure-Object -Minimum -Maximum
                if ($range.Maximum-$range.Minimum -lt 5){throw 'No moving wave detected'}
                "PASS: $label stable red outline; wave range $($range.Minimum)..$($range.Maximum)"
            } finally { $g.Dispose(); $bmp.Dispose() }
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

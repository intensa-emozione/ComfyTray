# Start concurrent copies of the running executable. Leave one instance running.
param([ValidateRange(2, 16)][int]$Copies = 8)
$ErrorActionPreference = 'Stop'
$original = @(Get-Process ComfyTray)
if ($original.Count -ne 1 -or !$original[0].Path) { throw 'Expected one accessible panel' }
$exe = $original[0].Path
$launched = @()
try {
    Start-Process -FilePath $exe -ArgumentList '--stop' -WindowStyle Hidden -Wait
    if (!$original[0].WaitForExit(5000)) { throw 'Shutdown timeout' }
    for ($i = 0; $i -lt $Copies; $i++) {
        $launched += Start-Process -FilePath $exe -ArgumentList '--start' -WindowStyle Hidden -PassThru
    }
    Start-Sleep -Seconds 4
    $running = @(Get-Process ComfyTray -ErrorAction SilentlyContinue)
    if ($running.Count -ne 1 -or $running[0].Id -notin $launched.Id) {
        throw "Expected one panel after $Copies launches, got $($running.Count)"
    }
    "PASS: $Copies launches, one running panel"
} finally {
    # Never touch an instance that was not started by this test.
    $active = @($launched | Where-Object { !$_.HasExited })
    if ($active.Count -gt 1) {
        foreach ($app in $active) {
            if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(3000) }
        }
    }
    if (!(Get-Process ComfyTray -ErrorAction SilentlyContinue)) {
        Start-Process -FilePath $exe -ArgumentList '--start' -WindowStyle Hidden
    }
}

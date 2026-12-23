param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$ExpectedHash,
    [switch]$RequirePower
)
$ErrorActionPreference = 'Stop'
$name = 'ComfyTray Ryzen Sensor'
$dir = Join-Path $env:ProgramFiles 'ComfyTray'
$exe = Join-Path $dir 'ComfyTraySensor.exe'
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
try {
    if ((Get-FileHash -LiteralPath $Source).Hash -ne $ExpectedHash) { exit 11 }
    if (Test-Path -LiteralPath $dir) {
        if ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint) { exit 12 }
        if ((Get-Acl -LiteralPath $dir).GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544') { exit 13 }
    } else {
        New-Item -ItemType Directory -Path $dir | Out-Null
    }
    $stage = Join-Path $dir ([IO.Path]::GetRandomFileName()+'.exe')
    Copy-Item -LiteralPath $Source -Destination $stage
    if ((Get-FileHash -LiteralPath $stage).Hash -ne $ExpectedHash) { exit 14 }
    $probeMode = if ($RequirePower) { '--probe-power' } else { '--probe' }
    $probe = Start-Process -FilePath $stage -WorkingDirectory $dir -ArgumentList $probeMode -PassThru -Wait
    if ($probe.ExitCode -ne 0) { exit $probe.ExitCode }
    $old = Get-ScheduledTask -TaskName $name -TaskPath '\' -ErrorAction SilentlyContinue
    if ($old) {
        if ($old.Actions.Execute -ne $exe) { exit 15 }
        $running = Get-Process -Name 'ComfyTraySensor' -ErrorAction SilentlyContinue | Where-Object Path -eq $exe
        Stop-ScheduledTask -InputObject $old
        foreach ($process in $running) {
            if (!$process.WaitForExit(5000)) { exit 16 }
        }
    }
    Copy-Item -LiteralPath $stage -Destination $exe -Force
    $action = New-ScheduledTaskAction -Execute $exe -WorkingDirectory $dir
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
    Register-ScheduledTask -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
    Start-ScheduledTask -TaskName $name
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!(Get-Process ComfyTraySensor -ErrorAction SilentlyContinue | Where-Object Path -eq $exe)) {
        if ($timer.ElapsedMilliseconds -gt 5000) { exit 17 }
        Start-Sleep -Milliseconds 100
    }
} catch {
    Write-Error $_ -ErrorAction Continue
    exit 20
} finally {
    if ($stage) { Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue }
}
exit 0

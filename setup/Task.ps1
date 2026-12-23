param([Parameter(Mandatory)][ValidateSet('Install','Stop','Remove')]$Mode)
$ErrorActionPreference='Stop'
$dir=Join-Path $env:ProgramFiles 'ComfyTray\Hardware'
if ($PSScriptRoot -ne $dir) {throw 'Unexpected hardware directory'}
$exe=Join-Path $dir 'ComfyTrayHardware.exe'
$name='ComfyTray Hardware'
$user=[Security.Principal.WindowsIdentity]::GetCurrent().Name
$task=Get-ScheduledTask -TaskPath '\' -TaskName $name -ErrorAction SilentlyContinue
if ($task) {
    if ($task.Actions.Count -ne 1 -or $task.Actions.Execute -ne $exe) {throw 'Task name conflict'}
    $running=Get-Process ComfyTrayHardware -ErrorAction SilentlyContinue | Where-Object Path -eq $exe
    if ($task.State -eq 'Running') { Stop-ScheduledTask -InputObject $task }
    foreach ($process in $running) {
        if (!$process.WaitForExit(5000)) {throw 'Hardware process still running'}
    }
    if ($Mode -eq 'Remove') {Unregister-ScheduledTask -InputObject $task -Confirm:$false}
}
if ($Mode -ne 'Install') {exit 0}
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) {throw 'Missing hardware executable'}
$action=New-ScheduledTaskAction -Execute $exe -WorkingDirectory $dir
$trigger=New-ScheduledTaskTrigger -AtLogOn -User $user
$principal=New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
$settings=New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskPath '\' -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Start-ScheduledTask -TaskName $name -TaskPath '\'
$timer=[Diagnostics.Stopwatch]::StartNew()
while (!(Get-Process ComfyTrayHardware -ErrorAction SilentlyContinue | Where-Object Path -eq $exe)) {
    if ($timer.ElapsedMilliseconds -gt 7000) {throw 'Hardware did not start'}
    Start-Sleep -Milliseconds 100
}

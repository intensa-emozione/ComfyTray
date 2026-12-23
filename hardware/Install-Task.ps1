[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9A-Fa-f]{64}$')][string]$ManifestHash,
    [switch]$GpuOnly
)
$ErrorActionPreference = 'Stop'
$task = 'ComfyTray Hardware'
$manifest = Join-Path $PSScriptRoot 'SHA256SUMS'
$dir = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'ComfyTrayHardware'
$exe = Join-Path $dir 'ComfyTrayHardware.exe'
$bytes = [IO.File]::ReadAllBytes($manifest)
$sha = [Security.Cryptography.SHA256]::Create()
try {
    if ([BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-','') -ne $ManifestHash) {
        throw 'Manifest hash mismatch'
    }
} finally { $sha.Dispose() }
$files = @{}
foreach ($line in ([Text.Encoding]::ASCII.GetString($bytes) -split '\r?\n')) {
    if (!$line) { continue }
    if ($line -notmatch '^([A-F0-9]{64}) ([A-Za-z0-9][A-Za-z0-9_.-]*)$') { throw 'Invalid manifest' }
    $files.Add($Matches[2], $Matches[1])
}
if (!$files.ContainsKey('ComfyTrayHardware.exe')) { throw 'Missing executable' }
foreach ($file in $files.Keys) {
    # Windows PowerShell 5.1 skips Get-FileHash's path lookup under -WhatIf.
    # Use a read-only stream so the same validation runs in both modes.
    $stream = [IO.File]::OpenRead("$PSScriptRoot\dist\$file")
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        if ([BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-','') -ne $files[$file]) {
            throw "Invalid $file"
        }
    } finally { $sha.Dispose(); $stream.Dispose() }
}
if (!$PSCmdlet.ShouldProcess($dir, "Install and start $task at highest privileges")) { return }
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell' }
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (!([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run as administrator'
}
if (Get-ScheduledTask -TaskPath '\' -TaskName $task -ErrorAction SilentlyContinue) { throw 'Task exists' }
if (!$GpuOnly -and (Get-ScheduledTask -TaskPath '\' -TaskName 'ComfyTray Ryzen Sensor' -ErrorAction SilentlyContinue |
        Where-Object State -ne Disabled)) { throw 'Use -GpuOnly while the Ryzen task is enabled' }
# Require a fresh directory inheriting Program Files permissions. Never load DLLs from dist.
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    foreach ($file in $files.Keys) {
        [IO.File]::Copy("$PSScriptRoot\dist\$file", "$dir\$file")
        if ((Get-FileHash -LiteralPath "$dir\$file").Hash -ne $files[$file]) { throw "Invalid staged $file" }
    }
    $options = @{Execute=$exe; WorkingDirectory=$dir}
    if ($GpuOnly) { $options.Argument = '--gpu-only' }
    $action = New-ScheduledTaskAction @options
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name
    $principal = New-ScheduledTaskPrincipal -UserId $identity.Name -LogonType Interactive -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
    Register-ScheduledTask -TaskName $task -Action $action -Trigger $trigger -Principal $principal -Settings $settings | Out-Null
} catch {
    Remove-Item -LiteralPath $dir -Recurse -Force
    throw
}
Start-ScheduledTask -TaskName $task

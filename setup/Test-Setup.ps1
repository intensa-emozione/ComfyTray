# Smoke-test a clean, per-user install on the development machine.
# Never overwrite another installation, change hardware tasks, or remove user settings.
param([switch]$Autostart)

$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$script=Get-Content "$PSScriptRoot\ComfyTray.iss" -Raw
$version=[regex]::Match($script,'#define Version "([\d.]+)"').Groups[1].Value
$startupName=[regex]::Match($script,'#define StartupName "([^"]+)"').Groups[1].Value
if (!$version -or !$startupName) {throw 'Missing installer metadata'}
$installer=Join-Path $PSScriptRoot "output\ComfyTray-Setup-$version.exe"
$exe=Join-Path $root 'ComfyTray.exe'
$original=@(Get-Process ComfyTray -ErrorAction SilentlyContinue | Where-Object Path -eq $exe)
if ($original.Count -ne 1) {throw 'Expected one accessible portable copy'}
$path=$original[0].Path
$run='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$auto=(Get-Item $run).GetValue('ComfyTray')
$appBytes=[IO.File]::ReadAllBytes($exe)
foreach($name in '--enable-autostart','--disable-autostart','Software\Microsoft\Windows\CurrentVersion\Run'){
    foreach($encoding in [Text.Encoding]::ASCII,[Text.Encoding]::Unicode) {
        $offsets=if($encoding.IsSingleByte){0}else{0,1}
        foreach($offset in $offsets) {
            if($encoding.GetString($appBytes,$offset,$appBytes.Length-$offset).Contains($name)){
                throw "Unexpected autostart command or registry path in application: $name"
            }
        }
    }
}
$key='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{BA4894C3-0858-434D-ADBD-86C6D6637450}_is1'
$startup=[Environment]::GetFolderPath('Startup')
$installerShortcut=Join-Path $startup "$startupName.lnk"
$manualShortcut=Join-Path $startup 'ComfyTray.lnk'
$manualHash=if (Test-Path -LiteralPath $manualShortcut) {(Get-FileHash -LiteralPath $manualShortcut).Hash}
if ((Test-Path $key) -or (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ComfyTray") -or
    (Test-Path -LiteralPath $installerShortcut)) {
    throw 'Test requires a clean machine without a per-user installation or shortcuts.'
}
$dir=Join-Path "$env:TEMP\opencode" ("ComfyTray-Install-" + [guid]::NewGuid())
$testExe=Join-Path $dir 'ComfyTray.exe'
$before=Get-ItemPropertyValue 'HKCU:\Software\ComfyTray' Cards -ErrorAction SilentlyContinue
$expected=(Get-FileHash -LiteralPath $exe).Hash
function Install-TestCopy([string]$TaskArgs, [bool]$ExpectShortcut) {
    $argsSetup="/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$dir`" $TaskArgs"
    $p=Start-Process $installer -ArgumentList $argsSetup -PassThru
    if (!$p.WaitForExit(60000)) {throw 'Installer timeout'}
    if ($p.ExitCode -ne 0) {throw "Installation failed: $($p.ExitCode)"}
    if ((Get-FileHash -LiteralPath $testExe).Hash -ne $expected) {throw 'Binary mismatch'}
    if ((Get-ItemPropertyValue $key DisplayVersion) -ne $version) {throw 'Version mismatch'}
    Start-Sleep -Seconds 3
    $app=@(Get-Process ComfyTray | Where-Object Path -eq $testExe)
    if ($app.Count -ne 1 -or !$app[0].Responding) {throw 'Installed application not running'}
    if ((Get-Item $run).GetValue('ComfyTray') -cne $auto) {throw 'Installer changed legacy autostart'}
    if ((Test-Path -LiteralPath $installerShortcut) -ne $ExpectShortcut) {throw 'Unexpected Startup shortcut state'}
    if ($ExpectShortcut) {
        $shell=New-Object -ComObject WScript.Shell
        $shortcut=$shell.CreateShortcut($installerShortcut)
        if ($shortcut.TargetPath -ne $testExe -or $shortcut.Arguments -cne '--start') {throw 'Invalid Startup shortcut'}
    }
    "PASS: $version installed and running; installer startup shortcut: $ExpectShortcut"
}
try {
    if ($Autostart) {
        $managedStartup=!$manualHash
        Install-TestCopy '/TASKS=autostart' $managedStartup
        Install-TestCopy '' $managedStartup
        Install-TestCopy '/MERGETASKS=!autostart' $false
        Install-TestCopy '/TASKS=autostart' $managedStartup
    } else {
        Install-TestCopy '' $false
    }
} finally {
    try {
        $uninstaller=Join-Path $dir 'unins000.exe'
        if (Test-Path -LiteralPath $uninstaller) {
            $u=Start-Process $uninstaller -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
            if ($u.ExitCode -or (Test-Path $key) -or (Test-Path $testExe) -or
                (Test-Path -LiteralPath $installerShortcut)) {throw 'Test uninstall failed'}
        }
    } finally {
        Start-Process $path -ArgumentList '--start'
    }
}
if ((Get-ItemPropertyValue 'HKCU:\Software\ComfyTray' Cards -ErrorAction SilentlyContinue) -ne $before) {throw 'Preferences changed'}
if ((Get-Item $run).GetValue('ComfyTray') -cne $auto) {throw 'Legacy autostart changed'}
$afterManualHash=if (Test-Path -LiteralPath $manualShortcut) {(Get-FileHash -LiteralPath $manualShortcut).Hash}
if ($afterManualHash -ne $manualHash) {throw 'Manual Startup shortcut changed'}
"PASS: uninstall, preserved card settings and existing autostart"

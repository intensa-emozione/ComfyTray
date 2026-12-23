# Smoke-test a clean, per-user install on the development machine.
# Never overwrite another installation, change hardware tasks, or remove user settings.
$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
$version=([regex]::Match((Get-Content "$PSScriptRoot\ComfyTray.iss" -Raw),'#define Version "([\d.]+)"')).Groups[1].Value
$installer=Join-Path $PSScriptRoot "output\ComfyTray-Setup-$version.exe"
$exe=Join-Path $root 'ComfyTray.exe'
$original=Get-Process ComfyTray
$path=$original.Path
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
if ((Test-Path $key) -or (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ComfyTray")) {
    throw 'Test requires a clean machine without a per-user installation or shortcuts.'
}
if ($path -ne $exe -and $path -ne 'C:\Soft\ComfyTray.exe') {throw 'Unexpected active executable'}
$dir=Join-Path "$env:TEMP\opencode" ("ComfyTray-Install-" + [guid]::NewGuid())
$testExe=Join-Path $dir 'ComfyTray.exe'
$before=Get-ItemPropertyValue 'HKCU:\Software\ComfyTray' Cards
$expected=(Get-FileHash -LiteralPath $exe).Hash
try {
    $argsSetup="/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$dir`""
    $p=Start-Process $installer -ArgumentList $argsSetup -PassThru
    if (!$p.WaitForExit(60000)) {throw 'Installer timeout'}
    if ($p.ExitCode -ne 0) {throw "Installation failed: $($p.ExitCode)"}
    if ((Get-FileHash -LiteralPath $testExe).Hash -ne $expected) {throw 'Binary mismatch'}
    if ((Get-ItemPropertyValue $key DisplayVersion) -ne $version) {throw 'Version mismatch'}
    Start-Sleep -Seconds 3
    $app=Get-Process ComfyTray
    if ($app.Path -ne $testExe -or !$app.Responding) {throw 'Installed application not running'}
    if ((Get-Item $run).GetValue('ComfyTray') -cne $auto) {throw 'Installer changed autostart'}
    "PASS: $version silent install, hash, version, unchanged autostart and launch"
} finally {
    try {
        $uninstaller=Join-Path $dir 'unins000.exe'
        if (Test-Path -LiteralPath $uninstaller) {
            $u=Start-Process $uninstaller -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -PassThru -Wait
            if ($u.ExitCode -or (Test-Path $key) -or (Test-Path $testExe)) {throw 'Test uninstall failed'}
        }
    } finally {
        Start-Process $path -ArgumentList '--start'
    }
}
if ((Get-ItemPropertyValue 'HKCU:\Software\ComfyTray' Cards) -ne $before) {throw 'Preferences changed'}
if ((Get-Item $run).GetValue('ComfyTray') -cne $auto) {throw 'Autostart changed'}
"PASS: uninstall, preserved card settings and original autostart"

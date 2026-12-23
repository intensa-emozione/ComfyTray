param(
    [string]$ISCC = "$env:LOCALAPPDATA\Temp\opencode\IS711\ISCC.exe"
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Confirm-Publisher([string]$Path) {
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch '^CN=Pyrsys B\.V\.,') {
        throw "Invalid Inno Setup signature: $Path"
    }
}

foreach ($file in 'ComfyTray.exe','hardware\dist\ComfyTrayHardware.exe') {
    if (!(Test-Path -LiteralPath "$root\$file" -PathType Leaf)) {
        throw "Missing input: $root\$file"
    }
}
if (!$PSBoundParameters.ContainsKey('ISCC') -and !(Test-Path -LiteralPath $ISCC)) {
    $dir = Split-Path -Parent $ISCC
    $cache = Split-Path -Parent $dir
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $file = 'innosetup-7.1.1-x64.exe'
    $installer = Join-Path $cache $file
    Invoke-WebRequest -UseBasicParsing "https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/$file" -OutFile $installer
    if ((Get-FileHash -LiteralPath $installer).Hash -ne '8A5A6711C3766A6E5FB74F280BA0E3551E719CE94538D901FDBD1F8F9920B3F0') {
        throw 'Invalid Inno Setup SHA-256'
    }
    Confirm-Publisher $installer
    $process = Start-Process $installer -ArgumentList "/PORTABLE=1 /CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /DIR=`"$dir`"" -PassThru -Wait
    if ($process.ExitCode) { throw "Inno Setup: $($process.ExitCode)" }
}
Confirm-Publisher $ISCC
& "$PSScriptRoot\Test-Privacy.ps1" -Path (@("$root\ComfyTray.exe") + (Get-ChildItem "$root\hardware\dist" -File -Recurse).FullName)
& $ISCC /Q "$PSScriptRoot\Hardware.iss"
if ($LASTEXITCODE) { throw "ISCC hardware: $LASTEXITCODE" }
& $ISCC /Q "$PSScriptRoot\ComfyTray.iss"
if ($LASTEXITCODE) { throw "ISCC: $LASTEXITCODE" }
& "$PSScriptRoot\Test-Privacy.ps1" -Path "$root\hardware\HardwareSetup.exe","$PSScriptRoot\output\ComfyTray-Setup-3.7.2.exe"
Get-FileHash -LiteralPath "$PSScriptRoot\output\ComfyTray-Setup-3.7.2.exe" | Format-List

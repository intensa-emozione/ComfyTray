$ErrorActionPreference = 'Stop'
$zip = Join-Path $PSScriptRoot 'LibreHardwareMonitor.zip'
$out = Join-Path $PSScriptRoot 'dist'
if (!(Test-Path -LiteralPath $zip)) {
    Invoke-WebRequest -UseBasicParsing 'https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases/download/v0.9.6/LibreHardwareMonitor.zip' -OutFile $zip
}
if ((Get-FileHash -LiteralPath $zip).Hash -ne '086d9f1b5a99e643edc2cfaaac16051685b551e4c5ac0b32a57c58c0e529c001') {
    throw 'Unexpected LibreHardwareMonitor 0.9.6 release SHA256'
}
$hid = Join-Path $PSScriptRoot 'HidSharp.zip'
if (!(Test-Path -LiteralPath $hid)) {
    Invoke-WebRequest -UseBasicParsing https://api.nuget.org/v3-flatcontainer/hidsharp/2.6.4/hidsharp.2.6.4.nupkg -OutFile $hid
}
if ((Get-FileHash -LiteralPath $hid).Hash -ne 'CF55D4B4D7B42DC1D8496B7B592BA00D1ECD48A70BC07BD8DABD3E9976D108E7') {
    throw 'Unexpected HidSharp 2.6.4 package SHA256'
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stage = Join-Path $PSScriptRoot ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory -Path $stage | Out-Null
$release = [IO.Compression.ZipFile]::OpenRead($zip)
$license = [IO.Compression.ZipFile]::OpenRead($hid)
try {
    foreach ($dll in 'LibreHardwareMonitorLib','BlackSharp.Core','DiskInfoToolkit','HidSharp','RAMSPDToolkit-NDD',
        'System.Memory','System.Buffers','System.Numerics.Vectors','System.Runtime.CompilerServices.Unsafe') {
        [IO.Compression.ZipFileExtensions]::ExtractToFile($release.GetEntry("$dll.dll"), "$stage\$dll.dll")
    }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($license.GetEntry('LICENSE.txt'), "$stage\HidSharp-LICENSE.txt")
} finally {
    $release.Dispose()
    $license.Dispose()
}
foreach ($file in 'LICENSE','THIRD-PARTY-NOTICES.txt','Sources.txt') {
    Copy-Item -LiteralPath "$PSScriptRoot\$file" -Destination $stage
}
$exe = 'ComfyTrayHardware.exe'
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /platform:x64 /optimize+ "/out:$stage\$exe" "/reference:$stage\LibreHardwareMonitorLib.dll" "$PSScriptRoot\Hardware.cs"
if ($LASTEXITCODE) { throw 'Compilation failed' }
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /platform:x64 /optimize+ "/out:$stage\ComfyTrayMonitor.exe" "/reference:$stage\LibreHardwareMonitorLib.dll" "$PSScriptRoot\Monitor.cs"
if ($LASTEXITCODE) { throw 'Monitor compilation failed' }
if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Recurse -Force }
Move-Item -LiteralPath $stage -Destination $out
Get-ChildItem -LiteralPath $out -File | Sort-Object Name | ForEach-Object {
    (Get-FileHash -LiteralPath $_.FullName).Hash + ' ' + $_.Name
} | Set-Content -Encoding Ascii -LiteralPath "$PSScriptRoot\SHA256SUMS"
Write-Output "$out\$exe"

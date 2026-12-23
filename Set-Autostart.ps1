param([switch]$Disable)

$ErrorActionPreference = 'Stop'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$name = 'ComfyTray'

if ($Disable) {
    if (Get-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue) {
        Remove-ItemProperty -LiteralPath $key -Name $name
    }
    return
}

$exe = Get-Item -LiteralPath 'C:\Soft\ComfyTray.exe'
if (!(Test-Path -LiteralPath $key)) { New-Item -Path $key -Force | Out-Null }
New-ItemProperty -LiteralPath $key -Name $name -PropertyType String -Value ('"{0}" --start' -f $exe.FullName) -Force | Out-Null

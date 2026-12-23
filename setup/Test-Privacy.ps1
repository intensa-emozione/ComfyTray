# Scan unpacked inputs as well as the installer: compressed data is opaque.
param([Parameter(Mandatory=$true)][string[]]$Path)
$ErrorActionPreference = 'Stop'
foreach ($file in $Path) {
    $item = Get-Item -LiteralPath $file
    $bytes = [IO.File]::ReadAllBytes($item.FullName)
    if ($bytes.Length -lt 2) { throw "Empty input: $($item.Name)" }
    foreach ($text in @(
        [Text.Encoding]::UTF8.GetString($bytes)
        [Text.Encoding]::Unicode.GetString($bytes)
        [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
    )) {
        if ($text -match '(?i)[a-z]:[\\/]+users[\\/]|S-1-5-21-\d+-\d+-\d+-\d+' -or
            ($env:USERPROFILE -and $text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0)) {
            throw "Local profile path or SID in $($item.Name)"
        }
    }
    "PASS: $($item.Name) profile path and SID check"
}

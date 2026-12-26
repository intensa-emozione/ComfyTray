# Embed all sizes without requiring a separate Windows SDK or windres.
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
if (!('ComfyTrayResources' -as [type])) {
    Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class ComfyTrayResources {
    [DllImport("kernel32", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern IntPtr BeginUpdateResource(string path, bool clear);
    [DllImport("kernel32", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr id,
                                             ushort lang, byte[] bytes, uint size);
    [DllImport("kernel32", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern bool EndUpdateResource(IntPtr update, bool discard);
}
"@
}
function Write-IconResource([int]$type, [int]$id, [byte[]]$bytes) {
    if (![ComfyTrayResources]::UpdateResource($update, [IntPtr]$type, [IntPtr]$id, 0, $bytes, $bytes.Length)) {
        throw [ComponentModel.Win32Exception]::new()
    }
}
$ico = [IO.File]::ReadAllBytes("$PSScriptRoot\resources\ComfyTray.ico")
$count = [BitConverter]::ToUInt16($ico, 4)
$group = [byte[]]::new(6 + 14 * $count)
[Array]::Copy($ico, $group, 6)
$update = [ComfyTrayResources]::BeginUpdateResource((Resolve-Path -LiteralPath $Path).Path, $false)
if ($update -eq [IntPtr]::Zero) { throw [ComponentModel.Win32Exception]::new() }
$discard = $true
try {
    for ($i = 0; $i -lt $count; $i++) {
        $src = 6 + 16 * $i
        $dst = 6 + 14 * $i
        $image = [byte[]]::new([BitConverter]::ToInt32($ico, $src + 8))
        [Array]::Copy($ico, [BitConverter]::ToInt32($ico, $src + 12), $image, 0, $image.Length)
        Write-IconResource 3 ($i + 1) $image
        # A group entry replaces the ICO file offset with a 16-bit RT_ICON id.
        [Array]::Copy($ico, $src, $group, $dst, 12)
        [BitConverter]::GetBytes([uint16]($i + 1)).CopyTo($group, $dst + 12)
    }
    Write-IconResource 14 1 $group
    $discard = $false
} finally {
    if (![ComfyTrayResources]::EndUpdateResource($update, $discard)) {
        throw [ComponentModel.Win32Exception]::new()
    }
}

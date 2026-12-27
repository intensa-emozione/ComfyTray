param([switch]$Designs,[switch]$Icons,[ValidateRange(0,7)][int]$Design=0)
$ErrorActionPreference='Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public class ProfilePanels {
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct Display {
        public int size;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)] public string name;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string title;
        public int flags;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string id;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)] public string key;
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool EnumDisplayDevices(string name,int index,ref Display output,int flags);
    public static string Profile(bool primary) {
        var d=new Display { size=Marshal.SizeOf(typeof(Display)) };
        for(int i=0;EnumDisplayDevices(null,i,ref d,0);i++) {
            if((d.flags&1)==0 || ((d.flags&4)!=0)!=primary) continue;
            string device=d.name;
            for(int j=0;EnumDisplayDevices(device,j,ref d,1);j++)
                if((d.flags&1)!=0 && d.id.Length>0) return "multi:"+d.id;
            return "multi:"+device;
        }
        throw new Exception("Two displays required");
    }
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd,uint msg,IntPtr wp,IntPtr lp);
    public static void Refresh() {
        var owner=FindWindowEx(IntPtr.Zero,IntPtr.Zero,"ComfyTray.Controller",IntPtr.Zero);
        if(owner==IntPtr.Zero || !PostMessage(owner,0x7e,(IntPtr)32,IntPtr.Zero)) throw new Exception("No controller");
    }
    [DllImport("user32.dll")] static extern IntPtr FindWindowEx(IntPtr h, IntPtr prev, string name, IntPtr title);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    struct Rect { public int Left,Top,Right,Bottom; }
    public static int[] Widths() {
        var widths=new System.Collections.Generic.List<int>();
        foreach (bool primary in new[]{true,false}) {
            IntPtr h=IntPtr.Zero;
            while ((h=FindWindowEx(IntPtr.Zero,h,primary?"Shell_TrayWnd":"Shell_SecondaryTrayWnd",IntPtr.Zero))!=IntPtr.Zero) {
                var panel=FindWindowEx(h,IntPtr.Zero,primary?"ComfyTray.Battery":"ComfyTray.Secondary",IntPtr.Zero);
                Rect r;
                widths.Add(IsWindowVisible(panel) && GetWindowRect(panel,out r)?r.Right-r.Left:0);
            }
        }
        return widths.ToArray();
    }
}
'@
$key='HKCU:\Software\ComfyTray'
$hadKey=Test-Path $key
$saved=Get-ItemPropertyValue $key Cards -ErrorAction SilentlyContinue
function Check([int]$mask,[bool]$primary,[bool]$extra) {
    New-ItemProperty $key -Name Cards -PropertyType DWord -Value $mask -Force | Out-Null
    [ProfilePanels]::Refresh()
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 100
        $widths=[ProfilePanels]::Widths()
        $match=$widths.Length -gt 0
        for($i=0;$i -lt $widths.Length;$i++) {
            $expected=if ($i -eq 0) {$primary} else {$extra}
            if (($widths[$i] -gt 0) -ne $expected) {$match=$false}
        }
        if ($match) { "PASS: mask $mask -> widths $widths"; return }
    } while ($timer.ElapsedMilliseconds -lt 6000)
    throw "Timeout for $mask -> widths $widths"
}
if ($Icons) {
    $names=@([ProfilePanels]::Profile($true),[ProfilePanels]::Profile($false))
    if ($names[0] -eq $names[1]) {throw 'Duplicate monitor ID'}
    $reg=[Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\ComfyTray\Profiles')
    $before=@{}
    $test=@{}
    try {
        $widths=[ProfilePanels]::Widths()
        foreach($name in $names) {
            $original=$reg.GetValue($name)
            if ($null -ne $original -and ($original -isnot [byte[]] -or $original.Length -ne 18 -or $original[0] -ne 1)) {
                throw 'Unrecognized monitor profile'
            }
            $before[$name]=$original
            if ($null -ne $original) {
                $bytes=$original.Clone()
            } else {
                $shift=if ($name -eq $names[0]) {10} else {20}
                $mask=if ($null -eq $saved) {0x3ffe1fff} else {$saved}
                $bits=($mask -shr $shift) -band 1023
                $bytes=[byte[]](1,($bits -band 255),($bits -shr 8),0,0,13,255,0,7,8,9,0,1,2,3,4,5,6)
            }
            $bytes[3]=$Design
            $bytes[4]=3
            $reg.SetValue($name,$bytes,[Microsoft.Win32.RegistryValueKind]::Binary)
            $test[$name]=$bytes
        }
        [ProfilePanels]::Refresh()
        Start-Sleep -Milliseconds 850
        $iconWidths=[ProfilePanels]::Widths()
        & "$PSScriptRoot\Test-Visible.ps1"
        foreach($label in 'Secondary','Battery') {
            Copy-Item "$env:TEMP\ComfyTray-$label.png" "$env:TEMP\opencode\Icons-$Design-$label.png" -Force
        }
        & "$PSScriptRoot\Test-Refresh.ps1" -Rounds 100
        "Icon design $Design widths: $widths -> $iconWidths"
    } finally {
        try {
            foreach($name in $test.Keys) {
                if (($reg.GetValue($name) -join ',') -ne ($test[$name] -join ',')) {continue}
                if ($null -eq $before[$name]) {$reg.DeleteValue($name,$false)}
                else {$reg.SetValue($name,$before[$name],[Microsoft.Win32.RegistryValueKind]::Binary)}
            }
        } finally {
            $reg.Dispose()
            [ProfilePanels]::Refresh()
        }
    }
    return
}
if ((Test-Path "$key\Profiles") -and (Get-Item "$key\Profiles").ValueCount) {throw 'Legacy defaults test requires no custom display profiles.'}
if ($Designs) {
    $a=[ProfilePanels]::Profile($true)
    $b=[ProfilePanels]::Profile($false)
    if ($a -eq $b) { throw 'Duplicate monitor ID' }
    $profiles="$key\Profiles"
    if (!(Test-Path $profiles)) {New-Item $profiles | Out-Null}
    try {
        $widths=[ProfilePanels]::Widths()
        $first=[byte[]](1,135,3,1,1,12,230,1,3,0,9,7,8,1,2,4,5,6)
        $second=[byte[]](1,255,3,3,2,15,255,3,6,7,8,9,0,1,2,3,4,5)
        New-ItemProperty $profiles $a -Value $first -PropertyType Binary | Out-Null
        [ProfilePanels]::Refresh()
        Start-Sleep -Milliseconds 750
        $once=[ProfilePanels]::Widths()
        if ($once[0] -eq $widths[0] -or $once[1] -ne $widths[1]) {throw "Primary isolation: $widths -> $once"}
        New-ItemProperty $profiles $b -Value $second -PropertyType Binary | Out-Null
        [ProfilePanels]::Refresh()
        Start-Sleep -Milliseconds 750
        $both=[ProfilePanels]::Widths()
        if ($both[0] -ne $once[0] -or $both[1] -eq $once[1]) {throw "Secondary isolation: $once -> $both"}
        & "$PSScriptRoot\Test-Visible.ps1"
        foreach($label in 'Secondary','Battery') {
            Copy-Item "$env:TEMP\ComfyTray-$label.png" "$env:TEMP\opencode\Design-$label.png" -Force
        }
        "PASS: independent profiles $widths -> $once -> $both"
    } finally {
        $reg=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\ComfyTray\Profiles',$true)
        try {foreach($name in $a,$b) {$reg.DeleteValue($name,$false)}} finally {$reg.Dispose()}
        [ProfilePanels]::Refresh()
    }
    return
}
try {
    if (!$hadKey) {New-Item $key | Out-Null}
    Check 0x4010040 $false $false # retired clock bits
    Check 0x2008020 $true $true
    Check 0x2000000 $false $true
    Check 0x0008020 $true $false
    Check 0 $false $false
    Check 0x3fffffff $true $true
} finally {
    if ($null -ne $saved) {Set-ItemProperty $key Cards $saved}
    else {
        Remove-ItemProperty $key Cards -ErrorAction SilentlyContinue
        $k=Get-Item $key
        if (!$hadKey -and !$k.ValueCount -and !$k.SubKeyCount) { Remove-Item $key }
    }
    [ProfilePanels]::Refresh()
}

param([switch]$Elevated,[switch]$ReadSensors,[guid]$RunId=[guid]::NewGuid())
$ErrorActionPreference='Stop'
$dir=Join-Path $env:ProgramFiles "ComfyTray\Check-$RunId"
$out=Join-Path $dir 'samples.csv'
$ps=Join-Path $PSHOME 'powershell.exe'
$manifest=Join-Path (Split-Path -Parent $PSScriptRoot) 'hardware\SHA256SUMS'
if ($ReadSensors) {
    if ($PSScriptRoot -ne $dir) {throw 'Unexpected execution directory'}
    [void][Reflection.Assembly]::LoadFrom("$dir\LibreHardwareMonitorLib.dll")
    $pc=New-Object LibreHardwareMonitor.Hardware.Computer
    try {
        $pc.IsCpuEnabled=$true
        $pc.Open()
        $cpu=$pc.Hardware | Where-Object HardwareType -eq Cpu | Select-Object -First 1
        if (!$cpu) {throw 'CPU missing'}
        $cpu.Update()
        $power=$cpu.Sensors | Where-Object {$_.SensorType -eq 'Power' -and $_.Name -eq 'Package'} | Select-Object -First 1
        if (!$power) {throw 'Package Power missing'}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        $rows=while ($timer.ElapsedMilliseconds -lt 13500) {
            Start-Sleep -Milliseconds 250
            $cpu.Update()
            $sensor=$cpu.Sensors | Where-Object {
                $_.SensorType -eq 'Temperature' -and $_.Value -ge 1 -and $_.Value -le 125 -and
                $_.Name -notmatch 'Distance|Tj ?Max|Limit|Margin|Offset|Critical|Threshold'
            } | Sort-Object Value -Descending | Select-Object -First 1
            if ($sensor.Value -gt 0 -and $sensor.Value -le 125 -and $power.Value -gt 0 -and $power.Value -le 1000) {
                [pscustomobject]@{
                    Time=[DateTime]::UtcNow.Ticks
                    Degrees=([double]$sensor.Value).ToString('F3',[Globalization.CultureInfo]::InvariantCulture)
                    Watts=([double]$power.Value).ToString('F3',[Globalization.CultureInfo]::InvariantCulture)
                }
            }
        }
        if (!$rows) {throw 'No valid CPU readings'}
        $rows | Export-Csv -NoTypeInformation -Path $out
    } finally { $pc.Close() }
    exit 0
}
if ($Elevated) {
    $root=Get-Item "$env:ProgramFiles\ComfyTray"
    if (($root.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-Acl $root.FullName).GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544') {throw 'Unexpected directory'}
    if ((Get-FileHash $manifest).Hash -ne '6559EB352CFBB211A6A65BCD74177C3225074929625D98F335F4A9A1F27C9C21') {throw 'Unexpected dependency manifest'}
    New-Item -ItemType Directory -Path $dir | Out-Null
    try {
        foreach($line in Get-Content $manifest) {
            $hash,$file=$line -split ' ',2
            if($file -notmatch '^[A-Za-z0-9._-]+\.dll$' -and $file -ne 'ComfyTrayHardware.exe') {continue}
            Copy-Item -LiteralPath "$PSScriptRoot\..\hardware\dist\$file" -Destination $dir
            if ((Get-FileHash "$dir\$file").Hash -ne $hash) {throw "Invalid $file"}
        }
        $reference=Start-Process "$dir\ComfyTrayHardware.exe" -ArgumentList '--probe' -WorkingDirectory $dir -RedirectStandardOutput "$dir\probe.txt" -PassThru -Wait
        $log=Get-Content "$dir\probe.txt" -Raw
        if (($reference.ExitCode -band 1) -or $log -notmatch 'CPU package: (\d+\.\d) W') {throw "Hardware probe failed: $log"}
        $probeW=$Matches[1]
        Copy-Item $PSCommandPath "$dir\Check.ps1"
        $child=Start-Process $ps -ArgumentList "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$dir\Check.ps1`" -ReadSensors -RunId $RunId" -WorkingDirectory $dir -WindowStyle Hidden -PassThru -Wait
        if ($child.ExitCode -or !(Test-Path $out)) {throw 'LHM returned no data'}
        $readings=Import-Csv $out
        $readings | Select-Object *,@{n='HardwareProbeW';e={$probeW}} | Export-Csv -NoTypeInformation -Path $out
        $dest=Join-Path $env:TEMP "opencode\Ryzen-$RunId.csv"
        [IO.File]::Copy($out,$dest,$false)
    } finally {Remove-Item -LiteralPath $dir -Recurse -Force}
    exit 0
}

$file=Join-Path $env:TEMP "opencode\Ryzen-$RunId.csv"
$arguments="-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$PSCommandPath`" -Elevated -RunId $RunId"
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public class CpuTip {
    [StructLayout(LayoutKind.Sequential)] public struct Point {public int x,y;}
    [StructLayout(LayoutKind.Sequential)] public struct Rect {public int left,top,right,bottom;}
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr prev,string cls,IntPtr title);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point pos);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
}
'@
$z=[IntPtr]::Zero
$bar=[CpuTip]::FindWindowEx($z,$z,'Shell_TrayWnd',$z)
$panel=[CpuTip]::FindWindowEx($bar,$z,'ComfyTray.Battery',$z)
$tip=[CpuTip]::FindWindowEx($z,$z,'ComfyTray.Tooltip',$z)
$r=New-Object CpuTip+Rect
$pos=New-Object CpuTip+Point
$buf=New-Object Text.StringBuilder 1024
$old=[CpuTip]::SetThreadDpiAwarenessContext([IntPtr](-4))
if (!$tip.ToInt64() -or ![CpuTip]::GetWindowRect($panel,[ref]$r)) {throw 'Missing UI'}
$probe=Start-Process $ps -Verb RunAs -ArgumentList $arguments -PassThru -WindowStyle Hidden
[void][CpuTip]::GetCursorPos([ref]$pos)
$timer=[Diagnostics.Stopwatch]::StartNew()
try {
    [void][CpuTip]::SetCursorPos([int]($r.left+($r.right-$r.left)*0.76),[int](($r.top+$r.bottom)/2))
    $panelRows=while (!$probe.HasExited -and $timer.ElapsedMilliseconds -lt 30000) {
        [void][CpuTip]::GetWindowText($tip,$buf,1024)
        $title=$buf.ToString()
        if ($title -match '^CPU\D+(\d{1,3})') {
            $degrees=[int]$Matches[1]
            $speed=if ($title -match '\b(\d+,\d\d)\s') {$Matches[1]}
            $watts=if ($title -match 'CPU: (\d+),(\d) \u0412\u0442$') {[int]$Matches[1]+[int]$Matches[2]/10}
            [pscustomobject]@{Time=[DateTime]::UtcNow.Ticks;Degrees=$degrees;GHz=$speed;Watts=$watts}
        }
        Start-Sleep -Milliseconds 120
    }
} finally {
    $cur=New-Object CpuTip+Point
    [void][CpuTip]::GetCursorPos([ref]$cur)
    if ($cur.x -ge $r.left -and $cur.x -lt $r.right -and $cur.y -ge $r.top -and $cur.y -lt $r.bottom) {[void][CpuTip]::SetCursorPos($pos.x,$pos.y)}
    [void][CpuTip]::SetThreadDpiAwarenessContext($old)
}
if (!$probe.HasExited -or $probe.ExitCode -or !(Test-Path $file)) {throw "Probe failed: $($probe.ExitCode)"}
$samples=Import-Csv $file
Remove-Item -LiteralPath $file
if(!$samples -or !$panelRows) {throw 'Missing comparison data'}
$pairs=foreach ($sample in $samples) {
    $match=$panelRows | Sort-Object {[Math]::Abs($_.Time-[long]$sample.Time)} | Select-Object -First 1
    if ([Math]::Abs($match.Time-[long]$sample.Time) -gt 2000000) {continue}
    $ref=[double]::Parse($sample.Degrees,[Globalization.CultureInfo]::InvariantCulture)
    $watts=[double]::Parse($sample.Watts,[Globalization.CultureInfo]::InvariantCulture)
    [pscustomobject]@{Panel=$match.Degrees;LhmMax=$ref;Delta=[Math]::Abs($match.Degrees-$ref);GHz=$match.GHz;PanelW=$match.Watts;LhmW=$watts}
}
if (!$pairs) {throw 'No matching times'}
if ($pairs.Count -lt 12 -or !($pairs | Where-Object GHz)) {throw 'Insufficient CPU tooltip data'}
if ($pairs | Where-Object {$_.PanelW -le 0 -or $_.PanelW -gt 1000}) {throw 'Invalid or missing power'}
"Hardware probe: $($samples[0].HardwareProbeW) W"
"Tooltip W: $(($pairs.PanelW | Sort-Object -Unique) -join ' ')"
$pairs | Select-Object -First 6 | Format-Table
foreach($name in 'Panel','LhmMax','Delta','PanelW','LhmW') {
    $m=$pairs | Measure-Object -Property $name -Minimum -Maximum -Average
    "$name N=$($m.Count), min=$($m.Minimum), max=$($m.Maximum), mean=$([math]::Round($m.Average,2))"
}
"GHz: $(($pairs.GHz | Sort-Object -Unique) -join ' ')"

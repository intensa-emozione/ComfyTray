[CmdletBinding()]
param(
    [ValidateRange(1, 86400)]
    [int]$Seconds = 30
)

$ErrorActionPreference = 'Stop'
$names = @('ComfyTray')
foreach ($optional in 'ComfyTrayHardware','ComfyTraySensor') {
    if (Get-Process -Name $optional -ErrorAction SilentlyContinue) { $names += $optional }
}
$logical = [int](Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors
if ($logical -lt 1) { throw 'Cannot determine logical CPU count.' }

$ids = @{}
$previous = @{}
$stats = @{}
foreach ($name in $names) {
    $stats[$name] = @{
        Time = 0.0; Cpu = 0.0; PrivateWS = 0.0; WS = 0.0; Private = 0.0
        Peak = 0.0; Handles = 0L; Read = 0.0; Write = 0.0; PrivateDelta = 0L
    }
}

$totalPeak = 0.0
$clock = [Diagnostics.Stopwatch]::StartNew()
$next = 0.0
while ($true) {
    $sample = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter (
        "Name LIKE 'ComfyTray%'"
    ))
    $combined = 0.0
    foreach ($name in $names) {
        $rows = @($sample | Where-Object { $_.Name -match "^${name}(#\d+)?$" })
        if ($rows.Count -ne 1 -or !$rows[0].IDProcess) {
            throw "Expected one running $name process; found $($rows.Count)."
        }
        $row = $rows[0]
        $s = $stats[$name]
        $combined += [double]$row.WorkingSetPrivate
        $s.Peak = [Math]::Max($s.Peak, [double]$row.WorkingSetPrivate)
        $old = $previous[$name]
        if ($null -eq $old) {
            $ids[$name] = $row.IDProcess
        } else {
            if ($row.IDProcess -ne $ids[$name] -or $row.ElapsedTime -ne $old.ElapsedTime) {
                throw "$name restarted during measurement."
            }
            $dt = [long]$row.Timestamp_Sys100NS - [long]$old.Timestamp_Sys100NS
            if ($dt -le 0) { throw "Non-increasing timestamp for $name." }
            $s.Time += $dt
            $s.Cpu += [long]$row.PercentProcessorTime - [long]$old.PercentProcessorTime
            # Time-weighted trapezoidal averages between snapshots.
            $s.PrivateWS += 0.5 * $dt * ([double]$old.WorkingSetPrivate + $row.WorkingSetPrivate)
            $s.WS += 0.5 * $dt * ([double]$old.WorkingSet + $row.WorkingSet)
            $s.Private += 0.5 * $dt * ([double]$old.PrivateBytes + $row.PrivateBytes)
            $s.Handles += [long]$row.HandleCount - [long]$old.HandleCount
            $s.PrivateDelta += [long]$row.PrivateBytes - [long]$old.PrivateBytes
            $s.Read += [long]$row.IOReadBytesPersec - [long]$old.IOReadBytesPersec
            $s.Write += [long]$row.IOWriteBytesPersec - [long]$old.IOWriteBytesPersec
        }
        $previous[$name] = $row
    }
    $totalPeak = [Math]::Max($totalPeak, $combined)
    if ($next -ge $Seconds) { break }
    $next = [Math]::Min([double]$Seconds, $next + 2.0)
    $delay = [Math]::Ceiling(1000 * ($next - $clock.Elapsed.TotalSeconds))
    if ($delay -gt 0) { Start-Sleep -Milliseconds $delay }
}

$results = @(foreach ($name in $names) {
    $s = $stats[$name]
    [pscustomobject][ordered]@{
        Process = $name
        PID = $ids[$name]
        'CPU%' = 100.0 * $s.Cpu / $s.Time / $logical
        CPUms = $s.Cpu / 10000
        AvgPrivWS = $s.PrivateWS / $s.Time / 1MB
        PeakPrivWS = $s.Peak / 1MB
        AvgWS = $s.WS / $s.Time / 1MB
        AvgPrivateBytes = $s.Private / $s.Time / 1MB
        dHandles = $s.Handles
        dPrivateMiB = $s.PrivateDelta / 1MB
        dReadB = $s.Read
        dWriteB = $s.Write
    }
})
$total = [ordered]@{ Process = 'Total'; PID = '' }
foreach ($key in $results[0].PSObject.Properties.Name) {
    if (!$total.Contains($key)) {
        $total[$key] = 0.0
        foreach ($row in $results) { $total[$key] += $row.$key }
    }
}
$total.PeakPrivWS = $totalPeak / 1MB
$results += [pscustomobject]$total
foreach ($item in $results) {
    foreach ($key in 'CPU%', 'CPUms', 'AvgPrivWS', 'PeakPrivWS', 'AvgWS', 'AvgPrivateBytes','dPrivateMiB') {
        $item.$key = [Math]::Round($item.$key, 4)
    }
}
"Elapsed: {0:N3} s; logical CPUs: {1}; memory: MiB; I/O deltas: bytes" -f (
    $stats[$names[0]].Time / 1e7), $logical
$results | Format-Table -Property * -AutoSize | Out-String -Width 240

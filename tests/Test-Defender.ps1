# Local release check. Do not execute files here or change Defender settings.
param(
    [Parameter(Mandatory=$true)][string[]]$Path
)
$ErrorActionPreference='Stop'
$status=Get-MpComputerStatus
if (!$status.AntivirusEnabled -or !$status.RealTimeProtectionEnabled -or $status.DefenderSignaturesOutOfDate) {
    throw 'Active Microsoft Defender with up-to-date definitions is required.'
}
foreach($inputPath in $Path) {
    $item=Get-Item -LiteralPath $inputPath
    if ($item.PSIsContainer -or $item.Extension -ne '.exe') {throw 'Expected an executable file'}
    $hash=(Get-FileHash -LiteralPath $item.FullName).Hash
    $log='Microsoft-Windows-Windows Defender/Operational'
    $last=(Get-WinEvent -LogName $log -MaxEvents 1).RecordId
    Start-MpScan -ScanType CustomScan -ScanPath $item.FullName
    # The event log can lag behind Start-MpScan. Match the exact path and scan ID.
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 400
        $events=Get-WinEvent -LogName $log -MaxEvents 100 | Where-Object RecordId -gt $last
        if ($events | Where-Object {$_.Id -in 1116,1117,1118}) {throw 'Defender reported a detection during verification.'}
        $ids=@($events | Where-Object {$_.Id -eq 1000 -and $_.ToXml() -match [regex]::Escape([Security.SecurityElement]::Escape($item.FullName))} |
            ForEach-Object {([xml]$_.ToXml()).Event.EventData.Data | Where-Object Name -eq 'Scan ID' | ForEach-Object {$_.'#text'}})
        $done=$ids.Count -and ($events | Where-Object {$_.Id -eq 1001 -and $_.ToXml().Contains($ids[0])})
    } while (!$done -and $watch.Elapsed.TotalSeconds -lt 30)
    if (!$done) {throw "Cannot confirm completed Defender scan for $($item.Name)"}
    $found=Get-MpThreatDetection | Where-Object {
        $_.InitialDetectionTime -ge $item.LastWriteTime.AddSeconds(-1) -and
        ($_.Resources -join "`n") -match [regex]::Escape($item.FullName)
    }
    if ($found -or (Get-FileHash -LiteralPath $item.FullName).Hash -ne $hash) {throw "Release blocked: $($item.Name)"}
    "PASS: $($item.Name) Defender $($status.AntivirusSignatureVersion) SHA256 $hash"
}

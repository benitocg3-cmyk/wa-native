param(
    [Parameter(Mandatory=$true)]
    [int[]]$RootProcessId,
    [ValidateRange(1,3600)]
    [int]$Seconds = 60,
    [string]$Output = "wa-memory-benchmark.csv",
    [string]$Scenario = "room-no-media"
)
$ErrorActionPreference = 'Stop'
# Capture only the explicitly supplied process trees. No data leaves this computer.
$samples = @()
$timer = [System.Diagnostics.Stopwatch]::StartNew()
for ($i=0; $i -le $Seconds; $i++) {
    $snapshot = @(Get-CimInstance Win32_Process)
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    foreach ($rootProcess in $RootProcessId) { [void]$ids.Add($rootProcess) }
    do {
        $added = $false
        foreach ($process in $snapshot) {
            if ($ids.Contains([int]$process.ParentProcessId) -and $ids.Add([int]$process.ProcessId)) { $added=$true }
        }
    } while ($added)

    $processes = @(Get-Process -Id @($ids) -ErrorAction SilentlyContinue)
    if ($processes.Count -eq 0) { throw 'Les processus de départ ne sont plus actifs.' }
    $working = ($processes | Measure-Object -Property WorkingSet64 -Sum).Sum
    $private = ($processes | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
    $samples += [pscustomobject]@{
        Scenario = $Scenario
        ElapsedMs = $timer.ElapsedMilliseconds
        ProcessCount = $processes.Count
        WorkingSetBytes = [long]$working
        PrivateCommitBytes = [long]$private
    }
    if ($i -lt $Seconds) { Start-Sleep -Seconds 1 }
}
$samples | Export-Csv -NoTypeInformation -Encoding UTF8 -Path $Output
$sorted = @($samples.WorkingSetBytes | Sort-Object)
$median = $sorted[[math]::Floor($sorted.Count/2)] / 1MB
$peak = $sorted[-1] / 1MB
Write-Host ("Working set cumulé : médiane {0:N1} Mio ; pic {1:N1} Mio ; fichier {2}" -f $median,$peak,$Output)
Write-Host 'Le working set cumulé peut compter des pages partagées plusieurs fois ; le commit privé est une autre métrique.'

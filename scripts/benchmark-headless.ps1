<#
.SYNOPSIS
    Reproducible headless IPC smoke test and idle RAM / CLI latency benchmark for Sora Aura.

.PARAMETER BinDir
    Directory containing SoraAuraDaemon.exe and SoraAuraCli.exe (default: D:\Save\SoraAura\bin).
#>
[CmdletBinding()]
param(
    [string]$BinDir = "D:\Save\SoraAura\bin"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$daemonExe = Join-Path $BinDir "SoraAuraDaemon.exe"
$cliExe = Join-Path $BinDir "SoraAuraCli.exe"

if (-not (Test-Path -LiteralPath $daemonExe)) { throw "Missing: $daemonExe" }
if (-not (Test-Path -LiteralPath $cliExe)) { throw "Missing: $cliExe" }

# Ensure no stale daemon is running before starting benchmark
Get-Process -Name "SoraAuraDaemon", "wallpaper-daemon" -ErrorAction SilentlyContinue |
    Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

$proc = Start-Process -FilePath $daemonExe -ArgumentList "--headless" -PassThru -WindowStyle Hidden
try {
    # Wait for IPC pipe readiness
    $ready = $false
    for ($i = 0; $i -lt 30; $i++) {
        Start-Sleep -Milliseconds 150
        & $cliExe status *> $null
        if ($LASTEXITCODE -eq 0) {
            $ready = $true
            break
        }
    }
    if (-not $ready) {
        throw "Headless daemon did not respond to CLI status within timeout."
    }

    # Allow working set to settle (2s idle)
    Start-Sleep -Seconds 2
    $proc.Refresh()
    $wsMb = [Math]::Round($proc.WorkingSet64 / 1MB, 2)
    $privMb = [Math]::Round($proc.PrivateMemorySize64 / 1MB, 2)

    # Measure 10 CLI status round-trips
    $latencies = @()
    for ($k = 0; $k -lt 10; $k++) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $out = & $cliExe status 2>&1
        $sw.Stop()
        if ($LASTEXITCODE -ne 0) { throw "CLI status failed on iter ${k}: $out" }
        $latencies += $sw.Elapsed.TotalMilliseconds
    }
    $avgMs = [Math]::Round(($latencies | Measure-Object -Average).Average, 2)
    $minMs = [Math]::Round(($latencies | Measure-Object -Minimum).Minimum, 2)
    $maxMs = [Math]::Round(($latencies | Measure-Object -Maximum).Maximum, 2)

    # Smoke-test taskbar status (confirm TAP default OFF) and widget lock/unlock
    $tbJson = (& $cliExe taskbar status 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "CLI taskbar status failed: $tbJson" }

    $lockOut = (& $cliExe widgets lock 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "CLI widgets lock failed: $lockOut" }
    $unlockOut = (& $cliExe widgets unlock 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "CLI widgets unlock failed: $unlockOut" }

    # Clean quit via IPC
    $quitOut = (& $cliExe quit 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "CLI quit failed: $quitOut" }
    $exited = $proc.WaitForExit(5000)
    if (-not $exited) {
        throw "Daemon did not exit within 5s after CLI quit."
    }

    [PSCustomObject]@{
        TimestampUtc     = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        DaemonIdleWsMB   = $wsMb
        DaemonPrivateMB  = $privMb
        CliAvgLatencyMs  = $avgMs
        CliMinLatencyMs  = $minMs
        CliMaxLatencyMs  = $maxMs
        TaskbarStatus    = $tbJson.Trim()
        CleanExit        = $exited
    } | ConvertTo-Json -Depth 4
} finally {
    if (-not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
}

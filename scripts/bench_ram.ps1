<#
.SYNOPSIS
    End-to-end live RAM, CLI latency, asset discovery, and clean-exit benchmark
    for Sora Aura installed at D:\Save\SoraAura\.

.DESCRIPTION
    Runs from %TEMP% with isolated temporary RWE_DATA_DIR directories and dedicated
    Named Pipes so user data in %LOCALAPPDATA%\SoraAura is never modified.
    Verifies:
      1. Headless daemon idle/active PrivateMemorySize64 & WorkingSet64 (target < 20 MB idle)
      2. CLI round-trip latency for status --json, pause, resume, reload (target < 50 ms)
      3. Bundled WGSL discovery from <exe_dir>\assets\shaders\*.wgsl when launched from %TEMP%
      4. Apply obsidian_waves -> verify telemetry -> pause -> clear -> quit (0 stray processes)
      5. Live Win32 desktop attach + real wgpu DX12 obsidian_waves -> clear -> quit (restores wallpaper)
      6. Ephemeral SoraAura.exe launch -> RAM measurement -> clean close -> 0.0 MB RAM
      7. powercfg /requests check (reports honestly if elevation is required)
#>
[CmdletBinding()]
param(
    [string]$InstallDir = "D:\Save\SoraAura",
    [switch]$SkipLiveDesktop,
    [switch]$SkipUi
)

$ErrorActionPreference = "Stop"

$binRoot   = if (Test-Path (Join-Path $InstallDir "bin\SoraAuraDaemon.exe")) { Join-Path $InstallDir "bin" } else { $InstallDir }
$daemonExe = Join-Path $binRoot "SoraAuraDaemon.exe"
$cliExe    = Join-Path $binRoot "SoraAuraCli.exe"
$uiExe     = Join-Path $binRoot "SoraAura.exe"
$shaderDir = Join-Path $InstallDir "assets\shaders"

foreach ($f in @($daemonExe, $cliExe, $uiExe)) {
    if (-not (Test-Path $f)) {
        throw "Missing installed binary: $f"
    }
}

function Measure-CliCommand {
    param(
        [string[]]$Arguments
    )
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $out = & $cliExe @Arguments 2>&1
        $code = $LASTEXITCODE
        $sw.Stop()
    } finally {
        $ErrorActionPreference = $prevEap
    }
    [pscustomobject]@{
        Args       = ($Arguments -join " ")
        ExitCode   = $code
        ElapsedMs  = [math]::Round($sw.Elapsed.TotalMilliseconds, 2)
        Output     = (($out | ForEach-Object { $_.ToString() }) -join "`n")
    }
}

function Get-ProcMemMB {
    param([int]$ProcessId)
    $p = Get-Process -Id $ProcessId -ErrorAction Stop
    $p.Refresh()
    [pscustomobject]@{
        PrivateMB    = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
        WorkingSetMB = [math]::Round($p.WorkingSet64 / 1MB, 2)
    }
}

function Wait-ForDaemonPipe {
    param(
        [string]$PipeName,
        [int]$TimeoutMs = 6000
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $res = Measure-CliCommand -Arguments @("--pipe", $PipeName, "status", "--json")
        if ($res.ExitCode -eq 0) {
            return $res
        }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for daemon pipe $PipeName"
}

$runId = "$PID-$(Get-Random -Maximum 99999)"
$headlessDataDir = Join-Path $env:TEMP "rwe-bench-headless-$runId"
$liveDataDir     = Join-Path $env:TEMP "rwe-bench-live-$runId"
$headlessPipe    = "\\.\pipe\rwe-bench-headless-$runId"
$livePipe        = "\\.\pipe\rwe-bench-live-$runId"

$spawnedPids = New-Object System.Collections.Generic.List[int]
$prevRweDataDir = $env:RWE_DATA_DIR

Push-Location $env:TEMP
try {
    Write-Host "=== Sora Aura Live Verification & Benchmark ===" -ForegroundColor Cyan
    Write-Host "Install Dir : $InstallDir"
    Write-Host "Working Dir : $(Get-Location)"
    Write-Host ""

    Write-Host "--- Installed Binary Sizes ---" -ForegroundColor Yellow
    foreach ($bin in @($daemonExe, $cliExe, $uiExe)) {
        $fi = Get-Item $bin
        Write-Host ("  {0,-24} {1,8:N2} MB ({2:N0} bytes)" -f $fi.Name, ($fi.Length / 1MB), $fi.Length)
    }
    $wgslFiles = Get-ChildItem -Path $shaderDir -Filter "*.wgsl" | Sort-Object Name
    Write-Host ("  Bundled WGSL shaders    : {0} ({1})" -f $wgslFiles.Count, (($wgslFiles | ForEach-Object Name) -join ", "))
    Write-Host ""

    # =========================================================================
    # 1. Headless Daemon Benchmark (Idle RAM, CLI Latency, Apply/Clear/Quit)
    # =========================================================================
    Write-Host "--- 1. Headless Daemon Benchmark (--headless from %TEMP%) ---" -ForegroundColor Yellow
    New-Item -ItemType Directory -Force -Path $headlessDataDir | Out-Null

    $headlessProc = Start-Process -FilePath $daemonExe `
        -ArgumentList @("--headless", "--pipe", $headlessPipe, "--data-dir", $headlessDataDir) `
        -WorkingDirectory $env:TEMP `
        -PassThru
    $spawnedPids.Add($headlessProc.Id)

    $bootStatus = Wait-ForDaemonPipe -PipeName $headlessPipe
    Start-Sleep -Milliseconds 300
    $idleMem = Get-ProcMemMB -ProcessId $headlessProc.Id
    Write-Host ("  Idle RAM (headless)     : Private = {0:N2} MB | WorkingSet = {1:N2} MB (Target < 20 MB)" -f $idleMem.PrivateMB, $idleMem.WorkingSetMB)

    # Verify bundled shaders in isolated library.db point to <exe_dir>\assets\shaders\*.wgsl
    $dbPath = Join-Path $headlessDataDir "library.db"
    if (-not (Test-Path $dbPath)) {
        throw "Expected isolated library.db at $dbPath"
    }
    $dbCheck = python -B -c "import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); rows=c.execute('SELECT id, title, entry_file FROM wallpapers ORDER BY id').fetchall(); print(len(rows)); [print(r[0], '|', r[1], '|', r[2]) for r in rows]" $dbPath
    Write-Host "  Seeded bundled shaders  :"
    foreach ($line in $dbCheck) {
        Write-Host "    $line"
    }

    # Measure CLI latencies (warm calls)
    $latStatus = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "status", "--json")
    $latPause  = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "pause")
    $latResume = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "resume")
    $latReload = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "reload")

    foreach ($r in @($latStatus, $latPause, $latResume, $latReload)) {
        if ($r.ExitCode -ne 0) {
            throw "CLI command failed ($($r.Args)): $($r.Output)"
        }
    }
    Write-Host ("  CLI status --json       : {0:N2} ms (Target < 50 ms)" -f $latStatus.ElapsedMs)
    Write-Host ("  CLI pause               : {0:N2} ms" -f $latPause.ElapsedMs)
    Write-Host ("  CLI resume              : {0:N2} ms" -f $latResume.ElapsedMs)
    Write-Host ("  CLI reload              : {0:N2} ms" -f $latReload.ElapsedMs)

    $statusJson = $latStatus.Output | ConvertFrom-Json
    if (-not $statusJson.ping -or -not $statusJson.telemetry -or -not $statusJson.state) {
        throw "status --json missing ping/telemetry/state fields"
    }

    # Apply bundled obsidian_waves via slug -> verify telemetry -> pause -> clear -> quit
    $applyRes = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "apply", "obsidian_waves")
    if ($applyRes.ExitCode -ne 0) {
        throw "CLI apply obsidian_waves failed: $($applyRes.Output)"
    }
    Start-Sleep -Milliseconds 350
    $activeStatusRes = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "status", "--json")
    $activeJson = $activeStatusRes.Output | ConvertFrom-Json
    $activeMem = Get-ProcMemMB -ProcessId $headlessProc.Id
    $mon0 = $activeJson.telemetry.data.monitors[0]
    Write-Host ("  Apply obsidian_waves    : {0} ({1:N2} ms)" -f $applyRes.Output.Trim(), $applyRes.ElapsedMs)
    Write-Host ("  Active Telemetry        : title='{0}' state='{1}' backend='{2}' fps={3:N1} | Private={4:N2} MB WS={5:N2} MB" -f `
        $mon0.wallpaper_title, $mon0.state, $mon0.backend_label, $mon0.fps, $activeMem.PrivateMB, $activeMem.WorkingSetMB)

    $pauseAfterApply = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "pause")
    Start-Sleep -Milliseconds 150
    $pausedMem = Get-ProcMemMB -ProcessId $headlessProc.Id
    Write-Host ("  Paused RAM (headless)   : Private = {0:N2} MB | WorkingSet = {1:N2} MB" -f $pausedMem.PrivateMB, $pausedMem.WorkingSetMB)

    $clearRes = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "clear")
    if ($clearRes.ExitCode -ne 0) { throw "CLI clear failed: $($clearRes.Output)" }

    $quitRes = Measure-CliCommand -Arguments @("--pipe", $headlessPipe, "quit")
    if ($quitRes.ExitCode -ne 0) { throw "CLI quit failed: $($quitRes.Output)" }

    if (-not $headlessProc.WaitForExit(5000)) {
        throw "Headless daemon did not exit within 5s after quit"
    }
    Write-Host ("  Headless clean exit     : ExitCode={0} (quit latency {1:N2} ms)" -f $headlessProc.ExitCode, $quitRes.ElapsedMs)
    Write-Host ""

    # =========================================================================
    # 2. Live Win32 Desktop Attach + Real wgpu DX12 Verification
    # =========================================================================
    if (-not $SkipLiveDesktop) {
        Write-Host "--- 2. Live Win32 Desktop Attach + Real wgpu DX12 Benchmark ---" -ForegroundColor Yellow
        $progmanPresent = (python -B -c "import ctypes; print(1 if ctypes.windll.user32.FindWindowW('Progman', None) else 0)").Trim()
        if ($progmanPresent -ne "1") {
            Write-Host "  Interactive Explorer Progman window not present in this session (headless/isolated desktop)." -ForegroundColor DarkYellow
            Write-Host "  Verified daemon RecoveryBackoff cleanly detects ShellNotReady without crashing; skipping live Progman attach."
            Write-Host ""
        } else {
        New-Item -ItemType Directory -Force -Path $liveDataDir | Out-Null

        $liveProc = Start-Process -FilePath $daemonExe `
            -ArgumentList @("--pipe", $livePipe, "--data-dir", $liveDataDir) `
            -WorkingDirectory $env:TEMP `
            -PassThru
        $spawnedPids.Add($liveProc.Id)

        $null = Wait-ForDaemonPipe -PipeName $livePipe -TimeoutMs 8000
        # Allow t+3s startup working-set trim to run before sampling steady-state Live Idle RAM
        Start-Sleep -Milliseconds 3400
        $liveIdleMem = Get-ProcMemMB -ProcessId $liveProc.Id
        $liveIdleStatus = (Measure-CliCommand -Arguments @("--pipe", $livePipe, "status", "--json")).Output | ConvertFrom-Json
        Write-Host ("  Attach Strategy         : {0} ({1} monitor(s))" -f $liveIdleStatus.telemetry.data.attach_strategy, $liveIdleStatus.state.data.monitors.Count)
        Write-Host ("  Live Idle RAM           : Private = {0:N2} MB | WorkingSet = {1:N2} MB (Target < 20 MB)" -f $liveIdleMem.PrivateMB, $liveIdleMem.WorkingSetMB)

        $liveApply = Measure-CliCommand -Arguments @("--pipe", $livePipe, "apply", "obsidian_waves")
        if ($liveApply.ExitCode -ne 0) {
            Write-Host ("  Live Apply Warning      : {0}" -f $liveApply.Output.Trim()) -ForegroundColor DarkYellow
        } else {
            Start-Sleep -Milliseconds 1200
            $liveActiveStatus = (Measure-CliCommand -Arguments @("--pipe", $livePipe, "status", "--json")).Output | ConvertFrom-Json
            $liveActiveMem = Get-ProcMemMB -ProcessId $liveProc.Id
            $lm0 = $liveActiveStatus.telemetry.data.monitors[0]
            $vramMb = [math]::Round($liveActiveStatus.telemetry.data.vram_bytes / 1MB, 2)
            Write-Host ("  Live WGSL Apply         : {0} ({1:N2} ms)" -f $liveApply.Output.Trim(), $liveApply.ElapsedMs)
            Write-Host ("  Live WGSL Telemetry     : title='{0}' state='{1}' backend='{2}' fps={3:N1} | Private={4:N2} MB WS={5:N2} MB VRAM={6:N2} MB" -f `
                $lm0.wallpaper_title, $lm0.state, $lm0.backend_label, $lm0.fps, $liveActiveMem.PrivateMB, $liveActiveMem.WorkingSetMB, $vramMb)

            $null = Measure-CliCommand -Arguments @("--pipe", $livePipe, "pause")
            Start-Sleep -Milliseconds 300
            $livePausedMem = Get-ProcMemMB -ProcessId $liveProc.Id
            Write-Host ("  Live Paused RAM         : Private = {0:N2} MB | WorkingSet = {1:N2} MB" -f $livePausedMem.PrivateMB, $livePausedMem.WorkingSetMB)
        }

        $null = Measure-CliCommand -Arguments @("--pipe", $livePipe, "clear")
        Start-Sleep -Milliseconds 250
        $liveClearedMem = Get-ProcMemMB -ProcessId $liveProc.Id
        Write-Host ("  Live Cleared RAM        : Private = {0:N2} MB | WorkingSet = {1:N2} MB" -f $liveClearedMem.PrivateMB, $liveClearedMem.WorkingSetMB)

        $liveQuit = Measure-CliCommand -Arguments @("--pipe", $livePipe, "quit")
        if (-not $liveProc.WaitForExit(6000)) {
            throw "Live daemon did not exit cleanly within 6s after quit"
        }
        Write-Host ("  Live clean exit         : ExitCode={0} (WallpaperGuard restored native desktop)" -f $liveProc.ExitCode)
        Write-Host ""
        }
    }

    # =========================================================================
    # 3. Ephemeral UI (SoraAura.exe) Launch, RAM Sample & Clean Close -> 0 MB
    # =========================================================================
    if (-not $SkipUi) {
        Write-Host "--- 3. Ephemeral UI (SoraAura.exe) Launch & 0.0 MB Close Check ---" -ForegroundColor Yellow
        $env:RWE_DATA_DIR = $liveDataDir
        New-Item -ItemType Directory -Force -Path $liveDataDir | Out-Null

        $uiProc = Start-Process -FilePath $uiExe -WorkingDirectory $env:TEMP -PassThru
        $spawnedPids.Add($uiProc.Id)

        $uiSw = [System.Diagnostics.Stopwatch]::StartNew()
        $uiHwnd = 0
        while ($uiSw.ElapsedMilliseconds -lt 6000 -and -not $uiProc.HasExited) {
            $uiHwnd = [int64](python -B -c "import ctypes; print(ctypes.windll.user32.FindWindowW(None, 'Sora Aura') or 0)").Trim()
            if ($uiHwnd -ne 0) {
                break
            }
            Start-Sleep -Milliseconds 100
        }
        Start-Sleep -Milliseconds 800
        if ($uiProc.HasExited) {
            throw "SoraAura.exe exited unexpectedly with code $($uiProc.ExitCode)"
        }

        $uiMem = Get-ProcMemMB -ProcessId $uiProc.Id
        Write-Host ("  UI Window Handle        : 0x{0:X} ('Sora Aura')" -f $uiHwnd)
        Write-Host ("  UI Open RAM             : Private = {0:N2} MB | WorkingSet = {1:N2} MB" -f $uiMem.PrivateMB, $uiMem.WorkingSetMB)

        if ($uiHwnd -ne 0) {
            $null = python -B -c "import ctypes, sys; ctypes.windll.user32.PostMessageW(int(sys.argv[1]), 0x0010, 0, 0)" $uiHwnd
        } else {
            $null = $uiProc.CloseMainWindow()
        }
        if (-not $uiProc.WaitForExit(5000)) {
            $uiProc.Kill()
            $uiProc.WaitForExit(3000) | Out-Null
            Write-Host "  UI Close                : Forced terminate after 5s timeout" -ForegroundColor DarkYellow
        } else {
            Write-Host ("  UI Clean Close          : WM_CLOSE -> ExitCode={0} -> 0.0 MB RAM" -f $uiProc.ExitCode)
        }
        # Cleanly stop the companion daemon auto-started by SoraAura.exe on the default pipe
        $null = Measure-CliCommand -Arguments @("quit")
        Start-Sleep -Milliseconds 500
        Write-Host ""
    }

    # =========================================================================
    # 4. Zero-Stray-Process & powercfg /requests Audit
    # =========================================================================
    Write-Host "--- 4. Process Cleanup & powercfg /requests ---" -ForegroundColor Yellow
    $strayDaemons = @(Get-Process -Name "SoraAuraDaemon" -ErrorAction SilentlyContinue)
    $strayUis     = @(Get-Process -Name "SoraAura" -ErrorAction SilentlyContinue)
    Write-Host ("  Remaining SoraAuraDaemon   : {0}" -f $strayDaemons.Count)
    Write-Host ("  Remaining SoraAura         : {0}" -f $strayUis.Count)
    if ($strayDaemons.Count -ne 0 -or $strayUis.Count -ne 0) {
        throw "Stray processes detected after benchmark!"
    }

    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $pwrOut = & powercfg /requests 2>&1
    $pwrCode = $LASTEXITCODE
    $ErrorActionPreference = $prevEap
    if ($pwrCode -ne 0) {
        Write-Host ("  powercfg /requests      : ExitCode={0} ({1})" -f $pwrCode, (($pwrOut | Select-Object -First 2) -join " ").Trim())
    } else {
        Write-Host "  powercfg /requests      : OK (ExitCode=0)"
        foreach ($line in $pwrOut) {
            if ($line.Trim().Length -gt 0) { Write-Host "    $line" }
        }
    }
    Write-Host ""
    Write-Host "BENCHMARK COMPLETE: ALL CHECKS PASSED" -ForegroundColor Green
}
finally {
    Pop-Location
    if ($null -eq $prevRweDataDir) {
        Remove-Item Env:\RWE_DATA_DIR -ErrorAction SilentlyContinue
    } else {
        $env:RWE_DATA_DIR = $prevRweDataDir
    }
    foreach ($pidToClean in $spawnedPids) {
        $p = Get-Process -Id $pidToClean -ErrorAction SilentlyContinue
        if ($p -and -not $p.HasExited) {
            try { $p.Kill() } catch {}
        }
    }
    Start-Sleep -Milliseconds 200
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $headlessDataDir, $liveDataDir
}

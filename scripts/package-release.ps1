<#
.SYNOPSIS
    Reproducible local & CI release packager for Sora Aura (Windows x64).

.DESCRIPTION
    Builds hardened, CRT-static, path-scrubbed release binaries (unless -SkipBuild is passed),
    stages the standard distribution layout (bin\, ext\, assets\, licenses\), runs
    scripts\verify-binary.ps1, compresses the portable .zip archive, compiles the Inno Setup
    .exe installer when ISCC.exe is available, writes SHA256SUMS.txt (plus optional minisign
    signature), and optionally deploys cleanly to -DeployDir while removing legacy processes
    and legacy HKCU Run entries.
#>
[CmdletBinding()]
param(
    [string]$Version = "1.1.0",
    [string]$TargetDir = "D:\rwe-build-tmp",
    [string]$OutDir = "",
    [string]$DeployDir = "D:\Save\SoraAura",
    [switch]$Deploy,
    [switch]$SkipBuild,
    [switch]$RequireSigned
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Resolve-IsccPath {
    $cmd = Get-Command "iscc.exe" -ErrorAction SilentlyContinue
    if ($null -ne $cmd -and (Test-Path -LiteralPath $cmd.Source)) {
        return $cmd.Source
    }

    $candidates = @()
    if (-not [string]::IsNullOrWhiteSpace(${env:ProgramFiles(x86)})) {
        $candidates += (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe")
    }
    if (-not [string]::IsNullOrWhiteSpace($env:ProgramFiles)) {
        $candidates += (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
    }
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $candidates += (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    }

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) {
            return $candidate
        }
    }
    return $null
}

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Content
    )
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Stop-RunningSoraAura {
    param([string]$InstallDir)

    if (-not [string]::IsNullOrWhiteSpace($InstallDir)) {
        $cliCandidates = @(
            (Join-Path $InstallDir "bin\SoraAuraCli.exe"),
            (Join-Path $InstallDir "SoraAuraCli.exe"),
            (Join-Path $InstallDir "wallpaper-cli.exe")
        )
        foreach ($existingCli in $cliCandidates) {
            if (Test-Path -LiteralPath $existingCli) {
                Write-Host "Stopping running daemon via $existingCli quit..."
                try {
                    & $existingCli quit | Out-Null
                } catch {
                    Write-Warning "$existingCli quit returned a warning (daemon may not be running): $_"
                }
            }
        }
    }

    $uiNames = @("SoraAura", "wallpaper-ui")
    $allProcNames = @(
        "SoraAuraDaemon",
        "SoraAura",
        "SoraAuraCli",
        "wallpaper-daemon",
        "wallpaper-ui",
        "wallpaper-cli"
    )

    $uiProcs = Get-Process -Name $uiNames -ErrorAction SilentlyContinue
    if ($null -ne $uiProcs) {
        Write-Host "Closing running Sora Aura / legacy UI windows..."
        foreach ($p in $uiProcs) {
            try { $p.CloseMainWindow() | Out-Null } catch {}
        }
    }

    $deadline = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $deadline) {
        $procs = Get-Process -Name $allProcNames -ErrorAction SilentlyContinue
        if ($null -eq $procs -or @($procs).Count -eq 0) {
            break
        }
        Start-Sleep -Milliseconds 200
    }

    $remaining = Get-Process -Name $allProcNames -ErrorAction SilentlyContinue
    if ($null -ne $remaining) {
        Write-Host "Force-stopping remaining Sora Aura / legacy processes..."
        foreach ($p in $remaining) {
            try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {}
        }
        Start-Sleep -Milliseconds 350
    }
}

function Clean-LegacyAutostart {
    param([string]$NewDaemonPath)

    $runKeyPath = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    if (-not (Test-Path -LiteralPath $runKeyPath)) {
        return
    }

    foreach ($legacyName in @("RustWallpaperEngine", "AuraEngine")) {
        $val = Get-ItemProperty -Path $runKeyPath -Name $legacyName -ErrorAction SilentlyContinue
        if ($null -ne $val) {
            Write-Host "Removing legacy HKCU Run autostart entry: $legacyName"
            Remove-ItemProperty -Path $runKeyPath -Name $legacyName -ErrorAction SilentlyContinue
        }
    }

    $current = Get-ItemProperty -Path $runKeyPath -Name "SoraAura" -ErrorAction SilentlyContinue
    if ($null -ne $current -and -not [string]::IsNullOrWhiteSpace($NewDaemonPath)) {
        $desired = "`"$NewDaemonPath`""
        if ($current.SoraAura -ne $desired) {
            Write-Host "Updating HKCU Run\SoraAura -> $desired"
            Set-ItemProperty -Path $runKeyPath -Name "SoraAura" -Value $desired
        }
    }
}

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $repoRoot "dist"
} elseif (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutDir))
}
if (-not [System.IO.Path]::IsPathRooted($TargetDir)) {
    $TargetDir = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $TargetDir))
}
$doDeploy = $Deploy.IsPresent -or $PSBoundParameters.ContainsKey("DeployDir")

Write-Host "=== Sora Aura Release Packager ==="
Write-Host "Version   : $Version"
Write-Host "RepoRoot  : $repoRoot"
Write-Host "TargetDir : $TargetDir"
Write-Host "OutDir    : $OutDir"
if ($doDeploy) {
    Write-Host "DeployDir : $DeployDir"
}

# 0. Regenerate THIRD-PARTY-NOTICES.txt if Python is available
$noticesScript = Join-Path $repoRoot "scripts\generate-notices.py"
$noticesFile = Join-Path $repoRoot "THIRD-PARTY-NOTICES.txt"
if ((Test-Path -LiteralPath $noticesScript) -and (Get-Command "python" -ErrorAction SilentlyContinue)) {
    Write-Host "`n[0/6] Generating THIRD-PARTY-NOTICES.txt..."
    & python $noticesScript
    if ($LASTEXITCODE -ne 0) {
        throw "generate-notices.py failed with exit code $LASTEXITCODE"
    }
}

# 1. Build hardened release binaries
if (-not $SkipBuild) {
    Write-Host "`n[1/6] Building hardened release binaries into $TargetDir..."
    $prevTargetDir = $env:CARGO_TARGET_DIR
    $prevEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
    $prevRustFlags = $env:RUSTFLAGS

    $cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
    $rustupHome = if (-not [string]::IsNullOrWhiteSpace($env:RUSTUP_HOME)) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }

    $flagList = @(
        "-C", "target-feature=+crt-static",
        "-C", "control-flow-guard",
        "-C", "link-arg=/DYNAMICBASE",
        "-C", "link-arg=/HIGHENTROPYVA",
        "-C", "link-arg=/NXCOMPAT",
        "-C", "link-arg=/DEBUG:NONE",
        "--remap-path-prefix=$repoRoot=/sora-aura",
        "--remap-path-prefix=$cargoHome=/cargo",
        "--remap-path-prefix=$rustupHome=/rustup"
    )
    if (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        $flagList += "--remap-path-prefix=$($env:USERPROFILE)=/user"
    }

    try {
        $env:CARGO_TARGET_DIR = $TargetDir
        Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        $env:CARGO_ENCODED_RUSTFLAGS = ($flagList -join [char]0x1f)

        Push-Location $repoRoot
        try {
            Write-Host "  -> Building EXEs (profile=release, panic=abort, lto=fat, +crt-static, CFG)..."
            & cargo build --release --locked -p wallpaper-daemon -p wallpaper-ui -p wallpaper-cli
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --release (EXEs) failed with exit code $LASTEXITCODE"
            }

            Write-Host "  -> Building TAP DLL (profile=release-tap, panic=unwind, +crt-static, CFG)..."
            & cargo build --profile release-tap --locked -p rwe-taskbar-tap
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --profile release-tap (TAP DLL) failed with exit code $LASTEXITCODE"
            }
        } finally {
            Pop-Location
        }
    } finally {
        if ($null -eq $prevTargetDir) { Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue } else { $env:CARGO_TARGET_DIR = $prevTargetDir }
        if ($null -eq $prevEncodedFlags) { Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue } else { $env:CARGO_ENCODED_RUSTFLAGS = $prevEncodedFlags }
        if ($null -eq $prevRustFlags) { Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue } else { $env:RUSTFLAGS = $prevRustFlags }
    }
} else {
    Write-Host "`n[1/6] Skipping cargo build (-SkipBuild)."
}

$releaseDir = Join-Path $TargetDir "release"
$tapReleaseDir = Join-Path $TargetDir "release-tap"
$exeNames = @("SoraAura.exe", "SoraAuraDaemon.exe", "SoraAuraCli.exe")
foreach ($exe in $exeNames) {
    $src = Join-Path $releaseDir $exe
    if (-not (Test-Path -LiteralPath $src)) {
        throw "Required release binary missing: $src"
    }
}
$tapDllSrc = Join-Path $tapReleaseDir "sora_taskbar_tap.dll"
if (-not (Test-Path -LiteralPath $tapDllSrc)) {
    throw "Required TAP DLL missing: $tapDllSrc"
}

# 2. Stage standard portable layout: bin\, ext\, assets\, licenses\
Write-Host "`n[2/6] Staging standard portable distribution layout..."
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$stageName = "SoraAura-v$Version-win64-portable"
$stageDir = Join-Path $OutDir $stageName
if (Test-Path -LiteralPath $stageDir) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force
}

$stageBin = Join-Path $stageDir "bin"
$stageExt = Join-Path $stageDir "ext"
$stageShaders = Join-Path $stageDir "assets\shaders"
$stageWidgets = Join-Path $stageDir "assets\widgets"
$stageLicenses = Join-Path $stageDir "licenses"
New-Item -ItemType Directory -Path $stageBin, $stageExt, $stageShaders, $stageWidgets, $stageLicenses -Force | Out-Null

foreach ($exe in $exeNames) {
    Copy-Item -LiteralPath (Join-Path $releaseDir $exe) -Destination (Join-Path $stageBin $exe) -Force
}
Copy-Item -LiteralPath $tapDllSrc -Destination (Join-Path $stageExt "sora_taskbar_tap.dll") -Force

$shaderSources = Get-ChildItem -Path (Join-Path $repoRoot "assets\shaders") -Filter "*.wgsl" -File
foreach ($shader in $shaderSources) {
    Copy-Item -LiteralPath $shader.FullName -Destination (Join-Path $stageShaders $shader.Name) -Force
}

$widgetsSourceDir = Join-Path $repoRoot "assets\widgets"
if (Test-Path -LiteralPath $widgetsSourceDir) {
    Get-ChildItem -Path $widgetsSourceDir -Directory | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $stageWidgets $_.Name) -Recurse -Force
    }
}

foreach ($doc in @("README.md", "CHANGELOG.md")) {
    $docPath = Join-Path $repoRoot $doc
    if (Test-Path -LiteralPath $docPath) {
        Copy-Item -LiteralPath $docPath -Destination (Join-Path $stageDir $doc) -Force
    }
}
foreach ($lic in @("LICENSE-MIT", "LICENSE-APACHE", "THIRD-PARTY-NOTICES.txt")) {
    $licPath = Join-Path $repoRoot $lic
    if (Test-Path -LiteralPath $licPath) {
        Copy-Item -LiteralPath $licPath -Destination (Join-Path $stageLicenses $lic) -Force
    }
}

# 3. Verify PE hardening, static CRT, path/PDB hygiene, and VERSIONINFO
Write-Host "`n[3/6] Running PE hardening & hygiene verification..."
$verifyScript = Join-Path $repoRoot "scripts\verify-binary.ps1"
if ($RequireSigned) {
    & $verifyScript -Dir $stageDir -RequireSigned
} else {
    & $verifyScript -Dir $stageDir
}
if ($LASTEXITCODE -ne 0) {
    throw "verify-binary.ps1 failed with exit code $LASTEXITCODE"
}

# 4. Create portable .zip archive
Write-Host "`n[4/6] Creating portable zip archive..."
$zipPath = Join-Path $OutDir "SoraAura-v$Version-win64-portable.zip"
if (Test-Path -LiteralPath $zipPath) {
    Remove-Item -LiteralPath $zipPath -Force
}
Compress-Archive -Path $stageDir -DestinationPath $zipPath -CompressionLevel Optimal
Write-Host ("Created: {0} ({1:N2} MB)" -f $zipPath, ((Get-Item -LiteralPath $zipPath).Length / 1MB))

# 5. Build Inno Setup installer when ISCC.exe is available
Write-Host "`n[5/6] Checking for Inno Setup 6 (ISCC.exe)..."
$installerPath = Join-Path $OutDir "SoraAura-v$Version-win64-setup.exe"
$iscc = Resolve-IsccPath
if ($null -ne $iscc) {
    Write-Host "Found ISCC.exe at: $iscc"
    $issFile = Join-Path $repoRoot "packaging\SoraAura.iss"
    & $iscc "/DMyAppVersion=$Version" "/DSourceDir=$stageDir" "/DOutputDir=$OutDir" $issFile
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }
    Write-Host ("Created: {0} ({1:N2} MB)" -f $installerPath, ((Get-Item -LiteralPath $installerPath).Length / 1MB))
} else {
    Write-Warning "ISCC.exe not found; skipping Windows Setup .exe (portable .zip is ready)."
}

# 6. Generate SHA256SUMS.txt (and optional minisign signature)
Write-Host "`n[6/6] Generating SHA256SUMS.txt..."
$checksumTargets = @($zipPath)
if (Test-Path -LiteralPath $installerPath) {
    $checksumTargets += $installerPath
}
$checksumLines = @()
foreach ($artifact in $checksumTargets) {
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    $name = [System.IO.Path]::GetFileName($artifact)
    $checksumLines += "$hash  $name"
}
$checksumFile = Join-Path $OutDir "SHA256SUMS.txt"
Write-Utf8NoBom -Path $checksumFile -Content (($checksumLines -join "`n") + "`n")
Write-Host "Wrote $checksumFile"
Get-Content -LiteralPath $checksumFile | ForEach-Object { Write-Host "  $_" }

if ((Get-Command "minisign" -ErrorAction SilentlyContinue) -and (-not [string]::IsNullOrWhiteSpace($env:MINISIGN_SECRET_KEY))) {
    Write-Host "Signing SHA256SUMS.txt with minisign..."
    & minisign -Sm $checksumFile -s $env:MINISIGN_SECRET_KEY
}

# Optional clean deployment to -DeployDir
if ($doDeploy) {
    Write-Host "`n[Deploy] Deploying Sora Aura v$Version to $DeployDir..."
    Stop-RunningSoraAura -InstallDir $DeployDir

    New-Item -ItemType Directory -Path $DeployDir -Force | Out-Null
    # Clean legacy root binaries & old versioned TAP DLLs from previous flat layouts
    $legacyFlatItems = @(
        "SoraAura.exe", "SoraAuraDaemon.exe", "SoraAuraCli.exe",
        "wallpaper-ui.exe", "wallpaper-daemon.exe", "wallpaper-cli.exe",
        "README.txt"
    )
    foreach ($old in $legacyFlatItems) {
        $oldPath = Join-Path $DeployDir $old
        if (Test-Path -LiteralPath $oldPath) {
            Remove-Item -LiteralPath $oldPath -Force -ErrorAction SilentlyContinue
        }
    }
    Get-ChildItem -Path $DeployDir -Filter "rwe_taskbar_tap*.dll" -File -ErrorAction SilentlyContinue |
        Remove-Item -Force -ErrorAction SilentlyContinue

    foreach ($sub in @("bin", "ext", "assets", "licenses")) {
        $dstSub = Join-Path $DeployDir $sub
        if (Test-Path -LiteralPath $dstSub) {
            Remove-Item -LiteralPath $dstSub -Recurse -Force
        }
        Copy-Item -LiteralPath (Join-Path $stageDir $sub) -Destination $dstSub -Recurse -Force
    }
    foreach ($doc in @("README.md", "CHANGELOG.md")) {
        $srcDoc = Join-Path $stageDir $doc
        if (Test-Path -LiteralPath $srcDoc) {
            Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $DeployDir $doc) -Force
        }
    }

    Clean-LegacyAutostart -NewDaemonPath (Join-Path $DeployDir "bin\SoraAuraDaemon.exe")
    Write-Host "Deployment complete: $DeployDir" -ForegroundColor Green
}

Write-Host "`nDone."

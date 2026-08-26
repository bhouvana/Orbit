<#
.SYNOPSIS
    Build Orbit from source and put it on PATH. One real, idempotent command:

        .\install.ps1

    Real, honest scope (not more than this actually does):
      - requires Rust (cargo) already installed - this script does not
        silently install a toolchain onto your machine without asking;
      - builds real --release binaries via `cargo build --workspace --release`;
      - copies orbit.exe / orbit-core.exe / orbit-tray.exe to
        %LOCALAPPDATA%\Orbit\bin and adds that directory to your user PATH
        (persisted via the registry, the documented mechanism - not a
        session-only $env:PATH edit);
      - does not start Core, does not install the tray/terminal integration
        (`orbit terminal install`) or set anything to auto-start - real,
        separate, opt-in steps, printed at the end, not done silently.

.PARAMETER RepoUrl
    Where to `git clone` from, if this script isn't already being run from
    inside a real Orbit checkout. No default is hardcoded here on purpose -
    this repository has no public remote configured yet (checked via
    `git remote -v` before writing this script, not assumed); pass the real
    URL once one exists, e.g.:
        irm https://raw.githubusercontent.com/<org>/<repo>/main/install.ps1 | iex
    becomes real the moment that URL exists. Until then, the supported path
    is: clone or already have a checkout, then run this script from inside it.

.PARAMETER LinkOnly
    Skip building; only (re)link PATH against an already-built checkout.
#>
[CmdletBinding()]
param(
    [string]$RepoUrl = "",
    [switch]$LinkOnly
)

$ErrorActionPreference = "Stop"

function Write-Step($msg) { Write-Host "==> $msg" -ForegroundColor Cyan }
function Write-Ok($msg)   { Write-Host "    $msg" -ForegroundColor Green }
function Write-Warn2($msg) { Write-Host "    $msg" -ForegroundColor Yellow }

# --- 1. Real prerequisite check, not a silent auto-install ---
Write-Step "Checking prerequisites"
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $cargo) {
    Write-Host "cargo not found on PATH." -ForegroundColor Red
    Write-Host "Install Rust first: https://rustup.rs  (this script won't do it for you unasked)."
    exit 1
}
Write-Ok "cargo found: $($cargo.Source)"

# --- 2. Locate or obtain a real checkout ---
function Test-OrbitCheckout($dir) {
    (Test-Path (Join-Path $dir "Cargo.toml")) -and (Test-Path (Join-Path $dir "crates\orbit-core\Cargo.toml"))
}

$repoDir = $null
if (Test-OrbitCheckout ".") {
    $repoDir = (Resolve-Path ".").Path
    Write-Ok "running from an existing Orbit checkout: $repoDir"
} elseif ($RepoUrl) {
    Write-Step "Cloning $RepoUrl"
    $target = Join-Path $env:TEMP "orbit-install-$([guid]::NewGuid().ToString('N').Substring(0,8))"
    git clone $RepoUrl $target
    if ($LASTEXITCODE -ne 0) { throw "git clone failed" }
    $repoDir = $target
    Write-Ok "cloned to $repoDir"
} else {
    Write-Host "Not inside an Orbit checkout, and no -RepoUrl given." -ForegroundColor Red
    Write-Host "Either cd into a clone first, or pass -RepoUrl <git-url>."
    exit 1
}

# --- 3. Real build ---
if (-not $LinkOnly) {
    Write-Step "cargo build --workspace --release (this takes a while the first time)"
    Push-Location $repoDir
    try {
        cargo build --workspace --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally {
        Pop-Location
    }
    Write-Ok "build succeeded"
}

# --- 4. Copy real binaries to a real, stable location ---
$installDir = Join-Path $env:LOCALAPPDATA "Orbit\bin"
Write-Step "Installing binaries to $installDir"
New-Item -ItemType Directory -Force -Path $installDir | Out-Null

$releaseDir = Join-Path $repoDir "target\release"
$binaries = @("orbit.exe", "orbit-core.exe", "orbit-tray.exe")
$installed = @()
foreach ($bin in $binaries) {
    $src = Join-Path $releaseDir $bin
    if (Test-Path $src) {
        Copy-Item -Force $src (Join-Path $installDir $bin)
        $installed += $bin
        Write-Ok "$bin"
    } else {
        Write-Warn2 "$bin not found in $releaseDir - skipped (real build output only, nothing faked)"
    }
}
if ($installed.Count -eq 0) {
    throw "no real binaries found to install - the release build above did not produce what this script expected"
}

# --- 5. Real, persisted user PATH update (registry, not session-only) ---
Write-Step "Checking user PATH"
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$installDir*") {
    $newPath = if ([string]::IsNullOrEmpty($userPath)) { $installDir } else { "$userPath;$installDir" }
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    $env:Path = "$env:Path;$installDir"  # also usable in *this* session immediately
    Write-Ok "added $installDir to your user PATH (open a new terminal for it to apply everywhere)"
} else {
    Write-Ok "$installDir already on PATH"
}

Write-Host ""
Write-Host "Installed: $($installed -join ', ')" -ForegroundColor Green
Write-Host ""
Write-Host "Next (real, separate, opt-in steps - nothing below ran automatically):"
Write-Host "  orbit-core.exe                 # start Core (add 'Run as Administrator' for live ETW telemetry)"
Write-Host "  orbit doctor                   # real health check: Core reachability, environment, toolchain presence"
Write-Host "  orbit init .                   # understand the workspace you're standing in"
Write-Host "  orbit terminal install         # register a Windows Terminal profile (writes one real file, nothing else)"
Write-Host "  orbit-tray.exe                 # tray icon showing live Core status"

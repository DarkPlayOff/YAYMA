param([switch]$Force)

$ErrorActionPreference = "Stop"

$repoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$srcRoot = Join-Path $repoRoot "src"

# Codegen derives the library stem via cargo metadata. With no default
# toolchain, rustup fails from src/ (the pin lives in rust/) and the stem
# silently falls back to UNKNOWN, breaking the loader (UNKNOWN.dll).
if (-not $env:RUSTUP_TOOLCHAIN) {
    $toolchainToml = Get-Content (Join-Path $srcRoot "rust\rust-toolchain.toml") -Raw
    if ($toolchainToml -match 'channel\s*=\s*"([^"]+)"') {
        $env:RUSTUP_TOOLCHAIN = $Matches[1]
    }
}
$frbStampFile = Join-Path $PSScriptRoot ".codegen-stamp"
$runnerStampFile = Join-Path $PSScriptRoot ".buildrunner-stamp"

function Test-NeedsRun {
    param([string]$StampFile, [object[]]$Files)
    $existing = $Files | Where-Object { $_ -ne $null }
    if ($existing.Count -eq 0) { return $true }
    if (-not (Test-Path $StampFile)) { return $true }
    $latest = ($existing | Measure-Object -Property LastWriteTimeUtc -Maximum).Maximum
    return $latest -gt (Get-Item $StampFile).LastWriteTimeUtc
}

# FRB bindings are generated from Rust only; Dart edits never trigger this.
$frbWatched = @(
    Get-ChildItem -Path (Join-Path $srcRoot "rust\src\api") -Recurse -Filter "*.rs" -File
    Get-ChildItem -Path (Join-Path $srcRoot "rust\src\model") -Recurse -Filter "*.rs" -File
    Get-Item (Join-Path $srcRoot "rust\src\error.rs") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "flutter_rust_bridge.yaml") -ErrorAction SilentlyContinue
)

# build_runner (freezed/source_gen) inputs, mirroring build.yaml
# generate_for: the FRB outputs carrying @freezed, plus lib/src/models/**.
$runnerWatched = @(
    Get-Item (Join-Path $srcRoot "lib\src\rust\error.dart") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "lib\src\rust\model\events.dart") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "lib\src\rust\model\hotkeys.dart") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "lib\src\rust\model\rooms.dart") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "build.yaml") -ErrorAction SilentlyContinue
    Get-Item (Join-Path $srcRoot "pubspec.yaml") -ErrorAction SilentlyContinue
)
$modelsDir = Join-Path $srcRoot "lib\src\models"
if (Test-Path $modelsDir) {
    $runnerWatched += Get-ChildItem -Path $modelsDir -Recurse -Filter "*.dart" -File |
        Where-Object { $_.Name -notmatch '\.(g|freezed)\.dart$' }
}

$needsFrb = $Force -or (Test-NeedsRun $frbStampFile $frbWatched)
# A FRB re-run rewrites the runner inputs, so it always forces build_runner.
$needsRunner = $needsFrb -or (Test-NeedsRun $runnerStampFile $runnerWatched)

if (-not $needsFrb -and -not $needsRunner) {
    Write-Host "codegen-if-needed: no changes to Rust api/model or freezed inputs, skipping."
    exit 0
}

Push-Location $srcRoot
try {
    if ($needsFrb) {
        Write-Host "codegen-if-needed: Rust bridge inputs changed, running flutter_rust_bridge_codegen..."
        flutter_rust_bridge_codegen generate
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        New-Item -ItemType File -Path $frbStampFile -Force | Out-Null
    }

    if ($needsRunner) {
        Write-Host "codegen-if-needed: freezed inputs changed, running build_runner..."
        dart run build_runner build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        New-Item -ItemType File -Path $runnerStampFile -Force | Out-Null
    }
}
finally {
    Pop-Location
}

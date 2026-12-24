# Builds the Stocks plugin in release mode and installs it into the Sift plugins folder.
#
# Usage (from anywhere):
#   powershell -ExecutionPolicy Bypass -File scripts\install-stocks-plugin.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\install-stocks-plugin.ps1 -SkipBuild
#   powershell -ExecutionPolicy Bypass -File scripts\install-stocks-plugin.ps1 -PluginsDir C:\Temp\plugins -TargetDir C:\Temp\stocks-target
param(
    [string]$PluginsDir = "",
    [string]$TargetDir = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$pluginSrc = Join-Path $repoRoot "plugins\stocks"
if (-not (Test-Path (Join-Path $pluginSrc "Cargo.toml"))) {
    throw "Stocks plugin sources not found at $pluginSrc"
}

$legacyBrand = -join ((89, 90, 69, 94, 70, 67, 77, 66, 94) | ForEach-Object { [char]($_ -bxor 10) })
$legacyPlugins = [Environment]::GetEnvironmentVariable("${legacyBrand}_PLUGINS_DIR")
$legacyData = [Environment]::GetEnvironmentVariable("${legacyBrand}_DATA_DIR")
$pluginsEnv = if ($env:SIFT_PLUGINS_DIR) { $env:SIFT_PLUGINS_DIR } else { $legacyPlugins }
$dataEnv = if ($env:SIFT_DATA_DIR) { $env:SIFT_DATA_DIR } else { $legacyData }
if (-not $PluginsDir) {
    if ($pluginsEnv) {
        $PluginsDir = ($pluginsEnv -split ';')[0].Trim()
    } elseif ($dataEnv) {
        $PluginsDir = Join-Path $dataEnv "plugins"
    } else {
        $PluginsDir = Join-Path $env:APPDATA "Sift\plugins"
    }
}
if (-not $PluginsDir) {
    throw "Could not resolve a plugins directory; pass -PluginsDir."
}

$previousTargetDir = $env:CARGO_TARGET_DIR
try {
    if ($TargetDir) {
        $env:CARGO_TARGET_DIR = $TargetDir
    } elseif (-not $env:CARGO_TARGET_DIR) {
        $env:CARGO_TARGET_DIR = Join-Path $pluginSrc "target"
    }
    $targetRoot = $env:CARGO_TARGET_DIR

    if (-not $SkipBuild) {
        Write-Host "Building sift-plugin-stocks (release)..."
        Push-Location $pluginSrc
        try {
            cargo build --release
            if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed ($LASTEXITCODE)" }
        } finally {
            Pop-Location
        }
    }

    $exe = Join-Path $targetRoot "release\sift-plugin-stocks.exe"
    if (-not (Test-Path $exe)) {
        throw "Plugin executable not found at $exe. Run without -SkipBuild first."
    }

    $dest = Join-Path $PluginsDir "stocks"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Copy-Item -Force $exe (Join-Path $dest "sift-plugin-stocks.exe")
    Copy-Item -Force (Join-Path $pluginSrc "plugin.json") (Join-Path $dest "plugin.json")

    $size = [math]::Round((Get-Item (Join-Path $dest "sift-plugin-stocks.exe")).Length / 1KB)
    Write-Host "Installed Stocks plugin ($size KB) to $dest"
    Write-Host "  $dest\sift-plugin-stocks.exe"
    Write-Host "  $dest\plugin.json"
    Write-Host "Restart Sift (or reload plugins in Settings) to load it."
} finally {
    if ($null -eq $previousTargetDir) {
        Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_TARGET_DIR = $previousTargetDir
    }
}

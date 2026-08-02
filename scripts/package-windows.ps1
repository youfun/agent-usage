# Build release CLI + tray and stage a Windows zip under dist/.
# Usage:
#   pwsh ./scripts/package-windows.ps1
#   pwsh ./scripts/package-windows.ps1 -Version 0.2.0
param(
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

if (-not $Version) {
    $toml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
    if ($toml -match '(?ms)\[workspace\.package\].*?version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "failed to read workspace version from Cargo.toml"
    }
}

Write-Host "==> cargo build --release -p agent-usage-cli -p agent-usage-tray"
cargo build --release -p agent-usage-cli -p agent-usage-tray
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$stage = Join-Path $Root "dist\stage-windows"
$dist = Join-Path $Root "dist"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage, $dist | Out-Null

Copy-Item (Join-Path $Root "target\release\agent-usage.exe") $stage
Copy-Item (Join-Path $Root "target\release\agent-usage-tray.exe") $stage
$ico = Join-Path $Root "crates\agent-usage-tray\assets\AppIcon.ico"
if (Test-Path $ico) { Copy-Item $ico $stage }

@"
Agent Usage $Version (windows-x64)

Files:
  agent-usage.exe        CLI
  agent-usage-tray.exe   System tray (single-instance)
  AppIcon.ico            Shortcut icon

Run:
  .\agent-usage.exe status
  .\agent-usage-tray.exe
"@ | Set-Content -Encoding utf8 (Join-Path $stage "README-release.txt")

$zipName = "agent-usage-$Version-windows-x64.zip"
$zipPath = Join-Path $dist $zipName
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath -Force

Write-Host "Done: $zipPath"
Get-Item $zipPath | Format-List FullName, Length

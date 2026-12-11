# Builds the release binaries and assembles dist\CMBCoreDownloader (portable folder + installer script).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
. "$PSScriptRoot\env.ps1"
Set-Location $root
cargo build --release -p cmb-app -p cmb-host
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$out = Join-Path $root 'dist\CMBCoreDownloader'
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "$root\target\release\cmb-app.exe", "$root\target\release\cmb-host.exe" $out
Copy-Item -Recurse "$root\browser-ext" "$out\browser-ext"
Copy-Item "$PSScriptRoot\install.ps1", "$PSScriptRoot\uninstall.ps1", "$PSScriptRoot\install.cmd", "$PSScriptRoot\uninstall.cmd" $out
Copy-Item "$root\README.md" "$out\README.md"
Copy-Item "$root\README.vi.md", "$root\LICENSE" $out
Write-Output "Created: $out"

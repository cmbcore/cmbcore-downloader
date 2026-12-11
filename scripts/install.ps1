# Installs CMBCore Downloader for the current user (no admin rights needed).
# Double-click install.cmd, or run:  powershell -ExecutionPolicy Bypass -File install.ps1
$ErrorActionPreference = 'Stop'
$src = $PSScriptRoot
$dest = Join-Path $env:LOCALAPPDATA 'Programs\CMBCore Downloader'
Get-Process cmb-app, cmb-host -ErrorAction SilentlyContinue | Stop-Process -Force
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item "$src\cmb-app.exe", "$src\cmb-host.exe" $dest -Force
if (Test-Path "$dest\browser-ext") { Remove-Item -Recurse -Force "$dest\browser-ext" }
Copy-Item -Recurse "$src\browser-ext" "$dest\browser-ext"
if (Test-Path "$src\ffmpeg.exe") { Copy-Item "$src\ffmpeg.exe" $dest -Force }

# Native messaging host com.cmbcore.downloader (Chrome, Edge, Chromium, Brave, Vivaldi, Opera, Firefox)
$p = Start-Process "$dest\cmb-app.exe" -ArgumentList '--register-host' -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Could not register the native messaging host" }

$shell = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))) {
    $lnk = $shell.CreateShortcut((Join-Path $dir 'CMBCore Downloader.lnk'))
    $lnk.TargetPath = "$dest\cmb-app.exe"; $lnk.WorkingDirectory = $dest; $lnk.IconLocation = "$dest\cmb-app.exe,0"; $lnk.Save()
}
Start-Process "$dest\cmb-app.exe"
Write-Output "Installed to $dest"
Write-Output "Browser extension: open chrome://extensions or edge://extensions, turn on Developer mode, click Load unpacked and select $dest\browser-ext"

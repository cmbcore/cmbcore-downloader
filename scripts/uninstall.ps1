# Removes CMBCore Downloader for the current user (the download list in %APPDATA% is kept).
$dest = Join-Path $env:LOCALAPPDATA 'Programs\CMBCore Downloader'
Get-Process cmb-app, cmb-host -ErrorAction SilentlyContinue | Stop-Process -Force
if (Test-Path "$dest\cmb-app.exe") { Start-Process "$dest\cmb-app.exe" -ArgumentList '--unregister-host' -Wait }
Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'CMBCore Downloader' -ErrorAction SilentlyContinue
foreach ($dir in @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))) {
    Remove-Item (Join-Path $dir 'CMBCore Downloader.lnk') -ErrorAction SilentlyContinue
}
Remove-Item -Recurse -Force $dest -ErrorAction SilentlyContinue
Write-Output "CMBCore Downloader was removed. Your download list is kept in $env:APPDATA\CMBCore Downloader"

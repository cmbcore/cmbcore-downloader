# Load the MSVC + Rust build environment into the current PowerShell session.
# Usage:  . .\scripts\env.ps1
$bat = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
if (-not (Test-Path $bat)) { $bat = Get-ChildItem "${env:ProgramFiles}\Microsoft Visual Studio\2022\*\VC\Auxiliary\Build\vcvars64.bat" | Select-Object -First 1 -ExpandProperty FullName }
cmd /c "`"$bat`" >nul 2>nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
}
# Git's coreutils `link` must not shadow MSVC link.exe
$clean = (($env:Path -split ';') | Where-Object { $_ -and $_ -notmatch 'Git\\usr\\bin' }) -join ';'
$env:Path = "$env:USERPROFILE\.cargo\bin;$clean"


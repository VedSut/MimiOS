# Быстрая замена Mimi.exe в уже собранном work\install.wim (без повторного 07_shell)
$ErrorActionPreference = 'Continue'
$B = 'D:\MimiOS-build'; $M = "$B\mount"; $SRC = Split-Path $PSScriptRoot -Parent
& dism.exe /English /Mount-Image "/ImageFile:$B\work\install.wim" /Index:1 "/MountDir:$M"
if ($LASTEXITCODE -ne 0) { throw "mount -> $LASTEXITCODE" }
Copy-Item "$SRC\apps\mimi\target\release\Mimi.exe" "$M\Windows\MimiOS\Mimi.exe" -Force
& dism.exe /English /Unmount-Image "/MountDir:$M" /Commit
if ($LASTEXITCODE -ne 0) { throw "commit -> $LASTEXITCODE" }
Write-Host 'patched'

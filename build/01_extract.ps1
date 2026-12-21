# Шаг 1: из официального ESD достаём носитель, WinPE (Setup) и Windows 10 Pro.
$ErrorActionPreference = 'Stop'
$B   = 'D:\MimiOS-build'
$ESD = "$B\downloads\win10_ru_x64.esd"
$ISO = "$B\iso"; $W = "$B\work"
New-Item -ItemType Directory -Force $ISO, $W | Out-Null
function Run($exe, $argv) { & $exe @argv; if ($LASTEXITCODE -ne 0) { throw "$exe failed: $LASTEXITCODE" } }

if (-not (Test-Path "$ISO\setup.exe")) {
  Write-Host '== media files (index 1)'
  Run dism @('/English', '/Apply-Image', "/ImageFile:$ESD", '/Index:1', "/ApplyDir:$ISO")
}
if (-not (Test-Path "$W\boot_src.wim")) {
  Write-Host '== Windows Setup PE (index 3)'
  Run dism @('/English', '/Export-Image', "/SourceImageFile:$ESD", '/SourceIndex:3', "/DestinationImageFile:$W\boot_src.wim", '/Compress:max', '/Bootable')
}
if (-not (Test-Path "$W\pro_src.wim")) {
  Write-Host '== Windows 10 Pro (index 7)'
  Run dism @('/English', '/Export-Image', "/SourceImageFile:$ESD", '/SourceIndex:7', "/DestinationImageFile:$W\pro_src.wim", '/Compress:max', '/CheckIntegrity')
}
Write-Host 'extract done'

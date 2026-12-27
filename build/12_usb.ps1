# Записать MimiOS на флешку: MBR + FAT32 (UEFI и BIOS), файлы из D:\MimiOS-build\stage (то же, что в ISO).
# Запускать от администратора. Флешка стирается целиком.
param([int]$Disk = 1, [string]$Model = 'DataTraveler')
$ErrorActionPreference = 'Stop'
$B = 'D:\MimiOS-build'; $STAGE = "$B\stage"
$status = "$B\work\12_usb.status"
'running' | Set-Content $status
try {
  $d = Get-CimInstance Win32_DiskDrive | Where-Object Index -eq $Disk
  if (-not $d -or $d.InterfaceType -ne 'USB' -or $d.Model -notlike "*$Model*" -or $d.Size -gt 128GB) { throw "диск $Disk не похож на флешку $Model" }
  $img = Get-ChildItem "$STAGE\sources\install*" -Include install.esd, install*.swm
  if (-not $img) { throw 'нет stage: сначала 04_iso.ps1' }
  $letter = 'E'
  if (Test-Path "${letter}:\" ) {
    $owner = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='${letter}:'" | Get-CimAssociatedInstance -ResultClassName Win32_DiskPartition | Get-CimAssociatedInstance -ResultClassName Win32_DiskDrive
    if ($owner.Index -ne $Disk) { $letter = 'U' }
  }
  $dp = "$env:TEMP\mimios_usb.txt"
  @"
select disk $Disk
clean
convert mbr
create partition primary
format fs=fat32 quick label=MIMIOS
active
assign letter=$letter
exit
"@ | Set-Content -Encoding ASCII $dp
  if ($img | Where-Object Length -gt 4294967295) { throw "образ больше 4 ГБ не влезет на FAT32: соберите с 11_rebuild_iso.ps1 -Split" }
  $ErrorActionPreference = 'Continue'
  & diskpart.exe /s $dp
  if ($LASTEXITCODE -ne 0) { throw "diskpart -> $LASTEXITCODE" }
  Start-Sleep 3
  & robocopy.exe $STAGE "${letter}:\" /E /R:1 /W:1 /NP /NFL /NDL /NJH
  if ($LASTEXITCODE -ge 8) { throw "robocopy -> $LASTEXITCODE" }
  & "$STAGE\boot\bootsect.exe" /nt60 "${letter}:" /mbr /force
  foreach ($f in $img) {
    $a = (Get-FileHash $f.FullName -Algorithm SHA1).Hash
    $b = (Get-FileHash "${letter}:\sources\$($f.Name)" -Algorithm SHA1).Hash
    if ($a -ne $b) { throw "$($f.Name) на флешке не совпадает" }
  }
  "ok ${letter}: $b" | Set-Content $status
} catch {
  "fail $($_.Exception.Message)" | Set-Content $status
  throw
}

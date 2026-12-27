# Упаковка обработанного образа в install.esd для выпуска (recovery-сжатие, около 20–30 минут).
# -Split: в install.swm, install2.swm… Файл больше 4 ГБ не влезает на флешку FAT32, а .esd DISM делить не умеет, только .wim
param([switch]$Split)
$ErrorActionPreference = 'Continue'
$B = 'D:\MimiOS-build'
Remove-Item "$B\iso\sources\install.esd", "$B\iso\sources\install.wim", "$B\iso\sources\install*.swm" -Force -ErrorAction SilentlyContinue
if ($Split) {
  $tmp = "$B\work\install_split.wim"   # экспорт выбрасывает то, на что образ больше не ссылается
  Remove-Item $tmp -Force -ErrorAction SilentlyContinue
  & dism.exe /English /Export-Image "/SourceImageFile:$B\work\install.wim" /SourceIndex:1 "/DestinationImageFile:$tmp" /Compress:max "/DestinationName:MimiOS 10 Lite"
  if ($LASTEXITCODE -ne 0) { throw "export -> $LASTEXITCODE" }
  & dism.exe /English /Split-Image "/ImageFile:$tmp" "/SWMFile:$B\iso\sources\install.swm" /FileSize:3800
  if ($LASTEXITCODE -ne 0) { throw "split -> $LASTEXITCODE" }
  Remove-Item $tmp -Force
  Get-ChildItem "$B\iso\sources\install*.swm" | ForEach-Object { "{0} {1:N2} GB" -f $_.Name, ($_.Length / 1GB) }
  return
}
& dism.exe /English /Export-Image "/SourceImageFile:$B\work\install.wim" /SourceIndex:1 "/DestinationImageFile:$B\iso\sources\install.esd" /Compress:recovery "/DestinationName:MimiOS 10 Lite"
if ($LASTEXITCODE -ne 0) { throw "export -> $LASTEXITCODE" }
'{0:N2} GB' -f ((Get-Item "$B\iso\sources\install.esd").Length / 1GB)
if ((Get-Item "$B\iso\sources\install.esd").Length -gt 4294967295) { Write-Host "install.esd больше 4 ГБ: на FAT32 не влезет, нужен -Split" }

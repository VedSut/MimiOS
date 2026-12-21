# Упаковка обработанного образа в install.esd для выпуска (recovery-сжатие, около 20–30 минут)
$ErrorActionPreference = 'Continue'
$B = 'D:\MimiOS-build'
Remove-Item "$B\iso\sources\install.esd", "$B\iso\sources\install.wim" -Force -ErrorAction SilentlyContinue
& dism.exe /English /Export-Image "/SourceImageFile:$B\work\install.wim" /SourceIndex:1 "/DestinationImageFile:$B\iso\sources\install.esd" /Compress:recovery "/DestinationName:MimiOS 10 Lite"
if ($LASTEXITCODE -ne 0) { throw "export -> $LASTEXITCODE" }
'{0:N2} GB' -f ((Get-Item "$B\iso\sources\install.esd").Length / 1GB)

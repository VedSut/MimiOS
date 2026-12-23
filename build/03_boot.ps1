# Шаг 3: среда установки (boot.wim из Windows Setup PE): вместо setup.exe запускается MimiSetup.
$ErrorActionPreference = 'Continue'  # stderr утилит не исключение; DISM проверяется по коду
$B   = 'D:\MimiOS-build'
$BM  = "$B\bmount"
$SRC = Split-Path $PSScriptRoot -Parent
function Dism { & dism.exe /English @args; if ($LASTEXITCODE -ne 0) { throw "dism $args -> $LASTEXITCODE" } }

if (-not (Test-Path "$BM\Windows\System32\winpeshl.exe")) {
  Copy-Item "$B\work\boot_src.wim" "$B\work\boot.wim" -Force
  New-Item -ItemType Directory -Force $BM | Out-Null
  Dism /Mount-Image "/ImageFile:$B\work\boot.wim" /Index:1 "/MountDir:$BM"
}

Write-Host '== MimiSetup'
New-Item -ItemType Directory -Force "$BM\MimiOS\Drivers" | Out-Null
Copy-Item "$SRC\installer\target\release\MimiSetup.exe" "$BM\MimiOS\MimiSetup.exe" -Force
# логотип загрузки: HackBGRT (ставится установщиком, только если Secure Boot выключена)
$HB = "$B\downloads\tools\hb\HackBGRT-2.6.0"
New-Item -ItemType Directory -Force "$BM\MimiOS\HackBGRT" | Out-Null
Copy-Item "$HB\efi-signed\bootx64.efi" "$BM\MimiOS\HackBGRT\loader.efi" -Force
Copy-Item "$SRC\art\out\boot\splash.bmp" "$BM\MimiOS\HackBGRT\splash.bmp" -Force
@"
boot=MS
image= path=splash.bmp
resolution=-1x-1
log=0
debug=0
"@ | Set-Content -Encoding ASCII "$BM\MimiOS\HackBGRT\config.txt"
# winpeshl: сначала wpeinit (PnP, сеть, звук), потом Mimi. Закрылась Mimi = перезагрузка.
@"
[LaunchApps]
%SYSTEMROOT%\System32\wpeinit.exe
%SYSTEMDRIVE%\MimiOS\MimiSetup.exe
"@ | Set-Content -Encoding ASCII "$BM\Windows\System32\winpeshl.ini"

Write-Host '== audio stack for WinPE (wave mapper, resampler, ACM codecs)'
# Setup PE уже содержит audiosrv/AudioEndpointBuilder/HD Audio, но без msacm32.drv (wave mapper)
# и resampledmo.dll waveOut отвечает BADDEVICEID. Файлы взяты из того же образа 19045.3803.
& robocopy.exe "$B\work\pe_audio" "$BM\Windows\System32" /E /B /R:0 /W:0 /NFL /NDL /NJH /NJS | Out-Null
& reg.exe load HKLM\pSOFT "$BM\Windows\System32\config\SOFTWARE" | Out-Null
& reg.exe import "$PSScriptRoot\pe_audio.reg" 2>&1 | Out-Null
$ok = (& reg.exe query 'HKLM\pSOFT\Microsoft\Windows NT\CurrentVersion\Drivers32' /v wavemapper) -match 'msacm32'
[gc]::Collect(); Start-Sleep 1
& reg.exe unload HKLM\pSOFT | Out-Null
if (-not $ok) { throw 'pe_audio.reg not applied' }

if ((Test-Path "$B\drivers") -and (Get-ChildItem "$B\drivers" -Recurse -Filter *.inf)) {
  Write-Host '== drivers (build-time) -> WinPE'
  Dism "/Image:$BM" /Add-Driver "/Driver:$B\drivers" /Recurse /ForceUnsigned
}

# место в памяти под драйвер видеокарты (slim.rs: около 260 МБ); в исходном образе записано 32 МБ
Dism "/Image:$BM" /Set-ScratchSpace:512

Write-Host '== unmount + export'
Dism /Unmount-Image "/MountDir:$BM" /Commit
Remove-Item "$B\work\boot_final.wim" -Force -ErrorAction SilentlyContinue
Dism /Export-Image "/SourceImageFile:$B\work\boot.wim" /SourceIndex:1 "/DestinationImageFile:$B\work\boot_final.wim" /Compress:max /Bootable "/DestinationName:MimiOS Setup"
Write-Host 'boot image done'

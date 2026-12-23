# Этап 1 кастомизации: ~30 процессов в простое, своя тема окон (светлая/тёмная), свои значки.
# Работает поверх уже обработанного work\install.wim (результат 02_install.ps1).
param([switch]$NoCommit)
$ErrorActionPreference = 'Continue'   # stderr утилит не исключение; DISM проверяется по коду
$B    = 'D:\MimiOS-build'
$M    = "$B\mount"
$WIM  = "$B\work\install.wim"
$SRC  = Split-Path $PSScriptRoot -Parent
Start-Transcript "$B\work\05_stage1.log" -Force | Out-Null
. "$PSScriptRoot\lib_regforce.ps1"

function Step($t) { Write-Host "== $t" }
function Dism { & dism.exe /English @args; if ($LASTEXITCODE -ne 0) { throw "dism $args -> $LASTEXITCODE" } }
# PS 5.1 выбрасывает пустой аргумент при вызове exe, поэтому значение по умолчанию пишется через /ve
function RegAdd($key, $name, $type, $val) {
  # массив задаётся присваиванием: if (...) { @('/ve') } развернул бы его в строку
  if ($name -eq '') { [string[]]$v = @('/ve') } else { [string[]]$v = @('/v', $name) }
  $out = $null | & reg.exe add $key $v /t $type /d $val /f 2>&1
  if ($LASTEXITCODE -ne 0) { Write-Host "  reg FAIL: $key [$name] $out" }
}
function SetDword($key, $name, $val) { RegAdd $key $name REG_DWORD $val }
function SetStr($key, $name, $val)   { RegAdd $key $name REG_SZ $val }
function SetExp($key, $name, $val)   { RegAdd $key $name REG_EXPAND_SZ $val }
function Own($path) {
  if (Test-Path -LiteralPath $path) {
    $r = if (Test-Path -LiteralPath $path -PathType Container) { '/r' } else { '' }
    & takeown.exe /f $path $r /d Y 2>&1 | Out-Null
    & icacls.exe $path /grant '*S-1-5-32-544:F' /t /c /q 2>&1 | Out-Null
  }
}

if (-not (Test-Path "$M\Windows\explorer.exe")) {
  Step 'mount'
  Dism /Mount-Image "/ImageFile:$WIM" /Index:1 "/MountDir:$M"
}
$W = "$M\Windows"
$MI = "$W\MimiOS"
New-Item -ItemType Directory -Force "$MI\icons", "$W\Resources\Themes\MimiOS\ru-RU", "$W\Resources\Themes\MimiOS\en-US" | Out-Null

# ------------------------------------------------------------------ файлы: тема, SecureUxTheme, значки
Step 'files: window theme, SecureUxTheme, icons'
Copy-Item "$SRC\theme\out\MimiOS\*.msstyles" "$W\Resources\Themes\MimiOS\" -Force
foreach ($lang in 'ru-RU', 'en-US') {
  $mui = "$W\Resources\Themes\aero\$lang\aero.msstyles.mui"
  if (Test-Path $mui) {
    foreach ($v in 'mimios_light', 'mimios_dark') { Copy-Item $mui "$W\Resources\Themes\MimiOS\$lang\$v.msstyles.mui" -Force }
  }
}
$sut = "$B\downloads\tools\sut_x"
Own "$W\System32\SecureUxTheme4.dll"; Own "$W\SysWOW64\SecureUxTheme4.dll"
Copy-Item "$sut\System64\SecureUxTheme4.dll", "$sut\System64\ThemeUiProxy.dll" "$W\System32\" -Force
Copy-Item "$sut\System\SecureUxTheme4.dll", "$sut\System\ThemeUiProxy.dll" "$W\SysWOW64\" -Force
Copy-Item "$SRC\art\icons\*.ico" "$MI\icons\" -Force
Copy-Item "$PSScriptRoot\oem\MimiOS\keepoff.cmd" "$MI\keepoff.cmd" -Force
Copy-Item "$PSScriptRoot\oem\Setup\MimiOS\post\power.cmd" "$W\Setup\MimiOS\post\power.cmd" -Force
Copy-Item "$SRC\installer\target\release\MimiSetup.exe" "$W\Setup\MimiOS\MimiSetup.exe" -Force
Copy-Item "$PSScriptRoot\oem\Setup\MimiOS\post\cleanup.cmd" "$W\Setup\MimiOS\post\cleanup.cmd" -Force

# .theme: светлая (фиолетовый акцент) и тёмная (розовый акцент), обои те же
$wall = '%SystemRoot%\Web\Wallpaper\Windows\img0.jpg'
foreach ($t in @(
    @{ n = 'MimiOS Light'; f = 'mimios_light'; mode = 'Light'; col = '0XC45C54E6' },
    @{ n = 'MimiOS Dark';  f = 'mimios_dark';  mode = 'Dark';  col = '0XC4E86A92' })) {
  @"
[Theme]
DisplayName=$($t.n)

[Control Panel\Desktop]
Wallpaper=$wall
WallpaperStyle=10
TileWallpaper=0

[VisualStyles]
Path=%SystemRoot%\resources\Themes\MimiOS\$($t.f).msstyles
ColorStyle=NormalColor
Size=NormalSize
AutoColorization=0
ColorizationColor=$($t.col)
SystemMode=$($t.mode)
AppMode=$($t.mode)

[MasterThemeSelector]
MTSM=RJSPBS
"@ | Set-Content -Encoding Unicode "$W\Resources\Themes\$($t.f).theme"
}

# ------------------------------------------------------------------ реестр
Step 'registry'
& reg.exe load HKLM\zSYS  "$W\System32\config\SYSTEM"   | Out-Null
& reg.exe load HKLM\zSOFT "$W\System32\config\SOFTWARE" | Out-Null
& reg.exe load HKLM\zDEF  "$M\Users\Default\NTUSER.DAT" | Out-Null
try {
  $S = 'HKLM\zSYS\ControlSet001'
  $SW = 'HKLM\zSOFT'
  $D = 'HKLM\zDEF'

  # svchost: все службы группы в одном процессе, как в Atlas (иначе при >3,5 ГБ ОЗУ каждая отдельно)
  SetDword "$S\Control" SvcHostSplitThresholdInKB 0xFFFFFFFF

  # службы. Исходные значения Start пишутся в services_default.txt, чтобы Mimi Settings могла вернуть
  $off = @(
    # печать и сканеры
    'Spooler', 'PrintNotify', 'PrintWorkflowUserSvc', 'Fax', 'StiSvc',
    # WpnService и WpnUserService не трогаем: без платформы уведомлений NVIDIA App не запускает свою фоновую часть
    # диагностика, отчёты, телеметрия
    'DPS', 'WdiServiceHost', 'WdiSystemHost', 'diagsvc', 'WerSvc', 'wercplsupport', 'TroubleshootingSvc',
    'dmwappushservice', 'TrkWks', 'DusmSvc',
    # синхронизация, контакты, сообщения, буфер обмена между устройствами
    'CDPSvc', 'CDPUserSvc', 'OneSyncSvc', 'PimIndexMaintenanceSvc', 'UnistoreSvc', 'UserDataSvc',
    'MessagingService', 'cbdhsvc', 'CaptureService', 'BcastDVRUserService', 'P9RdrService', 'AarSvc',
    'CredentialEnrollmentManagerUserSvc', 'PenService',
    # карты, геолокация, датчики, телефон, платежи, демо
    'lfsvc', 'MapsBroker', 'SensorService', 'SensrSvc', 'SensorDataService', 'PhoneSvc', 'TapiSrv',
    'SEMgrSvc', 'RetailDemo', 'wisvc', 'WalletService', 'SmsRouter', 'WpcMonSvc', 'icssvc',
    # сеть: обнаружение, UPnP, IPv6-туннели, удалённый рабочий стол, общий доступ
    'SSDPSRV', 'upnphost', 'FDResPub', 'fdPHost', 'lmhosts', 'iphlpsvc', 'SharedAccess', 'NcdAutoSetup',
    'lltdsvc', 'TermService', 'SessionEnv', 'UmRdpService', 'RemoteRegistry', 'PolicyAgent', 'LanmanServer',
    'AJRouter', 'ALG', 'NetTcpPortSharing', 'WinRM', 'p2psvc', 'p2pimsvc', 'PNRPsvc', 'PNRPAutoReg',
    # Hyper-V гостевые службы, смарт-карты, биометрия, Windows Hello, офлайн-файлы
    'HvHost', 'vmickvpexchange', 'vmicguestinterface', 'vmicshutdown', 'vmicheartbeat', 'vmicvmsession',
    'vmicrdv', 'vmictimesync', 'vmicvss', 'SCardSvr', 'ScDeviceEnum', 'SCPolicySvc', 'CertPropSvc',
    'WbioSrvc', 'NgcSvc', 'NgcCtnrSvc', 'CscService', 'wlidsvc', 'SgrmBroker',
    # прочее: SysMain (предзагрузка), автозапуск носителей, магазин, смешанная реальность, корп. функции
    'SysMain', 'ShellHWDetection', 'InstallService', 'PushToInstall', 'DisplayEnhancementService',
    'MixedRealityOpenXRSvc', 'spectrum', 'perceptionsimulation', 'SharedRealitySvc', 'NaturalAuthentication',
    'wcncsvc', 'WFDSConMgrSvc', 'embeddedmode', 'EntAppSvc', 'DmEnrollmentSvc', 'DialogBlockingService',
    'uhssvc', 'WMPNetworkSvc', 'AppVClient', 'UevAgentService', 'WarpJITSvc', 'tzautoupdate', 'MsKeyboardFilter',
    # сенсорная клавиатура и панель эмодзи (TextInputHost). RmSvc не трогаем: без неё
    # не работают переключатели Wi-Fi, Bluetooth и режима полёта в быстрых настройках, а сама она запускается по требованию
    'TabletInputService'
  )
  # то же, что отключает 02_install.ps1: там защищённые ключи молча не записывались
  $off02 = 'WinDefend', 'WdNisSvc', 'WdNisDrv', 'WdFilter', 'WdBoot', 'Sense', 'SecurityHealthService', 'wscsvc',
    'SgrmAgent', 'wuauserv', 'UsoSvc', 'WaaSMedicSvc', 'DoSvc', 'DiagTrack', 'XblAuthManager', 'XblGameSave',
    'XboxNetApiSvc', 'WSearch', 'edgeupdate', 'edgeupdatem', 'MicrosoftEdgeElevationService', 'PcaSvc',
    'diagnosticshub.standardcollector.service'
  $log = New-Object System.Collections.Generic.List[string]
  foreach ($svc in $off) {
    $k = "Registry::HKEY_LOCAL_MACHINE\zSYS\ControlSet001\Services\$svc"
    if (Test-Path $k) {
      $old = (Get-ItemProperty $k -Name Start -ErrorAction SilentlyContinue).Start
      $log.Add("$svc=$old")
      ForceSet "$S\Services\$svc" Start dword 4
    }
  }
  foreach ($svc in $off02) {
    if (Test-Path "Registry::HKEY_LOCAL_MACHINE\zSYS\ControlSet001\Services\$svc") { ForceSet "$S\Services\$svc" Start dword 4 }
  }
  # проверка: что осталось не выключенным
  $left = @($off + $off02 | Where-Object {
    $k = "Registry::HKEY_LOCAL_MACHINE\zSYS\ControlSet001\Services\$_"
    (Test-Path $k) -and (Get-ItemProperty $k -Name Start -ErrorAction SilentlyContinue).Start -ne 4 })
  Write-Host "  still on: $($left -join ', ')"

  # синхронизация настроек (SettingSyncHost) и вопрос «Разрешить обнаружение в сети?»
  SetDword "$SW\Policies\Microsoft\Windows\SettingSync" DisableSettingSync 2
  SetDword "$SW\Policies\Microsoft\Windows\SettingSync" DisableSettingSyncUserOverride 1
  ForceSet "$S\Control\Network\NewNetworkWindowOff" '' sz ''
  # при повторном запуске службы уже выключены: исходный список не перезаписываем
  if (-not (Test-Path "$MI\services_default.txt")) { $log | Set-Content -Encoding ASCII "$MI\services_default.txt" }
  Write-Host "  services off: $($log.Count)"

  # уведомления, центр уведомлений, фоновые приложения
  SetDword "$D\Software\Policies\Microsoft\Windows\Explorer" DisableNotificationCenter 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\PushNotifications" ToastEnabled 0
  SetDword "$SW\Policies\Microsoft\Windows\AppPrivacy" LetAppsRunInBackground 2
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications" GlobalUserDisabled 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" BackgroundAppGlobalToggle 0
  # поиск: без Bing, без Кортаны, без значка на панели (свой поиск Mimi появится на этапе 2)
  SetDword "$SW\Policies\Microsoft\Windows\Windows Search" AllowCortana 0
  SetDword "$SW\Policies\Microsoft\Windows\Windows Search" DisableWebSearch 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" SearchboxTaskbarMode 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" BingSearchEnabled 0
  # без кнопки «Люди», представления задач и «Новостей»
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced" ShowTaskViewButton 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\People" PeopleBand 0

  # SecureUxTheme: winlogon подгружает хук, и система принимает несертифицированную тему
  $ifeo = "$SW\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\winlogon.exe"
  SetStr   $ifeo VerifierDlls 'SecureUxTheme4.dll'
  SetDword $ifeo GlobalFlag 0x100

  # тема по умолчанию для новых профилей: MimiOS Dark
  $tm = "$D\Software\Microsoft\Windows\CurrentVersion\ThemeManager"
  SetExp   $tm DllName '%SystemRoot%\resources\Themes\MimiOS\mimios_dark.msstyles'
  SetStr   $tm ColorName 'NormalColor'
  SetStr   $tm SizeName 'NormalSize'
  SetStr   $tm ThemeActive '1'
  SetExp   "$D\Software\Microsoft\Windows\CurrentVersion\Themes" CurrentTheme '%SystemRoot%\resources\Themes\mimios_dark.theme'
  SetExp   "$SW\Microsoft\Windows\CurrentVersion\Themes" InstallTheme '%SystemRoot%\resources\Themes\mimios_dark.theme'
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize" ColorPrevalence 1
  SetDword "$D\Software\Microsoft\Windows\DWM" ColorPrevalence 1

  # ---------------------------------------------------------------- значки
  $ico = '%SystemRoot%\MimiOS\icons'
  $si = "$SW\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons"
  foreach ($p in @(@('3', 'folder'), @('4', 'folder'), @('0', 'file'), @('1', 'file'), @('2', 'file'),
                   @('7', 'drive_usb'), @('8', 'drive'), @('9', 'drive_net'), @('10', 'drive_net'),
                   @('11', 'drive_disc'), @('12', 'drive_disc'), @('15', 'this_pc'), @('17', 'network'),
                   @('31', 'recycle_empty'), @('32', 'recycle_full'))) {
    ForceSet $si $p[0] exp "$ico\$($p[1]).ico,0"
  }
  ForceSet "$SW\Microsoft\Windows\CurrentVersion\Explorer\DriveIcons\C\DefaultIcon" '' exp "$ico\drive_system.ico,0"
  # «Этот компьютер», корзина, сеть, папка пользователя и известные папки (через классы текущего пользователя)
  # пользовательские классы живут в UsrClass.dat, а не в NTUSER.DAT: пишем в системные классы
  $cls = "$SW\Classes\CLSID"
  $map = @{
    '{20D04FE0-3AEA-1069-A2D8-08002B30309D}' = 'this_pc'
    '{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}' = 'network'
    '{59031a47-3f72-44a7-89c5-5595fe6b30ee}' = 'folder_user'
    '{d3162b92-9365-467a-956b-92703aca08af}' = 'folder_documents'
    '{088e3905-0323-4b02-9826-5d99428e115f}' = 'folder_downloads'
    '{3dfdf296-dbec-4fb4-81d1-6a3438bcf4de}' = 'folder_music'
    '{24ad3ad4-a569-4530-98e1-ab02f9417aa8}' = 'folder_pictures'
    '{f86fa3ab-70d2-4fc7-9c99-fcbf05467f3a}' = 'folder_videos'
    '{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}' = 'folder_desktop'
    '{679f85cb-0220-4080-b29b-5540cc05aab6}' = 'folder_favorite'
  }
  foreach ($g in $map.Keys) { ForceSet "$cls\$g\DefaultIcon" '' exp "$ico\$($map[$g]).ico,0" }
  # известные папки профиля: Windows создаёт их по FolderDescriptions и берёт значок оттуда
  $fd = "$SW\Microsoft\Windows\CurrentVersion\Explorer\FolderDescriptions"
  $kfd = @{
    '{374DE290-123F-4565-9164-39C4925E467B}' = 'folder_downloads'
    '{7d83ee9b-2244-4e70-b1f5-5393042af1e4}' = 'folder_downloads'
    '{FDD39AD0-238F-46AF-ADB4-6C85480369C7}' = 'folder_documents'
    '{f42ee2d3-909f-4907-8871-4c22fc0bf756}' = 'folder_documents'
    '{33E28130-4E1E-4676-835A-98395C3BC3BB}' = 'folder_pictures'
    '{0ddd015d-b06c-45d5-8c4c-f59713854639}' = 'folder_pictures'
    '{4BD8D571-6D19-48D3-BE97-422220080E43}' = 'folder_music'
    '{a0c69a99-21c8-4671-8703-7934162fcf1d}' = 'folder_music'
    '{18989B1D-99B5-455B-841C-AB7C74E4DDFC}' = 'folder_videos'
    '{35286a68-3c57-41a1-bbb1-0eae73d76c95}' = 'folder_videos'
    '{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}' = 'folder_desktop'
    '{754AC886-DF64-4CBA-86B5-F7FBF4FBCEF5}' = 'folder_desktop'
    '{5E6C858F-0E22-4760-9AFE-EA3317B67173}' = 'folder_user'
  }
  foreach ($g in $kfd.Keys) {
    if (Test-Path "Registry::HKEY_LOCAL_MACHINE\zSOFT\Microsoft\Windows\CurrentVersion\Explorer\FolderDescriptions\$g") {
      ForceSet "$fd\$g" Icon exp "$ico\$($kfd[$g]).ico,0"
    }
  }
  # картинки открывает «Просмотр фотографий»: значок берётся с его ProgId
  foreach ($pv in 'PhotoViewer.FileAssoc.Tiff', 'PhotoViewer.FileAssoc.Png', 'PhotoViewer.FileAssoc.Jpeg', 'PhotoViewer.FileAssoc.Gif', 'PhotoViewer.FileAssoc.Bitmap') {
    ForceSet "$SW\Classes\$pv\DefaultIcon" '' exp "$ico\file_image.ico,0"
  }
  # значки рабочего стола читаются ещё и из Explorer\CLSID профиля
  $dcl = "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID"
  foreach ($g in '{20D04FE0-3AEA-1069-A2D8-08002B30309D}', '{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}', '{59031a47-3f72-44a7-89c5-5595fe6b30ee}') {
    SetExp "$dcl\$g\DefaultIcon" '' "$ico\$($map[$g]).ico,0"
  }
  foreach ($rb in "$cls\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon", "$dcl\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon") {
    ForceSet $rb '' exp "$ico\recycle_empty.ico,0"
    ForceSet $rb 'Empty' exp "$ico\recycle_empty.ico,0"
    ForceSet $rb 'Full' exp "$ico\recycle_full.ico,0"
  }

  # типы файлов: значок ставится на ProgId, который сейчас связан с расширением
  $groups = @{
    'file_text'    = 'txt', 'log', 'ini', 'md', 'cfg', 'csv'
    'file_image'   = 'png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp', 'tif', 'tiff'
    'file_audio'   = 'mp3', 'wav', 'flac', 'ogg', 'm4a', 'aac', 'wma', 'opus'
    'file_video'   = 'mp4', 'mkv', 'avi', 'mov', 'webm', 'wmv', 'm4v'
    'file_archive' = 'zip', '7z', 'rar', 'tar', 'gz', 'xz', 'cab'
    'file_code'    = 'json', 'xml', 'yml', 'yaml', 'py', 'js', 'ts', 'css', 'c', 'cpp', 'h', 'rs', 'ps1', 'bat', 'cmd', 'reg'
  }
  $n = 0
  foreach ($icon in $groups.Keys) {
    foreach ($ext in $groups[$icon]) {
      $ek = "Registry::HKEY_LOCAL_MACHINE\zSOFT\Classes\.$ext"
      $prog = if (Test-Path $ek) { (Get-Item $ek).GetValue('') } else { $null }
      if (-not $prog) {
        # у расширения нет обработчика: свой ProgId только со значком (открытие спросит программу)
        $prog = "MimiOS.$icon"
        SetStr "$SW\Classes\.$ext" '' $prog
      }
      ForceSet "$SW\Classes\$prog\DefaultIcon" '' exp "$ico\$icon.ico,0"
      $n++
    }
  }
  Write-Host "  file types: $n"
}
finally {
  [gc]::Collect(); Start-Sleep 1
  foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { & reg.exe unload "HKLM\$h" | Out-Null }
}

# значки известных папок в профиле по умолчанию (desktop.ini)
Step 'default profile folder icons'
$kf = @{ 'Documents' = 'folder_documents'; 'Downloads' = 'folder_downloads'; 'Music' = 'folder_music';
         'Pictures' = 'folder_pictures'; 'Videos' = 'folder_videos'; 'Desktop' = 'folder_desktop'; 'Favorites' = 'folder_favorite' }
foreach ($f in $kf.Keys) {
  $ini = "$M\Users\Default\$f\desktop.ini"
  if (Test-Path -LiteralPath $ini) {
    & attrib.exe -s -h -r $ini
    $txt = Get-Content -LiteralPath $ini -Encoding Unicode
    $txt = $txt | Where-Object { $_ -notmatch '^IconResource=' }
    $i = [array]::IndexOf($txt, '[.ShellClassInfo]')
    if ($i -lt 0) { Write-Host "  no [.ShellClassInfo] in $f\desktop.ini: $($txt[0..2] -join ' | ')" }
    if ($i -ge 0) {
      $txt = @($txt[0..$i]) + "IconResource=%SystemRoot%\MimiOS\icons\$($kf[$f]).ico,0" + @($txt[($i + 1)..($txt.Count - 1)])
      $txt | Set-Content -LiteralPath $ini -Encoding Unicode
    }
    & attrib.exe +s +h $ini
  }
}

# поиск Windows (SearchApp.exe) больше не нужен: свой поиск Mimi появится на этапе 2
Step 'remove SearchApp'
foreach ($app in 'Microsoft.Windows.Search_cw5n1h2txyewy', 'Microsoft.Windows.Cortana_cw5n1h2txyewy') {
  $p = "$W\SystemApps\$app"
  if (Test-Path $p) { Own $p; Remove-Item $p -Recurse -Force -ErrorAction SilentlyContinue; Write-Host "  - $app" }
}

if (-not $NoCommit) {
  Step 'unmount (commit)'
  Dism /Unmount-Image "/MountDir:$M" /Commit
}
Stop-Transcript | Out-Null
Write-Host 'stage 1 done'

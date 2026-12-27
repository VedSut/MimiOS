# Шаг 2: облегчение и оформление Windows 10 Pro (install.wim), упаковка в install.esd.
# Запуск от администратора. Образ монтируется в D:\MimiOS-build\mount.
param([switch]$SkipCleanup, [switch]$SkipExport)
# Continue: stderr утилит (takeown, reg) в PS 5.1 иначе становится исключением; DISM проверяется явно
$ErrorActionPreference = 'Continue'
$B   = 'D:\MimiOS-build'
$M   = "$B\mount"
$SRC = Split-Path $PSScriptRoot -Parent           # Documents\MimiOS
$WIM = "$B\work\install.wim"
$ISO = "$B\iso"
$LOG = "$B\work\02_install.log"
Start-Transcript $LOG -Force | Out-Null

function Step($t) { Write-Host "`n== $t" -ForegroundColor Cyan }
function Dism { & dism.exe /English @args; if ($LASTEXITCODE -ne 0) { throw "dism $args -> $LASTEXITCODE" } }
function Reg  { $null | & reg.exe @args 2>&1 | Out-Null; $LASTEXITCODE }  # пустой stdin: reg не может зависнуть на вопросе
function SetDword($key, $name, $val) { & reg.exe add $key /v $name /t REG_DWORD /d $val /f | Out-Null }
function SetStr($key, $name, $val)   { & reg.exe add $key /v $name /t REG_SZ /d $val /f | Out-Null }
function Own($path) {
  if (Test-Path -LiteralPath $path) {
    if (Test-Path -LiteralPath $path -PathType Container) {
      & takeown.exe /f $path /r /d Y 2>&1 | Out-Null
      & icacls.exe $path /grant '*S-1-5-32-544:F' /t /c /q 2>&1 | Out-Null
    } else {
      & takeown.exe /f $path 2>&1 | Out-Null
      & icacls.exe $path /grant '*S-1-5-32-544:F' /c /q 2>&1 | Out-Null
    }
  }
}
function Remove-Junk($path) { if (Test-Path -LiteralPath $path) { Own $path; Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue; Write-Host "  - $path" } }

# ------------------------------------------------------------------ монтирование
if (-not (Test-Path "$M\Windows\explorer.exe")) {
  Step 'mount'
  if (-not (Test-Path $WIM)) { Copy-Item "$B\work\pro_src.wim" $WIM }
  New-Item -ItemType Directory -Force $M | Out-Null
  Dism /Mount-Image "/ImageFile:$WIM" /Index:1 "/MountDir:$M"
}

# ------------------------------------------------------------------ приложения
Step 'provisioned apps'
$keep = 'Microsoft.WindowsCalculator', 'Microsoft.DesktopAppInstaller', 'Microsoft.VCLibs.140.00'
Get-AppxProvisionedPackage -Path $M | Where-Object { $keep -notcontains $_.DisplayName } | ForEach-Object {
  Write-Host "  - $($_.DisplayName)"
  Remove-AppxProvisionedPackage -Path $M -PackageName $_.PackageName | Out-Null
}

Step 'capabilities'
$capPrefixes = 'App.StepsRecorder', 'App.Support.QuickAssist', 'Browser.InternetExplorer', 'Hello.Face', 'Language.Handwriting',
  'Language.OCR', 'Language.Speech', 'Language.TextToSpeech', 'MathRecognizer', 'Microsoft.Windows.PowerShell.ISE',
  'Microsoft.Windows.WordPad', 'OneCoreUAP.OneSync', 'Print.Fax.Scan', 'Print.Management.Console'
Get-WindowsCapability -Path $M | Where-Object { $_.State -eq 'Installed' } | Where-Object {
  $n = $_.Name; $capPrefixes | Where-Object { $n.StartsWith($_) } } | ForEach-Object {
  Write-Host "  - $($_.Name)"
  Remove-WindowsCapability -Path $M -Name $_.Name | Out-Null
}

Step 'optional features'
foreach ($f in 'WorkFolders-Client', 'Printing-XPSServices-Features', 'MSRDC-Infrastructure') {
  & dism.exe /English "/Image:$M" /Disable-Feature "/FeatureName:$f" /NoRestart | Out-Null
}
Write-Host '  + NetFx3 (.NET 3.5 для старых игр)'
Dism "/Image:$M" /Enable-Feature /FeatureName:NetFx3 /All /LimitAccess "/Source:$ISO\sources\sxs"

Step 'system apps, Edge, OneDrive, Defender files'
$sys = 'Microsoft.MicrosoftEdgeDevToolsClient_8wekyb3d8bbwe', 'Microsoft.Windows.PeopleExperienceHost_cw5n1h2txyewy',
  'Microsoft.Windows.SecHealthUI_cw5n1h2txyewy', 'Microsoft.XboxGameCallableUI_cw5n1h2txyewy', 'ParentalControls_cw5n1h2txyewy',
  'microsoft.windows.narratorquickstart_8wekyb3d8bbwe', 'Microsoft.Windows.CallingShellApp_cw5n1h2txyewy',
  'Microsoft.Windows.SecureAssessmentBrowser_cw5n1h2txyewy', 'Microsoft.BioEnrollment_cw5n1h2txyewy'
foreach ($s in $sys) { Remove-Junk "$M\Windows\SystemApps\$s" }
foreach ($p in 'Edge', 'EdgeUpdate', 'EdgeCore', 'EdgeWebView', 'Temp') { Remove-Junk "$M\Program Files (x86)\Microsoft\$p" }
Remove-Junk "$M\ProgramData\Microsoft\Windows\Start Menu\Programs\Microsoft Edge.lnk"
Remove-Junk "$M\Users\Public\Desktop\Microsoft Edge.lnk"
Remove-Junk "$M\Windows\System32\OneDriveSetup.exe"
Remove-Junk "$M\Windows\SysWOW64\OneDriveSetup.exe"
foreach ($p in "$M\Program Files\Windows Defender", "$M\Program Files (x86)\Windows Defender",
               "$M\Program Files\Windows Defender Advanced Threat Protection", "$M\ProgramData\Microsoft\Windows Defender",
               "$M\Windows\System32\SecurityHealthService.exe", "$M\Windows\System32\SecurityHealthSystray.exe",
               "$M\Windows\System32\SecurityHealthHost.exe", "$M\Windows\System32\drivers\wd") { Remove-Junk $p }

# ------------------------------------------------------------------ реестр
Step 'registry'
& reg.exe load HKLM\zSYS  "$M\Windows\System32\config\SYSTEM"   | Out-Null
& reg.exe load HKLM\zSOFT "$M\Windows\System32\config\SOFTWARE" | Out-Null
& reg.exe load HKLM\zDEF  "$M\Users\Default\NTUSER.DAT"         | Out-Null
try {
  $S = 'HKLM\zSYS\ControlSet001'
  # службы: защитник, обновления, телеметрия, Xbox, поиск-индексатор, Edge
  $off = 'WinDefend', 'WdNisSvc', 'WdNisDrv', 'WdFilter', 'WdBoot', 'Sense', 'SecurityHealthService', 'wscsvc', 'SgrmBroker',
         'SgrmAgent', 'wuauserv', 'UsoSvc', 'WaaSMedicSvc', 'DoSvc', 'DiagTrack', 'dmwappushservice', 'MapsBroker', 'lfsvc',
         'RetailDemo', 'WerSvc', 'XblAuthManager', 'XblGameSave', 'XboxNetApiSvc', 'WSearch', 'edgeupdate', 'edgeupdatem',
         'MicrosoftEdgeElevationService', 'PcaSvc', 'diagnosticshub.standardcollector.service'
  foreach ($svc in $off) {
    if ((Reg query "$S\Services\$svc") -eq 0) { SetDword "$S\Services\$svc" Start 4; Write-Host "  svc off: $svc" }
  }
  foreach ($svc in 'edgeupdate', 'edgeupdatem', 'MicrosoftEdgeElevationService') { Reg delete "$S\Services\$svc" /f | Out-Null }
  SetDword "$S\Control\Power" HibernateEnabled 0
  SetDword "$S\Control\Power" HibernateEnabledDefault 0
  SetDword "$S\Control\Session Manager\Power" HiberbootEnabled 0
  SetDword "$S\Control\FileSystem" LongPathsEnabled 1
  SetDword "$S\Control\CrashControl" DisplayParameters 1

  $W = 'HKLM\zSOFT'
  $P = "$W\Policies\Microsoft"
  # защитник и SmartScreen
  SetDword "$P\Windows Defender" DisableAntiSpyware 1
  SetDword "$P\Windows Defender\Real-Time Protection" DisableRealtimeMonitoring 1
  SetDword "$P\Windows Defender\Spynet" SpynetReporting 0
  SetDword "$P\Windows Defender\Spynet" SubmitSamplesConsent 2
  SetDword "$P\Windows\System" EnableSmartScreen 0
  SetStr   "$W\Microsoft\Windows\CurrentVersion\Explorer" SmartScreenEnabled Off
  SetDword "$P\Windows Defender Security Center\Notifications" DisableNotifications 1
  Reg delete "$W\Microsoft\Windows\CurrentVersion\Run" /v SecurityHealth /f | Out-Null
  # обновления
  SetDword "$P\Windows\WindowsUpdate\AU" NoAutoUpdate 1
  SetDword "$P\Windows\WindowsUpdate" DoNotConnectToWindowsUpdateInternetLocations 1
  SetDword "$P\Windows\WindowsUpdate" ExcludeWUDriversInQualityUpdate 1
  SetDword "$W\Microsoft\Windows\CurrentVersion\DriverSearching" SearchOrderConfig 0
  # телеметрия, реклама, подсказки
  SetDword "$P\Windows\DataCollection" AllowTelemetry 0
  SetDword "$P\Windows\DataCollection" DoNotShowFeedbackNotifications 1
  SetDword "$P\Windows\CloudContent" DisableWindowsConsumerFeatures 1
  SetDword "$P\Windows\CloudContent" DisableSoftLanding 1
  SetDword "$P\Windows\CloudContent" DisableCloudOptimizedContent 1
  SetDword "$P\Windows\AdvertisingInfo" DisabledByGroupPolicy 1
  SetDword "$P\Windows\System" EnableActivityFeed 0
  SetDword "$P\Windows\System" PublishUserActivities 0
  SetDword "$P\Windows\System" UploadUserActivities 0
  SetDword "$P\Windows\Windows Search" AllowCortana 0
  SetDword "$P\Windows\Windows Search" DisableWebSearch 1
  SetDword "$P\Windows\Windows Search" ConnectedSearchUseWeb 0
  SetDword "$P\Windows\Windows Feeds" EnableFeeds 0
  SetDword "$P\Windows\Windows Error Reporting" Disabled 1
  SetDword "$P\Windows\GameDVR" AllowGameDVR 0
  SetDword "$P\Windows\OneDrive" DisableFileSyncNGSC 1
  SetDword "$P\MicrosoftEdge\Main" AllowPrelaunch 0
  SetDword "$W\Microsoft\EdgeUpdate" DoNotUpdateToEdgeWithChromium 1
  SetDword "$W\Microsoft\Windows\CurrentVersion\ReserveManager" ShippedWithReserves 0
  SetDword "$W\Microsoft\Windows\CurrentVersion\Policies\Explorer" UseDefaultTile 1
  SetDword "$W\Microsoft\Windows\CurrentVersion\Policies\Explorer" HideSCAMeetNow 1
  foreach ($u in 'Microsoft Edge', 'Microsoft Edge Update', 'Microsoft EdgeWebView') {
    Reg delete "$W\Microsoft\Windows\CurrentVersion\Uninstall\$u" /f | Out-Null
    Reg delete "$W\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\$u" /f | Out-Null
  }
  # «Объёмные объекты» в «Этот компьютер»
  Reg delete "$W\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{0DB7E03F-FC29-4DC6-9020-FF41B59E513A}" /f | Out-Null
  Reg delete "$W\WOW6432Node\Microsoft\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{0DB7E03F-FC29-4DC6-9020-FF41B59E513A}" /f | Out-Null
  # сведения о системе
  $oem = "$W\Microsoft\Windows\CurrentVersion\OEMInformation"
  SetStr $oem Manufacturer 'MimiOS'
  SetStr $oem Model 'MimiOS 10 Lite (Windows 10 Pro 22H2)'
  SetStr $oem Logo 'C:\Windows\System32\oobe\info\mimios.bmp'
  SetStr $oem SupportHours 'Mimi всегда рядом'
  SetStr "$W\Microsoft\Windows NT\CurrentVersion" RegisteredOrganization 'MimiOS'
  # классический просмотрщик фотографий
  $pv = "$W\Microsoft\Windows Photo Viewer\Capabilities\FileAssociations"
  foreach ($e in '.jpg', '.jpeg', '.jpe', '.jfif', '.png', '.bmp', '.dib', '.gif', '.ico', '.tif', '.tiff', '.wdp') { SetStr $pv $e 'PhotoViewer.FileAssoc.Tiff' }

  # планировщик: телеметрия, обновления, защитник, Edge
  $tc = "$W\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache"
  $tasks = 'Microsoft\Windows\Application Experience', 'Microsoft\Windows\Customer Experience Improvement Program',
    'Microsoft\Windows\Autochk\Proxy', 'Microsoft\Windows\DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector',
    'Microsoft\Windows\Feedback', 'Microsoft\Windows\Windows Error Reporting', 'Microsoft\Windows\UpdateOrchestrator',
    'Microsoft\Windows\WindowsUpdate', 'Microsoft\Windows\WaaSMedic', 'Microsoft\Windows\Windows Defender',
    'Microsoft\Windows\CloudExperienceHost', 'Microsoft\Windows\Maps', 'Microsoft\Windows\XblGameSave',
    'Microsoft\Windows\InstallService', 'Microsoft\Windows\Flighting', 'Microsoft\Windows\PI',
    'MicrosoftEdgeUpdateTaskMachineCore', 'MicrosoftEdgeUpdateTaskMachineUA'
  $treeRoot = "Registry::HKEY_LOCAL_MACHINE\zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree"
  foreach ($t in $tasks) {
    $node = Join-Path $treeRoot $t
    if (Test-Path $node) {
      # Id в реестре хранится с завершающим NUL: через reg.exe он обрезал бы командную строку
      # (терялся /f, и reg ждал ответа). Удаляем через провайдер реестра PowerShell.
      $ids = @(Get-ChildItem $node -Recurse -ErrorAction SilentlyContinue | ForEach-Object { $_.GetValue('Id') }) + @((Get-Item $node).GetValue('Id'))
      $tcp = "Registry::HKEY_LOCAL_MACHINE\zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache"
      foreach ($id in $ids | Where-Object { $_ } | ForEach-Object { $_.Trim([char]0, ' ') }) {
        foreach ($k in 'Tasks', 'Plain', 'Logon', 'Boot', 'Maintenance') {
          Remove-Item -LiteralPath "$tcp\$k\$id" -Recurse -Force -ErrorAction SilentlyContinue
        }
      }
      Remove-Item -LiteralPath $node -Recurse -Force -ErrorAction SilentlyContinue
      Write-Host "  task: $t"
    }
    Remove-Junk "$M\Windows\System32\Tasks\$t"
  }

  # профиль по умолчанию: тёмная тема, акцент Mimi, без рекламы и мусора на панели
  $D = 'HKLM\zDEF'
  $cdm = "$D\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager"
  foreach ($v in 'ContentDeliveryAllowed', 'FeatureManagementEnabled', 'OemPreInstalledAppsEnabled', 'PreInstalledAppsEnabled',
                 'PreInstalledAppsEverEnabled', 'SilentInstalledAppsEnabled', 'SoftLandingEnabled', 'SystemPaneSuggestionsEnabled',
                 'RotatingLockScreenEnabled', 'RotatingLockScreenOverlayEnabled', 'SubscribedContentEnabled',
                 'SubscribedContent-310093Enabled', 'SubscribedContent-338387Enabled', 'SubscribedContent-338388Enabled',
                 'SubscribedContent-338389Enabled', 'SubscribedContent-338393Enabled', 'SubscribedContent-353694Enabled',
                 'SubscribedContent-353696Enabled', 'SubscribedContent-353698Enabled') { SetDword $cdm $v 0 }
  Reg delete "$D\Software\Microsoft\Windows\CurrentVersion\Run" /v OneDriveSetup /f | Out-Null
  $th = "$D\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
  SetDword $th AppsUseLightTheme 0
  SetDword $th SystemUsesLightTheme 0
  SetDword $th EnableTransparency 1
  SetDword $th ColorPrevalence 0
  # акцент: розовый Mimi (#E86A92) и оттенки
  $acc = "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent"
  & reg.exe add $acc /v AccentPalette /t REG_BINARY /d FFB9D100FF9BBE00F47CA600E86A9200C24E76009C3A5C006E27410088179800 /f | Out-Null
  SetDword $acc AccentColorMenu 0xFF926AE8
  SetDword $acc StartColorMenu  0xFF764EC2
  SetDword "$D\Software\Microsoft\Windows\DWM" AccentColor 0xFF926AE8
  SetDword "$D\Software\Microsoft\Windows\DWM" ColorizationColor 0xC4E86A92
  SetDword "$D\Software\Microsoft\Windows\DWM" ColorizationAfterglow 0xC4E86A92
  SetDword "$D\Software\Microsoft\Windows\DWM" ColorPrevalence 0
  SetStr   "$D\Control Panel\Desktop" AutoColorization 0
  SetStr   "$D\Control Panel\Desktop" Wallpaper 'C:\Windows\Web\Wallpaper\Windows\img0.jpg'
  SetStr   "$D\Control Panel\Desktop" WallpaperStyle 10
  SetStr   "$D\Control Panel\Desktop" MenuShowDelay 100
  # мышь без акселерации (для игр), залипание клавиш не спрашивает
  SetStr   "$D\Control Panel\Mouse" MouseSpeed 0
  SetStr   "$D\Control Panel\Mouse" MouseThreshold1 0
  SetStr   "$D\Control Panel\Mouse" MouseThreshold2 0
  SetStr   "$D\Control Panel\Accessibility\StickyKeys" Flags 506
  $adv = "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"
  SetDword $adv HideFileExt 0
  SetDword $adv LaunchTo 1
  SetDword $adv ShowTaskViewButton 0
  SetDword $adv ShowCortanaButton 0
  SetDword $adv Start_TrackDocs 0
  SetDword "$adv\People" PeopleBand 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" SearchboxTaskbarMode 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" BingSearchEnabled 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Search" CortanaConsent 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Feeds" ShellFeedsTaskbarViewMode 2
  SetDword "$D\Software\Policies\Microsoft\Windows\Explorer" DisableSearchBoxSuggestions 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize" StartupDelayInMSec 0
  SetDword "$D\System\GameConfigStore" GameDVR_Enabled 0
  SetDword "$D\Software\Microsoft\GameBar" AutoGameModeEnabled 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo" Enabled 0
  SetDword "$D\Software\Microsoft\Siuf\Rules" NumberOfSIUFInPeriod 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Privacy" TailoredExperiencesWithDiagnosticDataEnabled 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement" ScoobeSystemSettingEnabled 0
}
finally {
  [gc]::Collect(); Start-Sleep 1
  foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { & reg.exe unload "HKLM\$h" | Out-Null }
}

# ------------------------------------------------------------------ файлы MimiOS
Step 'branding'
$art = "$SRC\art\out"
Get-ChildItem $art -Recurse -File | ForEach-Object {
  $rel = $_.FullName.Substring($art.Length + 1)
  $dst = Join-Path $M $rel
  New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
  if (Test-Path $dst) { & takeown.exe /f $dst 2>&1 | Out-Null; & icacls.exe $dst /grant '*S-1-5-32-544:F' /q 2>&1 | Out-Null }
  Copy-Item $_.FullName $dst -Force
}
Write-Host "  wallpapers, lock screen, avatars, OEM logo"

Step 'setup files'
$oem = "$SRC\build\oem"
Copy-Item "$oem\Setup\*" "$M\Windows\Setup\" -Recurse -Force
Copy-Item "$SRC\installer\target\release\MimiSetup.exe" "$M\Windows\Setup\MimiOS\MimiSetup.exe" -Force
New-Item -ItemType Directory -Force "$M\Windows\Setup\MimiOS\payload" | Out-Null
Copy-Item "$B\payload\*.exe" "$M\Windows\Setup\MimiOS\payload\" -Force
$shell = "$M\Users\Default\AppData\Local\Microsoft\Windows\Shell"
New-Item -ItemType Directory -Force $shell | Out-Null
Copy-Item "$SRC\build\LayoutModification.xml" "$shell\LayoutModification.xml" -Force
Dism "/Image:$M" "/Import-DefaultAppAssociations:$SRC\build\DefaultAssociations.xml"

# ------------------------------------------------------------------ драйверы при сборке
if ((Test-Path "$B\drivers") -and (Get-ChildItem "$B\drivers" -Recurse -Filter *.inf)) {
  Step 'drivers (build-time)'
  Dism "/Image:$M" /Add-Driver "/Driver:$B\drivers" /Recurse /ForceUnsigned
}

# ------------------------------------------------------------------ сжатие
if (-not $SkipCleanup) {
  Step 'component cleanup (WinSxS)'
  # после отключения компонентов офлайн остаются отложенные операции (0x800f0806), и ResetBase
  # недоступен: тогда обычная очистка, а если и она не идёт, просто пропускаем шаг
  & dism.exe /English "/Image:$M" /Cleanup-Image /StartComponentCleanup /ResetBase
  if ($LASTEXITCODE -ne 0) {
    & dism.exe /English "/Image:$M" /Cleanup-Image /StartComponentCleanup
    if ($LASTEXITCODE -ne 0) { Write-Host '  cleanup skipped (pending operations)' }
  }
}
Step 'unmount'
Dism /Unmount-Image "/MountDir:$M" /Commit
if (-not $SkipExport) {
  Step 'export install.esd'
  Remove-Item "$ISO\sources\install.esd", "$ISO\sources\install.wim", "$ISO\sources\install*.swm" -Force -ErrorAction SilentlyContinue
  Dism /Export-Image "/SourceImageFile:$WIM" /SourceIndex:1 "/DestinationImageFile:$ISO\sources\install.esd" /Compress:recovery "/DestinationName:MimiOS 10 Lite"
  '{0:N2} GB' -f ((Get-Item "$ISO\sources\install.esd").Length / 1GB)
}
Stop-Transcript | Out-Null
Write-Host 'install image done'

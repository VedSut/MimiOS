# Этапы 2–5: оболочка Mimi (док, Пуск, поиск, питомец), Mimi Files, Mimi Settings, Mimi Monitor,
# голосовые звуки системы, экран блокировки. Работает поверх work\install.wim после 05_stage1.ps1.
param([switch]$NoCommit)
$ErrorActionPreference = 'Continue'
$B    = 'D:\MimiOS-build'
$M    = "$B\mount"
$WIM  = "$B\work\install.wim"
$SRC  = Split-Path $PSScriptRoot -Parent
Start-Transcript "$B\work\07_shell.log" -Force | Out-Null
. "$PSScriptRoot\lib_regforce.ps1"

function Step($t) { Write-Host "== $t" }
function Dism { & dism.exe /English @args; if ($LASTEXITCODE -ne 0) { throw "dism $args -> $LASTEXITCODE" } }
function RegAdd($key, $name, $type, $val) {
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

# ------------------------------------------------------------------ файлы
Step 'files'
# OneDrive удалён, а его ярлык для новых пользователей оставался в Пуске
Remove-Item "$M\Users\Default\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\OneDrive.lnk" -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$MI\sounds", "$MI\conpty", "$W\Web\Screen" | Out-Null
# консоль для Mimi Terminal: встроенная в Windows 10 не передаёт программам колесо мыши
Copy-Item "$SRC\apps\mimi\assets\conpty\*" "$MI\conpty\" -Force
Copy-Item "$SRC\apps\mimi\target\release\Mimi.exe" "$MI\Mimi.exe" -Force
# первый вход (выбор программ и оформления из установщика) выполняет MimiSetup внутри системы
Copy-Item "$SRC\installer\target\release\MimiSetup.exe" "$W\Setup\MimiOS\MimiSetup.exe" -Force
Copy-Item "$PSScriptRoot\oem\Setup\Scripts\SetupComplete.cmd" "$W\Setup\Scripts\SetupComplete.cmd" -Force
Copy-Item "$PSScriptRoot\oem\Setup\MimiOS\steps.txt" "$W\Setup\MimiOS\steps.txt" -Force
$snd = Get-ChildItem "$SRC\apps\mimi\sounds\*.wav"
$snd | Copy-Item -Destination "$MI\sounds\" -Force
Write-Host "  sounds: $($snd.Count)"
Copy-Item "$SRC\art\out\Windows\Web\Screen\mimios_lock.jpg" "$W\Web\Screen\mimios_lock.jpg" -Force
# фон экрана приветствия (служба MimiGreet, apps\mimi\src\greet.rs)
Copy-Item "$SRC\art\out\Windows\Web\Screen\mimios_welcome.png" "$W\Web\Screen\mimios_welcome.png" -Force
# курсоры-лапки (art\make_cursors.py)
New-Item -ItemType Directory -Force "$W\Cursors\MimiOS" | Out-Null
Copy-Item "$SRC\art\out\Windows\Cursors\MimiOS\*" "$W\Cursors\MimiOS\" -Force

# StartMenuExperienceHost обязателен: без него explorer на любое дошедшее до него нажатие Win показывает
# «Критическая ошибка: меню "Пуск" не работает». Нет в образе — берём из исходного вместе с правами.
$smh = 'Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy'
if (-not (Test-Path "$M\$smh\StartMenuExperienceHost.exe")) {
  Step 'start menu host'
  $R = "$B\srcmount"
  New-Item -ItemType Directory -Force $R | Out-Null
  Dism /Mount-Image "/ImageFile:$B\work\pro_src.wim" /Index:1 "/MountDir:$R" /ReadOnly
  try {
    & robocopy.exe "$R\$smh" "$M\$smh" /E /COPYALL /B /R:0 /W:0 /NFL /NDL /NJH | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "robocopy startmenu -> $LASTEXITCODE" }
    & icacls.exe "$M\$smh" /setowner 'NT SERVICE\TrustedInstaller' /T /C /Q | Out-Null
  } finally { Dism /Unmount-Image "/MountDir:$R" /Discard }
}
foreach ($f in 'StartMenuExperienceHost.exe', 'StartUI.dll', 'AppxManifest.xml', 'resources.pri') {
  if (-not (Test-Path "$M\$smh\$f")) { throw "в образе нет $smh\${f}: без него «Пуск» показывает ошибку" }
}

# ------------------------------------------------------------------ реестр
Step 'registry'
& reg.exe load HKLM\zSYS  "$W\System32\config\SYSTEM"   | Out-Null
& reg.exe load HKLM\zSOFT "$W\System32\config\SOFTWARE" | Out-Null
& reg.exe load HKLM\zDEF  "$M\Users\Default\NTUSER.DAT" | Out-Null
# без кустов реестра образ вышел бы без служб и настроек. В контейнере приложения (сессия Claude) reg load не работает:
# запускать через планировщик
foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { & reg.exe query "HKLM\$h" 2>&1 | Out-Null; if ($LASTEXITCODE -ne 0) { throw "реестр образа не подключился: $h" } }
try {
  $SW = 'HKLM\zSOFT'
  $D = 'HKLM\zDEF'
  $exe = 'C:\Windows\MimiOS\Mimi.exe'
  $exeE = '%SystemRoot%\MimiOS\Mimi.exe'

  # оболочка при входе каждого пользователя
  SetExp "$SW\Microsoft\Windows\CurrentVersion\Run" MimiShell "`"$exeE`" --shell"
  # без задержки запуска программ автозагрузки
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize" StartupDelayInMSec 0

  # диспетчер задач (Ctrl+Shift+Esc, Ctrl+Alt+Del) -> Mimi Monitor
  SetStr "$SW\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" Debugger "`"$exe`" --monitor"

  # папки и диски открываются в Mimi Files
  $C = "$SW\Classes"
  foreach ($cls in 'Directory', 'Drive') {
    ForceSet "$C\$cls\shell" '' sz 'mimifiles'
    ForceSet "$C\$cls\shell\mimifiles" '' sz 'Открыть в Mimi Files'
    ForceSet "$C\$cls\shell\mimifiles" 'Icon' sz "$exe"
    ForceSet "$C\$cls\shell\mimifiles\command" '' sz "`"$exe`" --files `"%1`""
    # явный глагол «open» (ShellExecute из программ) тоже ведёт в Mimi Files
    ForceSet "$C\$cls\shell\open\command" '' sz "`"$exe`" --files `"%1`""
  }
  # «Этот компьютер», «Корзина», папка пользователя на рабочем столе; explorer.exe без параметров и Win+E
  $clsids = @{
    '{20D04FE0-3AEA-1069-A2D8-08002B30309D}' = "`"$exe`" --files";
    '{645FF040-5081-101B-9F08-00AA002F954E}' = "`"$exe`" --files ::{645FF040-5081-101B-9F08-00AA002F954E}";
    '{59031a47-3f72-44a7-89c5-5595fe6b30ee}' = "`"$exe`" --files `"%USERPROFILE%`"" }
  foreach ($id in $clsids.Keys) {
    ForceSet "$C\CLSID\$id\shell" '' sz 'mimifiles'
    ForceSet "$C\CLSID\$id\shell\mimifiles" '' sz 'Открыть'
    ForceSet "$C\CLSID\$id\shell\mimifiles\command" '' exp $clsids[$id]
  }
  $nw = "$C\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command"
  ForceSet $nw '' sz "`"$exe`" --files"
  ForceSet $nw 'DelegateExecute' sz ''

  # панель задач Windows: автоскрытие с первого входа (оболочка Mimi прячет её совсем)
  RegAdd "$D\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3" Settings REG_BINARY '30000000feffffff0300000003000000300000003000000000000000d002000000050000000300006000000001000000'

  # экран блокировки и входа: Astolfo с Mimi, без размытия поверх
  $csp = "$SW\Microsoft\Windows\CurrentVersion\PersonalizationCSP"
  SetStr   $csp LockScreenImagePath 'C:\Windows\Web\Screen\mimios_lock.jpg'
  SetStr   $csp LockScreenImageUrl 'C:\Windows\Web\Screen\mimios_lock.jpg'
  SetDword $csp LockScreenImageStatus 1
  SetDword "$SW\Policies\Microsoft\Windows\System" DisableAcrylicBackgroundOnLogon 1
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager" RotatingLockScreenEnabled 0
  SetDword "$D\Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager" RotatingLockScreenOverlayEnabled 0

  # свой экран «Добро пожаловать»: служба ждёт входа и показывает окно поверх надписи Windows
  $gs = 'HKLM\zSYS\ControlSet001\Services\MimiGreet'
  SetDword $gs Type 16
  SetDword $gs Start 2
  SetDword $gs ErrorControl 0
  SetExp   $gs ImagePath "`"$exeE`" --greet-service"
  SetStr   $gs ObjectName 'LocalSystem'
  SetStr   $gs DisplayName 'MimiOS: экран приветствия'

  # экран с часами показывает Mimi: собственный занавес Windows не нужен (LockApp убирается ниже)
  SetDword "$SW\Policies\Microsoft\Windows\Personalization" NoLockScreen 1

  # «Служба управления радио»: без неё не работают переключатели Wi-Fi и Bluetooth.
  # Ранняя версия 05_stage1 выключила её в образе, поэтому запуск вручную возвращаем явно
  ForceSet 'HKLM\zSYS\ControlSet001\Services\RmSvc' Start dword 3

  # Платформа уведомлений Windows: без неё NVIDIA App не работает («Платформа уведомлений недоступна»).
  # Ранняя версия 05_stage1 выключила её в образе, поэтому автозапуск возвращаем явно
  foreach ($svc in 'WpnService', 'WpnUserService') { ForceSet "HKLM\zSYS\ControlSet001\Services\$svc" Start dword 2 }

  # курсоры-лапки по умолчанию (выключаются в Mimi Settings → Оформление)
  $cur = "$D\Control Panel\Cursors"
  SetStr $cur '' 'MimiOS'
  SetStr $cur Arrow       'C:\Windows\Cursors\MimiOS\arrow.cur'
  SetStr $cur Hand        'C:\Windows\Cursors\MimiOS\link.cur'
  SetStr $cur Wait        'C:\Windows\Cursors\MimiOS\busy.ani'
  SetStr $cur AppStarting 'C:\Windows\Cursors\MimiOS\working.ani'

  # звуковая схема «MimiOS»: голос Mimi
  $ae = "$D\AppEvents\Schemes"
  SetStr $ae '' 'MimiOS'
  SetStr "$ae\Names\MimiOS" '' 'MimiOS'
  $ev = [ordered]@{
    '.Default\.Default' = 'default'; '.Default\SystemHand' = 'error'; '.Default\SystemExclamation' = 'exclamation';
    '.Default\SystemAsterisk' = 'asterisk'; '.Default\SystemQuestion' = 'question'; '.Default\DeviceConnect' = 'device_connect';
    '.Default\DeviceDisconnect' = 'device_disconnect'; '.Default\WindowsUAC' = 'uac'; '.Default\WindowsLogoff' = 'logoff';
    '.Default\LowBatteryAlarm' = 'battery_low'; 'Explorer\EmptyRecycleBin' = 'empty_bin' }
  foreach ($k in $ev.Keys) {
    $f = "%SystemRoot%\MimiOS\sounds\$($ev[$k]).wav"
    if (-not (Test-Path "$MI\sounds\$($ev[$k]).wav")) { Write-Host "  no sound $($ev[$k])"; continue }
    SetExp "$ae\Apps\$k\MimiOS" '' $f
    SetExp "$ae\Apps\$k\.Current" '' $f
  }
  # звук входа Windows молчит: Mimi здоровается сама
  SetDword "$SW\Microsoft\Windows\CurrentVersion\Authentication\LogonUI\BootAnimation" DisableStartupSound 1
}
finally {
  [gc]::Collect(); Start-Sleep 1
  foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { & reg.exe unload "HKLM\$h" | Out-Null }
}

# LockApp рисует часы поверх экрана Mimi на обычном рабочем столе. Имя «.off» понимает и Mimi Settings:
# выключение «Экраны входа и блокировки от Mimi» возвращает папку на место
Step 'lock app'
$la = "$W\SystemApps\Microsoft.LockApp_cw5n1h2txyewy"
if (Test-Path $la) { Own $la; Rename-Item $la 'Microsoft.LockApp_cw5n1h2txyewy.off' -ErrorAction Stop }

if (-not $NoCommit) {
  Step 'unmount (commit)'
  Dism /Unmount-Image "/MountDir:$M" /Commit
}
Stop-Transcript | Out-Null
Write-Host 'stage 2-5 done'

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
New-Item -ItemType Directory -Force "$MI\sounds", "$W\Web\Screen" | Out-Null
Copy-Item "$SRC\apps\mimi\target\release\Mimi.exe" "$MI\Mimi.exe" -Force
# первый вход (выбор программ и оформления из установщика) выполняет MimiSetup внутри системы
Copy-Item "$SRC\installer\target\release\MimiSetup.exe" "$W\Setup\MimiOS\MimiSetup.exe" -Force
Copy-Item "$PSScriptRoot\oem\Setup\MimiOS\steps.txt" "$W\Setup\MimiOS\steps.txt" -Force
$snd = Get-ChildItem "$SRC\apps\mimi\sounds\*.wav"
$snd | Copy-Item -Destination "$MI\sounds\" -Force
Write-Host "  sounds: $($snd.Count)"
Copy-Item "$SRC\art\out\Windows\Web\Screen\mimios_lock.jpg" "$W\Web\Screen\mimios_lock.jpg" -Force
# курсоры-лапки (art\make_cursors.py)
New-Item -ItemType Directory -Force "$W\Cursors\MimiOS" | Out-Null
Copy-Item "$SRC\art\out\Windows\Cursors\MimiOS\*" "$W\Cursors\MimiOS\" -Force

# StartMenuExperienceHost остаётся: без него explorer показывает «Критическая ошибка: меню Пуск не работает».
# Клавишу Win перехватывает Mimi, так что стандартный «Пуск» не открывается.

# ------------------------------------------------------------------ реестр
Step 'registry'
& reg.exe load HKLM\zSYS  "$W\System32\config\SYSTEM"   | Out-Null
& reg.exe load HKLM\zSOFT "$W\System32\config\SOFTWARE" | Out-Null
& reg.exe load HKLM\zDEF  "$M\Users\Default\NTUSER.DAT" | Out-Null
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

if (-not $NoCommit) {
  Step 'unmount (commit)'
  Dism /Unmount-Image "/MountDir:$M" /Commit
}
Stop-Transcript | Out-Null
Write-Host 'stage 2-5 done'

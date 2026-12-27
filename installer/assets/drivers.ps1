# Первый вход: драйверы из каталога Microsoft только для тех устройств, у которых драйвера нет.
# Центр обновления в MimiOS выключен: включается на это время и возвращается, как было.
# Выход: 0 — всё, 3010 — нужна перезагрузка, 1 — ошибка (drivers.log рядом).
$ErrorActionPreference = 'Stop'
Start-Transcript -Path "$PSScriptRoot\drivers.log" -Force | Out-Null
$wu = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate'
$names = 'DoNotConnectToWindowsUpdateInternetLocations', 'ExcludeWUDriversInQualityUpdate'
$was = @{}
foreach ($n in $names) { $was[$n] = (Get-ItemProperty $wu -Name $n -ErrorAction SilentlyContinue).$n }
$start = @{}
foreach ($s in 'wuauserv', 'DoSvc') { $start[$s] = (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$s" -ErrorAction SilentlyContinue).Start }
$code = 0
try {
  $ids = @(Get-CimInstance Win32_PnPEntity | Where-Object { $_.ConfigManagerErrorCode -in 1, 18, 28 } | ForEach-Object { $_.HardwareID; $_.CompatibleID } | Where-Object { $_ })
  "без драйвера: $($ids -join '; ')"
  if ($ids.Count) {
    foreach ($n in $names) { if ($null -ne $was[$n]) { Set-ItemProperty $wu -Name $n -Value 0 } }
    foreach ($s in 'wuauserv', 'DoSvc') { if ($null -ne $start[$s]) { & sc.exe config $s start= demand | Out-Null } }
    Start-Service wuauserv
    $session = New-Object -ComObject Microsoft.Update.Session
    $search = $session.CreateUpdateSearcher()
    $search.ServerSelection = 2
    $found = New-Object -ComObject Microsoft.Update.UpdateColl
    foreach ($u in $search.Search("IsInstalled=0 and Type='Driver' and IsHidden=0").Updates) {
      $mine = $ids -contains $u.DriverHardwareID
      "$($u.Title) [$($u.DriverHardwareID)] -> $mine"
      if ($mine) { if (-not $u.EulaAccepted) { $u.AcceptEula() }; [void]$found.Add($u) }
    }
    if ($found.Count) {
      $load = $session.CreateUpdateDownloader(); $load.Updates = $found
      "скачано: $($load.Download().ResultCode)"
      $setup = $session.CreateUpdateInstaller(); $setup.Updates = $found
      $r = $setup.Install()
      "установлено: $($r.ResultCode), перезагрузка: $($r.RebootRequired)"
      if ($r.RebootRequired) { $code = 3010 }
    }
  }
} catch { "ошибка: $_"; $code = 1 }
finally {
  foreach ($n in $names) { if ($null -ne $was[$n]) { Set-ItemProperty $wu -Name $n -Value $was[$n] } }
  foreach ($s in 'wuauserv', 'DoSvc') {
    if ($null -eq $start[$s]) { continue }
    & sc.exe config $s start= $(switch ($start[$s]) { 2 { 'auto' } 3 { 'demand' } default { 'disabled' } }) | Out-Null
    if ($start[$s] -eq 4) { & sc.exe stop $s | Out-Null }
  }
  Stop-Transcript | Out-Null
}
exit $code

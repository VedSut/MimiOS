# Обновления Windows в готовый образ (после 05_stage1/07_shell, до 06_export). Запускать от SYSTEM через планировщик.
# Берёт все .msu из папки обновлений, сверяет подпись и SHA-1 (он в имени файла из каталога Microsoft), ставит их
# и возвращает на место то, что обновление включило или принесло заново. Снимки «до» и «после» — в папке $State.
param([string]$Wim = 'D:\MimiOS-build\work\install.wim', [string]$Mount = 'D:\MimiOS-build\mount_upd',
      [string]$Updates = 'D:\MimiOS-build\downloads\updates_2026-12', [string]$State = 'D:\MimiOS-build\work\updates_state',
      [int]$Ubr = 6456)  # какой должна стать сборка 19045.x
$ErrorActionPreference = 'Continue'   # stderr утилит не исключение; DISM проверяется по коду
$M = $Mount; $W = "$M\Windows"
New-Item -ItemType Directory -Force $State | Out-Null
. "$PSScriptRoot\lib_regforce.ps1"

function Step($t) { Write-Host "$(Get-Date -Format HH:mm:ss) == $t" }
function Dism { & dism.exe /English "/LogPath:$State\dism.log" @args | Where-Object { $_ -notmatch '^\s*$|^\[.*\]\s*$' } | Write-Host; if ($LASTEXITCODE -notin 0, 3010) { throw "dism $args -> $LASTEXITCODE" } }
function Own($path) {
  $r = if (Test-Path -LiteralPath $path -PathType Container) { '/r', '/d', 'Y' } else { @() }
  & takeown.exe /f $path $r 2>&1 | Out-Null
  & icacls.exe $path /grant '*S-1-5-32-544:F' /t /c /q 2>&1 | Out-Null
}
function Remove-Junk($path) { if (Test-Path -LiteralPath $path) { Own $path; Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue; Write-Host "  - $path" } }

Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Text.RegularExpressions; using Microsoft.Win32;
public static class RegDump {
  public static int Denied;
  // значения ключей, чей путь подходит под keyRx, и любые значения, чьи данные подходят под dataRx
  public static SortedDictionary<string, string> Get(string root, string keyRx, string dataRx) {
    var r = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase);
    using (var k = Registry.LocalMachine.OpenSubKey(root)) {
      if (k == null) throw new Exception("нет ключа " + root);
      Walk(k, root, new Regex(keyRx, RegexOptions.IgnoreCase), new Regex(dataRx, RegexOptions.IgnoreCase), r);
    }
    return r;
  }
  static void Walk(RegistryKey k, string path, Regex kr, Regex dr, SortedDictionary<string, string> r) {
    bool all = kr.IsMatch(path);
    foreach (var n in k.GetValueNames()) {
      object v = k.GetValue(n, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
      string s;
      if (v is int) s = "dword:" + unchecked((uint)(int)v);
      else if (v is string) s = (k.GetValueKind(n) == RegistryValueKind.ExpandString ? "exp:" : "sz:") + ((string)v).Trim('\0');
      else if (v is byte[]) s = "bin:" + BitConverter.ToString((byte[])v);
      else if (v is string[]) s = "multi:" + string.Join("|", (string[])v);
      else s = "other:" + v;
      if (all || dr.IsMatch(s)) r[path + "|" + n] = s;
    }
    foreach (var n in k.GetSubKeyNames()) {
      try { using (var c = k.OpenSubKey(n)) if (c != null) Walk(c, path + "\\" + n, kr, dr, r); }
      catch (System.Security.SecurityException) { Denied++; }
    }
  }
}
'@

function Use-Hives([scriptblock]$do) {
  & reg.exe load HKLM\zSYS  "$W\System32\config\SYSTEM"   | Out-Null
  & reg.exe load HKLM\zSOFT "$W\System32\config\SOFTWARE" | Out-Null
  & reg.exe load HKLM\zDEF  "$M\Users\Default\NTUSER.DAT" | Out-Null
  try {
    foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { if (-not (Test-Path "Registry::HKEY_LOCAL_MACHINE\$h")) { throw "реестр образа не подключился: $h" } }
    & $do
  } finally {
    [gc]::Collect(); [gc]::WaitForPendingFinalizers(); Start-Sleep 1
    foreach ($h in 'zSYS', 'zSOFT', 'zDEF') { & reg.exe unload "HKLM\$h" | Out-Null; if ($LASTEXITCODE -ne 0) { throw "куст $h не отключился" } }
  }
}

# это Windows меняет для себя при каждом обновлении: не наши настройки
$own = '\\UEV\\Agent\|UserConsoleVersion$|\|HardReserveAdjustment$'
$tree = 'zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree'
# политики, автозапуск, тема и значки: всё, что меняли 02, 05 и 07
$softKeys = '\\Policies(\\|$)|\\CurrentVersion\\(Run|Themes|DriverSearching|ReserveManager|PersonalizationCSP)$|\\Explorer\\Shell Icons$|\\Image File Execution Options\\(winlogon|taskmgr)\.exe$|\\Explorer\\MyComputer\\NameSpace\\[^\\]+$|\\CurrentVersion\\Uninstall\\Microsoft Edge[^\\]*$'
function Get-State($name) {
  Step "snapshot: $name"
  $s = [ordered]@{}
  Use-Hives {
    $s.services = [RegDump]::Get('zSYS\ControlSet001\Services', '\\Services\\[^\\]+$', '(?!)')
    foreach ($k in @($s.services.Keys)) { if ($k -notmatch '\|(Start|DelayedAutostart)$') { [void]$s.services.Remove($k) } }
    $s.software = [RegDump]::Get('zSOFT', $softKeys, 'Mimi')
    $s.profile = [RegDump]::Get('zDEF', '.', '.')
    $s.tasks = [RegDump]::Get($tree, '.', '.')
    foreach ($p in 'software', 'profile') { foreach ($k in @($s[$p].Keys)) { if ($k -match $own) { [void]$s[$p].Remove($k) } } }
    foreach ($k in @($s.tasks.Keys)) { if ($k -notmatch '\|Id$') { [void]$s.tasks.Remove($k) } }
    $cv = Get-ItemProperty 'Registry::HKEY_LOCAL_MACHINE\zSOFT\Microsoft\Windows NT\CurrentVersion'
    $s.build = @{ build = "$($cv.CurrentBuild).$($cv.UBR)" }
  }
  $set = { param($items) $h = @{}; foreach ($i in $items) { $h["$i"] = '' }; $h }
  $globs = "$W\SystemApps\*", "$M\Program Files\*", "$M\Program Files (x86)\*", "$M\Program Files (x86)\Microsoft\*", "$M\ProgramData\Microsoft\*",
    "$M\ProgramData\Microsoft\Windows\Start Menu\Programs\*", "$M\Users\Public\Desktop\*", "$W\System32\OneDriveSetup.exe", "$W\SysWOW64\OneDriveSetup.exe",
    "$W\System32\SecurityHealth*", "$W\System32\drivers\wd"
  $s.files = & $set (Get-Item $globs -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($M.Length + 1) })
  $s.appx = & $set (Get-AppxProvisionedPackage -Path $M).PackageName
  $s.features = @{}; Get-WindowsOptionalFeature -Path $M | ForEach-Object { $s.features[$_.FeatureName] = "$($_.State)" }
  $s.capabilities = & $set (Get-WindowsCapability -Path $M | Where-Object State -eq 'Installed').Name
  $s.packages = @{}; Get-WindowsPackage -Path $M | ForEach-Object { $s.packages[$_.PackageName] = "$($_.PackageState)" }
  New-Item -ItemType Directory -Force "$State\$name" | Out-Null
  foreach ($p in $s.Keys) { $t = $s[$p]; $t.Keys | Sort-Object | ForEach-Object { "$_ = $($t[$_])" } | Set-Content -Encoding UTF8 "$State\$name\$p.txt" }
  Write-Host "  build $($s.build.build), services $($s.services.Count), tasks $($s.tasks.Count), packages $($s.packages.Count), denied keys $([RegDump]::Denied)"
  if (-not $s.services.Count -or -not $s.packages.Count -or -not $s.features.Count) { throw 'снимок пустой' }
  $s
}
function Show-Diff($a, $b, $title) {
  Step "diff: $title"
  foreach ($p in $a.Keys) {
    foreach ($k in $b[$p].Keys | Sort-Object) {
      if (-not $a[$p].ContainsKey($k)) { Write-Host "  [$p] + $k = $($b[$p][$k])" }
      elseif ($a[$p][$k] -ne $b[$p][$k]) { Write-Host "  [$p] ~ $k : $($a[$p][$k]) -> $($b[$p][$k])" }
    }
    foreach ($k in $a[$p].Keys | Sort-Object) { if (-not $b[$p].ContainsKey($k)) { Write-Host "  [$p] - $k = $($a[$p][$k])" } }
  }
}

# ------------------------------------------------------------------ пакеты
Step 'packages'
$cabs = @()
foreach ($msu in Get-ChildItem $Updates -Filter *.msu) {
  $sig = Get-AuthenticodeSignature $msu.FullName
  if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') { throw "подпись $($msu.Name): $($sig.Status)" }
  if ((Get-FileHash $msu.FullName -Algorithm SHA1).Hash -ne ($msu.BaseName -split '_')[-1]) { throw "хеш $($msu.Name) не совпал" }
  $x = "$Updates\x\$($msu.BaseName -replace '_[0-9a-f]{40}$')"
  New-Item -ItemType Directory -Force $x | Out-Null
  & expand.exe -F:* $msu.FullName $x | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "expand -> $LASTEXITCODE" }
  $cabs += Get-ChildItem $x -Filter *.cab | Where-Object Name -ne 'WSUSSCAN.cab'
}
# сначала стек обслуживания (SSU), потом сама Windows, потом .NET
$cabs = @($cabs | Sort-Object { if ($_.Name -like 'SSU-*') { 0 } elseif ($_.Name -match 'NDP') { 2 } else { 1 } })
if (-not $cabs) { throw "в $Updates нет обновлений" }
$cabs | ForEach-Object { Write-Host "  $($_.Name)" }

# ------------------------------------------------------------------ установка
if ((Test-Path $M) -and (Get-ChildItem $M -Force | Select-Object -First 1)) { throw "$M не пуста" }
New-Item -ItemType Directory -Force $M | Out-Null
Step 'mount'
Dism /Mount-Image "/ImageFile:$Wim" /Index:1 "/MountDir:$M"
$ok = $false
try {
  $before = Get-State before
  foreach ($c in $cabs) { Step "add $($c.Name)"; Dism "/Image:$M" /Add-Package "/PackagePath:$($c.FullName)" }
  Step 'component cleanup'
  try { Dism "/Image:$M" /Cleanup-Image /StartComponentCleanup /ResetBase }
  catch {
    # отложенные операции (0x800f0806) остались в образе от 02_install: старые версии уберёт сама Windows после установки
    try { Dism "/Image:$M" /Cleanup-Image /StartComponentCleanup } catch { Write-Host '  cleanup skipped (pending operations)' }
  }
  $after = Get-State after
  Show-Diff $before $after 'what the updates changed'

  # ---------------------------------------------------------------- вернуть облегчение
  Step 'restore'
  # то, что удаляют 02_install и 05_stage1; остальное новое только показано в разнице выше
  $gone = 'SystemApps\\(Microsoft\.MicrosoftEdgeDevToolsClient|Microsoft\.Windows\.(PeopleExperienceHost|SecHealthUI|CallingShellApp|SecureAssessmentBrowser|Search|Cortana)|Microsoft\.XboxGameCallableUI|ParentalControls|microsoft\.windows\.narratorquickstart|Microsoft\.BioEnrollment)_|\\Microsoft\\(Edge|EdgeUpdate|EdgeCore|EdgeWebView|Temp)$|Microsoft Edge\.lnk$|OneDriveSetup\.exe$|Windows Defender|SecurityHealth|drivers\\wd$'
  # задачи из списка 02_install
  $off = '\\(Application Experience|Customer Experience Improvement Program|Autochk\\Proxy|Feedback|Windows Error Reporting|UpdateOrchestrator|WindowsUpdate|WaaSMedic|Windows Defender|CloudExperienceHost|Maps|XblGameSave|InstallService|Flighting|PI|Microsoft-Windows-DiskDiagnosticDataCollector|MicrosoftEdgeUpdate[^\\]*)(\\|\|)'
  foreach ($f in $after.files.Keys) { if (-not $before.files.ContainsKey($f) -and $f -match $gone) { Remove-Junk "$M\$f" } }
  # LockApp отключён именем .off (07_shell): обновлённые файлы переносятся туда же
  $la = "$W\SystemApps\Microsoft.LockApp_cw5n1h2txyewy"
  if ((Test-Path "$la.off") -and (Test-Path $la)) {
    & robocopy.exe $la "$la.off" /E /COPYALL /B /R:0 /W:0 /NFL /NDL /NJH /NJS | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "robocopy LockApp -> $LASTEXITCODE" }
    Remove-Junk $la
  }
  foreach ($p in $after.appx.Keys) { if (-not $before.appx.ContainsKey($p)) { Remove-AppxProvisionedPackage -Path $M -PackageName $p | Out-Null; Write-Host "  - appx $p" } }
  Use-Hives {
    foreach ($part in 'services', 'software', 'profile') {
      foreach ($k in $before[$part].Keys) {
        if ($after[$part].ContainsKey($k) -and $after[$part][$k] -eq $before[$part][$k]) { continue }
        # службу убрала сама Microsoft (так ушла SgrmBroker): пустой ключ вместо неё не создаём
        if ($part -eq 'services' -and -not $after.services.ContainsKey(($k -replace '\|.*', '|Start'))) { continue }
        $i = $k.LastIndexOf('|'); $kind, $val = $before[$part][$k] -split ':', 2
        if ($kind -in 'dword', 'sz', 'exp') { ForceSet "HKLM\$($k.Substring(0, $i))" $k.Substring($i + 1) $kind $val; Write-Host "  = $k" }
        else { Write-Host "  НЕ ВОЗВРАЩЕНО ($kind): $k" }
      }
    }
    # Id кончается нулём, поэтому через реестр PowerShell, а не reg.exe
    foreach ($k in $after.tasks.Keys) {
      if ($before.tasks.ContainsKey($k) -or $k -notmatch $off) { continue }
      $path = $k.Substring($tree.Length + 1) -replace '\|Id$'
      $id = ($after.tasks[$k] -split ':', 2)[1]
      foreach ($d in 'Tasks', 'Plain', 'Logon', 'Boot', 'Maintenance') {
        Remove-Item -LiteralPath "Registry::HKEY_LOCAL_MACHINE\$($tree -replace 'Tree$')$d\$id" -Recurse -Force -ErrorAction SilentlyContinue
      }
      Remove-Item -LiteralPath "Registry::HKEY_LOCAL_MACHINE\$tree\$path" -Recurse -Force -ErrorAction SilentlyContinue
      Remove-Junk "$W\System32\Tasks\$path"
      Write-Host "  - task $path"
    }
  }

  # ---------------------------------------------------------------- проверка
  $final = Get-State final
  Show-Diff $before $final 'final against before'
  $bad = @()
  if ($final.build.build -ne "19045.$Ubr") { $bad += "сборка $($final.build.build)" }
  foreach ($part in 'services', 'software', 'profile') {
    foreach ($k in $before[$part].Keys) {
      if ($final[$part][$k] -eq $before[$part][$k]) { continue }
      if ($part -eq 'services' -and -not $final.services.ContainsKey(($k -replace '\|.*', '|Start'))) { continue }
      $bad += $k
    }
  }
  foreach ($f in $final.files.Keys) { if (-not $before.files.ContainsKey($f) -and $f -match $gone) { $bad += $f } }
  foreach ($k in $final.tasks.Keys) { if (-not $before.tasks.ContainsKey($k) -and $k -match $off) { $bad += $k } }
  foreach ($f in 'StartMenuExperienceHost.exe', 'StartUI.dll', 'AppxManifest.xml', 'resources.pri') {
    if (-not (Test-Path "$W\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\$f")) { $bad += "StartMenuExperienceHost\$f" }
  }
  if ($bad) { throw "после обновления не так: $($bad -join '; ')" }
  Write-Host "  pending.xml: $(Test-Path "$W\WinSxS\pending.xml")"
  $ok = $true
}
finally {
  Step "unmount, commit=$ok"
  if ($ok) { Dism /Unmount-Image "/MountDir:$M" /Commit } else { Dism /Unmount-Image "/MountDir:$M" /Discard }
}

# экспорт выбрасывает из .wim старые файлы, на которые образ больше не ссылается
Step 'export'
$new = "$Wim.new"
Remove-Item $new -Force -ErrorAction SilentlyContinue
Dism /Export-Image "/SourceImageFile:$Wim" /SourceIndex:1 "/DestinationImageFile:$new" /Compress:max
Move-Item $new $Wim -Force -ErrorAction Stop
Step "done, wim $((Get-Item $Wim).Length)"

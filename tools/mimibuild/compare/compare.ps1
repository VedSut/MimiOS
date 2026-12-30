# Сверка mimibuild с прежними скриптами build\*.ps1. Каждый шаг выполняется трижды в одинаковой песочнице: прежний скрипт,
# mimibuild по-настоящему и mimibuild --plan. Утилиты Windows заменены заглушкой (stub.rs), реестр — свои файлы кустов.
# Настоящие образы, диски и реестр не задеваются. Запуск: compare.ps1 -SB пустая_папка -Snap папка_снимков_05b [-Only шаг]
param([Parameter(Mandatory)][string]$SB, [string]$Snap = 'D:\MimiOS-build\work\upd201_state', [string]$Msu = '', [string[]]$Only = @())
$ErrorActionPreference = 'Stop'
$SRC = (Resolve-Path "$PSScriptRoot\..\..\..").Path; $BASE = "$SB\base"; $bin = "$SB\bin"
$env:SB = $SB; $env:MIMIBUILD_BASE = $BASE; $env:RUST_TEST_THREADS = 1
$sysPath = $env:Path; Add-Type -AssemblyName System.IO.Compression.FileSystem
$u8 = New-Object Text.UTF8Encoding $false
New-Item -ItemType Directory -Force $bin, "$SB\ps", "$SB\key\MimiOS-build" | Out-Null

# --- программы песочницы
& rustc -O --edition 2021 -o "$bin\stub.exe" "$PSScriptRoot\stub.rs"; if ($LASTEXITCODE) { throw 'stub' }
foreach ($n in 'dism', 'reg', 'takeown', 'icacls', 'attrib', 'robocopy', 'bcdedit', 'oscdimg', 'diskpart', 'expand', 'cargo', 'git', 'curl') { Copy-Item "$bin\stub.exe" "$bin\$n.exe" -Force }
Push-Location "$PSScriptRoot\.."; $ErrorActionPreference = 'Continue'
$t = (& cargo test --no-run --message-format=json 2>$null | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.executable -and $_.profile.test } | Select-Object -Last 1).executable
$ErrorActionPreference = 'Stop'; Pop-Location
Copy-Item $t "$bin\mimitest.exe" -Force
foreach ($p in "$SRC\apps\mimi\target\release\Mimi.exe", "$SRC\installer\target\release\MimiSetup.exe") { if (-not (Test-Path $p)) { New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null; [IO.File]::WriteAllText($p, "заглушка $p") } }
Copy-Item "$PSScriptRoot\..\target\sign\release\examples\sign.exe" "$SB\sign.exe" -Force   # cargo build --release --example sign в apps\mimi, CARGO_TARGET_DIR=target\sign
[IO.File]::WriteAllBytes("$SB\key\MimiOS-build\update.key", [byte[]](1..32))

# --- прежние скрипты с путями песочницы
foreach ($f in Get-ChildItem "$SRC\build\*.ps1") {
  $x = [IO.File]::ReadAllText($f.FullName).Replace('D:\MimiOS-build', $BASE).Replace('. "$PSScriptRoot\lib_regforce.ps1"', '').Replace('Split-Path $PSScriptRoot -Parent', "'$SRC'").Replace('$PSScriptRoot\oem', "$SRC\build\oem").Replace('$PSScriptRoot\pe_audio.reg', "$SRC\build\pe_audio.reg")
  $x = $x.Replace('D:\MimiOS-key', "$SB\nokey").Replace('C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg', $bin)
  $x = $x.Replace("Add-Type -TypeDefinition @'`r`nusing System; using System.Collections.Generic; using System.Text", "Add-Type -ReferencedAssemblies `$AppDll, System -TypeDefinition @'`r`nusing System; using System.Collections.Generic; using System.Text").Replace('Registry.LocalMachine.OpenSubKey(root)', 'App.Open(root)')
  [IO.File]::WriteAllText("$SB\ps\$($f.Name)", $x, (New-Object Text.UTF8Encoding $true))
}

# --- мир: образ, кусты, папка сборки
function Put($p, $t = '') { $d = Split-Path $p; if (-not (Test-Path $d)) { New-Item -ItemType Directory -Force $d | Out-Null }; [IO.File]::WriteAllText($p, "$t", $u8) }
function Hx($s) { ([BitConverter]::ToString([Text.Encoding]::Unicode.GetBytes("$s`0")) -replace '-') }
function Dw($n) { ([BitConverter]::ToString([BitConverter]::GetBytes([uint32]$n)) -replace '-') }
function FromSnap($file) { # строки снимка 05b -> факты «путь|имя|вид|hex»
  $h = [ordered]@{}
  foreach ($l in [IO.File]::ReadAllLines($file)) {
    if ($l -notmatch '^(z(?:SYS|SOFT|DEF)\\?[^|]*)\|(.*?) = (dword|sz|exp|bin|multi):(.*)$') { continue }
    $k, $n, $t, $v = $matches[1..4]
    if ($n -match '\|') { continue }
    $h["$k|$n"] = switch ($t) { dword { "4|$(Dw $v)" } sz { "1|$(Hx $v)" } exp { "2|$(Hx $v)" } bin { "3|$($v -replace '-')" } multi { "7|$(Hx ($v.Replace('|', "`0") + "`0"))" } }
  }
  $h
}
$s02 = [IO.File]::ReadAllText("$SRC\build\02_install.ps1"); $s05 = [IO.File]::ReadAllText("$SRC\build\05_stage1.ps1"); $s07 = [IO.File]::ReadAllText("$SRC\build\07_shell.ps1")
function Quoted($text, $from, $to) { $i = $text.IndexOf($from); [regex]::Matches(($text.Substring($i, $text.IndexOf($to, $i) - $i) -replace '(?m)#.*$'), "'([^']+)'") | ForEach-Object { $_.Groups[1].Value } }
$TC = 'zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache'
$CFG = 'Windows\System32\config'

function New-World($kind) {
  foreach ($d in 'base', 'img', 'result') { if (Test-Path "$SB\$d") { Remove-Item "$SB\$d" -Recurse -Force } }
  Remove-Item "$SB\hives.map", "$SB\log.txt" -Force -ErrorAction SilentlyContinue
  $full = $kind -eq 'full'; $m = "$SB\img\main"
  foreach ($d in 'mount', 'bmount', 'srcmount', 'work') { New-Item -ItemType Directory -Force "$BASE\$d" | Out-Null }
  foreach ($f in 'work\pro_src.wim', 'work\boot_src.wim', 'downloads\win10_ru_x64.esd', 'downloads\tools\sut_x\System64\SecureUxTheme4.dll', 'downloads\tools\sut_x\System64\ThemeUiProxy.dll', 'downloads\tools\sut_x\System\SecureUxTheme4.dll',
    'downloads\tools\sut_x\System\ThemeUiProxy.dll', 'downloads\tools\hb\HackBGRT-2.6.0\efi-signed\bootx64.efi', 'payload\7zip.exe', 'payload\firefox.exe', 'payload\startmenu\x.txt', 'work\pe_audio\msacm32.drv', 'work\pe_audio\ru-RU\a.mui',
    'iso\bootmgr', 'iso\bootmgr.efi', 'iso\boot\bcd', 'iso\boot\etfsboot.com', 'iso\efi\microsoft\boot\bcd', 'iso\efi\microsoft\boot\efisys.bin', 'iso\sources\sxs\n.cab', 'iso\sources\install.esd', 'iso\sources\install.swm', 'iso\sources\install2.swm', 'iso\sources\installer.txt') { Put "$BASE\$f" $f }
  & attrib.exe +r +h +s "$BASE\iso\boot\bcd"
  Copy-Item "$bin\stub.exe" "$BASE\iso\boot\bootsect.exe"
  if ($kind -eq "bare") { foreach ($f in "boot_src.wim", "pro_src.wim") { Microsoft.PowerShell.Management\Remove-Item "$BASE\work\$f" } }
  if ($kind -notin "raw", "bare") { Put "$BASE\work\install.wim" main; Put "$BASE\work\boot_final.wim" old; Put "$BASE\iso\setup.exe" x }
  if ($kind -in 'full', 'sparse') { New-Item -ItemType Directory -Force "$SB\img\main\Windows\Setup\MimiOS\post", "$SB\img\main\Windows\Setup\Scripts" | Out-Null }
  if ($full) { Put "$BASE\drivers\net\a.inf" i; Put "$BASE\work\install_split.wim" old }
  else { Put "$BASE\bmount\left\over.txt" x }

  # дерево образа
  $r = New-Object Collections.Generic.List[string]
  Put "$m\Windows\explorer.exe"; Put "$m\Windows\notepad.exe" keep
  foreach ($d in 'Resources\Themes', 'System32', 'SysWOW64', 'Setup', 'Web\Screen', 'SystemApps\Microsoft.Windows.ShellExperienceHost_x') { New-Item -ItemType Directory -Force "$m\Windows\$d" | Out-Null }
  $start = 'Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy'
  foreach ($f in 'StartMenuExperienceHost.exe', 'StartUI.dll', 'AppxManifest.xml', 'resources.pri', 'sub\a.txt') { Put "$SB\img\src\$start\$f" $f; if ($kind -ne 'sparse') { Put "$m\$start\$f" $f } }
  $junk = @(Quoted $s02 '$sys = ' 'foreach ($s in $sys)' | ForEach-Object { "Windows\SystemApps\$_\a\b.dll" }) + ('Edge', 'EdgeUpdate', 'EdgeCore', 'EdgeWebView', 'Temp' | ForEach-Object { "Program Files (x86)\Microsoft\$_\1\x.exe" }) + 'ProgramData\Microsoft\Windows\Start Menu\Programs\Microsoft Edge.lnk',
    'Users\Public\Desktop\Microsoft Edge.lnk', 'Windows\System32\OneDriveSetup.exe', 'Windows\SysWOW64\OneDriveSetup.exe', 'Program Files\Windows Defender\d.dll', 'Program Files (x86)\Windows Defender\d.dll', 'Program Files\Windows Defender Advanced Threat Protection\d.dll',
    'ProgramData\Microsoft\Windows Defender\d', 'Windows\System32\SecurityHealthService.exe', 'Windows\System32\SecurityHealthSystray.exe', 'Windows\System32\SecurityHealthHost.exe', 'Windows\System32\drivers\wd\w.sys', 'Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\s.exe',
    'Windows\SystemApps\Microsoft.Windows.Cortana_cw5n1h2txyewy\c.exe', 'Windows\System32\SecureUxTheme4.dll', 'Windows\SysWOW64\SecureUxTheme4.dll', 'Users\Default\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\OneDrive.lnk', 'Windows\Resources\Themes\aero\ru-RU\aero.msstyles.mui', 'Windows\Resources\Themes\aero\en-US\aero.msstyles.mui'
  $n = 0
  foreach ($j in $junk) { $n++; if ($full -or ($kind -ne 'updated' -and $n % 3 -eq 0)) { Put "$m\$j" $j } }
  foreach ($f in Get-ChildItem "$SRC\art\out" -Recurse -File) { $n++; if ($full -or $n % 4 -eq 0) { $p = "$m$($f.FullName.Substring("$SRC\art\out".Length))"; Put $p old; if ($n % 8 -eq 0) { (Microsoft.PowerShell.Management\Get-Item $p).IsReadOnly = $true } } }
  if ($kind -eq 'updated') { Put "$m\Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy.off\LockApp.exe" old } else { Put "$m\Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy\LockApp.exe" old }
  foreach ($f in 'Documents', 'Downloads', 'Music', 'Pictures', 'Videos', 'Desktop', 'Favorites') {
    $n++; if (-not $full -and $n % 2) { continue }
    New-Item -ItemType Directory -Force "$m\Users\Default\$f" | Out-Null
    $t = "`r`n[.ShellClassInfo]`r`nLocalizedResourceName=@%SystemRoot%\system32\shell32.dll,-1`r`nIconResource=%SystemRoot%\system32\imageres.dll,-112`r`nIconFile=ю`r`n"
    if (-not $full -and $f -eq 'Music') { $t = "[Other]`r`nIconResource=x`r`n" }
    [IO.File]::WriteAllText("$m\Users\Default\$f\desktop.ini", $t, [Text.Encoding]::Unicode); & attrib.exe +s +h "$m\Users\Default\$f\desktop.ini"
  }

  # реестр
  if ($kind -eq 'updated') {
    $was = [ordered]@{}; $now = [ordered]@{}
    foreach ($p in 'services', 'software', 'profile', 'tasks') { $a = FromSnap "$Snap\before\$p.txt"; $b = FromSnap "$Snap\after\$p.txt"; foreach ($k in $a.Keys) { $was[$k] = $a[$k] }; foreach ($k in $b.Keys) { $now[$k] = $b[$k] } }
    foreach ($k in $was.Keys) { $r.Add("$k|$($was[$k])") }
    $x = New-Object Collections.Generic.List[string]
    foreach ($k in $was.Keys) { if (-not $now.Contains($k)) { $x.Add("-$($k.Split('|')[0])") } }
    foreach ($k in $now.Keys) { if ($was[$k] -ne $now[$k]) { $x.Add("$k|$($now[$k])"); if ($k -match '\|Id$') { $id = [Text.Encoding]::Unicode.GetString([byte[]]($now[$k].Split('|')[1] -split '(..)' | Where-Object { $_ } | ForEach-Object { [Convert]::ToByte($_, 16) })).Trim([char]0); $x.Add("$TC\Tasks\$id|Path|1|$(Hx a)") } } }
    # сверх настоящей разницы: сменившаяся политика, пропавшее значение, другой регистр букв
    $r.Add("zSOFT\Policies\Mimi|Text|1|$(Hx 'Как было')"); $x.Add("zSOFT\Policies\Mimi|Text|1|$(Hx 'как БЫЛО')")
    $r.Add("zSOFT\Policies\Mimi|Path|2|$(Hx '%A%\b')"); $x.Add("zSOFT\Policies\Mimi|Path|2|$(Hx 'c:\b')")
    $r.Add("zDEF\Control Panel\MimiTest|N|4|$(Dw 7)"); $x.Add('-zDEF\Control Panel\MimiTest')
    $r.Add("zDEF\Software\Q|big|11|0100000000000000")
    if ($env:SB_BIN) { $r.Add("zDEF\Software\Q|raw|3|0102"); $x.Add("zDEF\Software\Q|raw|3|0103") }
    foreach ($q in $r, $x) { $ubr = if ($q -eq $r) { 3803 } else { 6456 }; $q.Add("zSOFT\Microsoft\Windows NT\CurrentVersion|UBR|4|$(Dw $ubr)"); $q.Add("zSOFT\Microsoft\Windows NT\CurrentVersion|CurrentBuild|1|$(Hx 19045)") }
    [IO.File]::WriteAllLines("$SB\mutate.txt", $x, $u8)
    foreach ($f in 'Windows\SystemApps\Microsoft.Windows.SecHealthUI_cw5n1h2txyewy\x.dll', 'Program Files (x86)\Microsoft\Edge\msedge.exe', 'Windows\System32\OneDriveSetup.exe', 'Windows\System32\SecurityHealthNew.exe', 'Program Files\NewThing\a.exe', 'Windows\SystemApps\Microsoft.LockApp_cw5n1h2txyewy\LockApp.exe',
      'Windows\System32\Tasks\Microsoft\Windows\UpdateOrchestrator\Schedule Scan', 'Windows\System32\Tasks\Microsoft\Windows\Clip\ClipESU') { Put "$SB\img\mutate\$f" new }
    if ($Msu) { New-Item -ItemType Directory -Force "$BASE\downloads\updates_2026-12" | Out-Null; Copy-Item $Msu "$BASE\downloads\updates_2026-12\" }
  } else {
    $names = @(Quoted $s02 '$off = ' 'foreach ($svc in $off)') + @(Quoted $s05 '$off = @(' '$log = New-Object') + 'WpnService', 'WpnUserService', 'RmSvc', 'Dhcp' | Sort-Object -Unique
    $i = 0
    foreach ($s in $names) { $i++; if ($full -or $i % 3) { $r.Add("zSYS\ControlSet001\Services\$s|Start|4|$(Dw (2 + $i % 3))") } elseif ($i % 2) { $r.Add("zSYS\ControlSet001\Services\$s") } }
    $i = 0
    foreach ($t in Quoted $s02 '$tasks = ' '$treeRoot') {
      $i++; $leaf = Split-Path $t -Leaf; if (-not $full -and $i % 4 -eq 0) { continue }
      $r.Add("$TC\Tree\$t|Id|1|$(Hx "<Id $leaf>")")
      foreach ($k in 'Tasks', 'Plain', 'Logon', 'Boot', 'Maintenance') { if ($full -or $k -in 'Tasks', 'Plain') { $r.Add("$TC\$k\<Id $leaf>|x|4|$(Dw 1)") } }
      if (-not $full) { $r.Add("$TC\Tree\$t\Child|Id|1|$(Hx "{child$i}`0")"); $r.Add("$TC\Tasks\{child$i}\deep|x|4|$(Dw 1)"); $r.Add("$TC\Tree\$t\Empty|Id|1|$(Hx '')"); $r.Add("$TC\Tree\$t\NoId") }
      if ($full -or $i % 2) { Put "$m\Windows\System32\Tasks\$t\one" x }
    }
    $r.Add("$TC\Tasks\{keep}|x|4|$(Dw 1)"); $r.Add("$TC\Tree\Microsoft\Windows\Keep|Id|1|$(Hx '{keep}')")
    foreach ($g in [regex]::Matches($s05.Substring($s05.IndexOf('$kfd = @{'), 1400), "'(\{[0-9A-Fa-f-]{36}\})'") | ForEach-Object { $_.Groups[1].Value }) { $i++; if ($full -or $i % 2) { $r.Add("zSOFT\Microsoft\Windows\CurrentVersion\Explorer\FolderDescriptions\$g|Name|1|$(Hx n)") } }
    foreach ($e in Quoted $s05 "'file_text'    =" '$n = 0' | Where-Object { $_ -notlike 'file_*' }) { $i++; if ($full) { $r.Add("zSOFT\Classes\.$e||1|$(Hx "<тип .$e>")") } elseif ($i % 3 -eq 0) { $r.Add("zSOFT\Classes\.$e||1|$(Hx "${e}file")") } elseif ($i % 3 -eq 1) { $r.Add("zSOFT\Classes\.$e|PerceivedType|1|$(Hx text)") } }
    foreach ($k in [regex]::Matches($s02, 'Reg delete "\$W\\([^"]+)" /f') | ForEach-Object { $_.Groups[1].Value }) { foreach ($u in 'Microsoft Edge', 'Microsoft Edge Update', 'Microsoft EdgeWebView') { $r.Add("zSOFT\$($k.Replace('$u', $u))|a|1|$(Hx a)") } }
    foreach ($k in "zSOFT\Microsoft\Windows\CurrentVersion\Run|SecurityHealth|1|$(Hx a)", "zSOFT\Microsoft\Windows\CurrentVersion\Run|Other|1|$(Hx a)", "zDEF\Software\Microsoft\Windows\CurrentVersion\Run|OneDriveSetup|1|$(Hx a)", "zDEF\Control Panel\Desktop|Wallpaper|1|$(Hx old)") { $r.Add($k) }
  }
  $f = "$SB\facts.txt"; [IO.File]::WriteAllLines($f, $r, $u8)
  New-Item -ItemType Directory -Force "$m\$CFG", "$m\Users\Default", "$SB\img\boot\$CFG" | Out-Null
  Put "$SB\img\boot\Windows\System32\winpeshl.exe"
  foreach ($h in @("$m\$CFG\SYSTEM", 'zSYS'), @("$m\$CFG\SOFTWARE", 'zSOFT'), @("$m\Users\Default\NTUSER.DAT", 'zDEF'), @("$SB\img\boot\$CFG\SOFTWARE", 'none')) { & "$bin\stub.exe" mkhive $h[0] $f $h[1]; if ($LASTEXITCODE) { throw 'mkhive' } }

  $nl = "`r`n"; $top = "Deployment Image Servicing and Management tool${nl}Version: 10.0.19041.3636$nl$nl"
  $appx = $top + (('Microsoft.WindowsCalculator', 'Microsoft.BingWeather', 'microsoft.desktopappinstaller', 'Microsoft.XboxApp', 'Microsoft.VCLibs.140.00' | ForEach-Object { "DisplayName : $_${nl}Version : 1$nl" + "Architecture : neutral${nl}ResourceId : ~${nl}PackageName : ${_}_1_neutral_~_8wek${nl}Regions : $nl" }) -join $nl)
  Put "$SB\Get-ProvisionedAppxPackages.txt" $appx
  Put "$SB\appx_after.txt" ($appx + "${nl}DisplayName : New.App${nl}PackageName : New.App_9$nl")
  Put "$SB\Get-Capabilities.txt" ($top + -join (('App.StepsRecorder~~~~0.0.1.0', 'Installed'), ('Language.OCR~~~ru-RU~0.0.1.0', 'Not Present'), ('Language.Speech~~~ru-RU~0.0.1.0', 'Installed'), ('Media.WindowsMediaPlayer~~~~0.0.12.0', 'Installed') | ForEach-Object { "Capability Identity : $($_[0])${nl}State : $($_[1])$nl$nl" }))
  Put "$SB\Get-Features.txt" "Feature Name : NetFx3${nl}State : Enabled$nl${nl}Feature Name : TFTP${nl}State : Disabled$nl"
  Put "$SB\Get-Packages.txt" "Package Identity : P1~31bf~amd64~~10.0${nl}State : Installed${nl}Release Type : Language Pack${nl}Install Time : 04.12.2023 1:00$nl"
  Put "$SB\Get-MountedWimInfo.txt" $(if ($full) { "Mounted images:$nl${nl}Mount Dir : $BASE\bmount${nl}Image File : x" } else { 'No mounted images found.' })
}

function Sha($p) { (Get-FileHash -LiteralPath $p).Hash }
function Shoot { # что получилось: журнал утилит, файлы, реестр
  $o = @{ log = @(if (Test-Path "$SB\log.txt") { [IO.File]::ReadAllLines("$SB\log.txt") }); files = @(); reg = @() }
  foreach ($root in 'base', 'result') {
    if (-not (Test-Path "$SB\$root")) { continue }
    foreach ($i in Microsoft.PowerShell.Management\Get-ChildItem "$SB\$root" -Recurse -Force) {
      $p = $i.FullName.Substring($SB.Length + 1)
      if ($p -match '\.(log|status|LOG1|LOG2|blf|regtrans-ms)$|mimitest') { continue }
      $p = $p -replace '_stale_\d{8}_\d{6}', '_stale_#'
      if ($i.Name -in 'SYSTEM', 'SOFTWARE', 'NTUSER.DAT' -and $i -is [IO.FileInfo]) { $o.reg += & "$bin\stub.exe" dump $i.FullName $p; continue }
      if ($p -match 'updates_state\\.+\.txt$') { $o.files += [IO.File]::ReadAllLines($i.FullName) | ForEach-Object { "${p}: $_" }; continue }
      $o.files += if ($i.PSIsContainer) { "$p\" } elseif ($i.Name -eq 'MimiOS-update.zip') { $z = [IO.Compression.ZipFile]::OpenRead($i.FullName); foreach ($e in $z.Entries) { $q = $e.Open(); "${p}: $($e.FullName) $((Get-FileHash -InputStream $q).Hash)"; $q.Close() }; $z.Dispose() } elseif ($i.Name -eq 'MimiOS-update.sig') { "$p $($i.Length)" } else { "$p $(Sha $i.FullName) $($i.Attributes -band 7)" }
    }
  }
  $o
}
function Run-Ps($script, $a) {
  $env:Path = "$bin;$env:SystemRoot\System32;$env:SystemRoot"; $env:LOCALAPPDATA = "$SB\key"
  $cmd = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; . '$PSScriptRoot\prelude.ps1'; try { & '$SB\ps\$script' $a } catch { 'ОШИБКА ' + `$_.Exception.Message; exit 1 }"
  $ErrorActionPreference = 'Continue'
  $out = & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -EncodedCommand ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($cmd))) 2>&1 | ForEach-Object { "$_" }
  $env:Path = $sysPath
  $out
}
function Run-Rs($a) {
  $env:Path = "$bin;$env:SystemRoot\System32;$env:SystemRoot"; $env:LOCALAPPDATA = "$SB\key"; $env:MIMIBUILD_RUN = $a
  $ErrorActionPreference = 'Continue'; [Console]::OutputEncoding = [Text.Encoding]::UTF8
  $out = & "$bin\mimitest.exe" --ignored --exact --nocapture tests::sandbox 2>&1 | ForEach-Object { "$_" }
  $env:Path = $sysPath
  $out
}
[IO.File]::WriteAllText("$SB\report.txt", "")
[IO.File]::WriteAllText("$SB\report.txt", "")
function Say($t) { $t = $t.Replace($SB, "SB").Replace($SRC, "SRC"); [IO.File]::AppendAllText("$SB\report.txt", "$t`n", $u8) }
$bad = 0
function Same($what, $a, $b) {
  $d = @(Compare-Object @($a) @($b) -CaseSensitive | ForEach-Object { "$($_.SideIndicator.Replace('<=', 'было ').Replace('=>', 'стало')) $($_.InputObject)" })
  if ($d) { $script:bad += $d.Count; Say "    РАСХОЖДЕНИЯ, $what`: $($d.Count)"; $d | ForEach-Object { Say "      $_" } } else { Say "    $what`: одинаково ($(@($a).Count))" }
}
# принятая разница ключей у отдельного файла: takeown /d Y без /r — ошибка синтаксиса, icacls /t и /c файлу не нужны
function Norm($l) { $l | ForEach-Object { $_ -replace '^(exec   takeown\.exe (?!.* /r ).*) /d Y$', '$1' -replace '^(exec   icacls\.exe "?.+\.(?:dll|exe|lnk|jpg|png|bmp|cur|ani|sys|Lnk)"? /grant \*S-1-5-32-544:F)( /t)?( /c)? /q$', '$1 /q' } }
# порядок действий, без созданных папок: их проверяет сравнение файлов
function Acts($log) { $log | ForEach-Object { ($_ -replace "^test tests::sandbox \.\.\. ").Trim() } | Where-Object { $_ -match '^(exec|copy|write|delete|rename|set|delkey|delval|load|unload)  *\S' } | ForEach-Object { $_ -replace '   \((строка|сейчас).*$' -replace '_stale_\d{8}_\d{6}', '_stale_#' -replace '^exec   cargo.exe ', 'exec   cargo ' } | ForEach-Object { if ($_ -match '^(set .* = bin:)([0-9A-Fa-f-]+)$') { $matches[1] + $matches[2].Replace('-', '').ToLower() } else { $_ } } }

$all = @(
  @('extract', '01_extract.ps1', '', 'extract', 'bare'),
  @('install', '02_install.ps1', '', 'install', 'full'),
  @('install-sparse', '02_install.ps1', '', 'install', 'raw'),
  @('install-skip', '02_install.ps1', '-SkipCleanup -SkipExport', 'install|--skip-cleanup|--skip-export', 'sparse'),
  @('stage1', '05_stage1.ps1', '', 'stage1', 'full'),
  @('stage1-sparse', '05_stage1.ps1', '-NoCommit', 'stage1|--no-commit', 'sparse'),
  @('rebuild-split', '11_rebuild_iso.ps1', '-Split -Suffix _t', 'rebuild|--split|--suffix|_t', 'full'),
  @('rebuild-sparse', '11_rebuild_iso.ps1', '', 'rebuild', 'sparse'),
  @('rebuild-isoonly', '11_rebuild_iso.ps1', '-IsoOnly', 'rebuild|--iso-only', 'sparse'),
  @('iso-stub', '04_iso.ps1', '-Stub', 'iso|--stub', 'sparse'),
  @('iso-wim', '04_iso.ps1', '-Wim', 'iso|--wim', 'sparse'),
  @('updates', '05b_updates.ps1', '', 'updates', 'updated'),
  @('updates-bad', '05b_updates.ps1', '', 'updates', 'updated'),
  @('update', '13_update.ps1', "-Reboot -Script '$SRC\build\update\1.4.2.cmd'", "update|--reboot|--script|$SRC\build\update\1.4.2.cmd", 'sparse'),
  @('update-plain', '13_update.ps1', '', 'update', 'sparse'),
  @('release', '10_release.ps1', "-NotesFile '$SB\notes.md' -Files '$SB\a.apk'", "release|--notes-file|$SB\notes.md|--files|$SB\a.apk", 'sparse'))
[IO.File]::WriteAllText("$SB\notes.md", "Строка «1»`r`n- `"два`" \три`r`n", $u8); [IO.File]::WriteAllText("$SB\a.apk", 'apk')
[IO.File]::WriteAllText("$SB\apk.json", "{`"name`":`"a.apk`",`"state`":`"uploaded`",`"size`":3,`"digest`":`"sha256:$((Sha "$SB\a.apk").ToLower())`"}")

foreach ($t in $all) {
  $id, $script, $pa, $ra, $kind = $t
  if ($Only -and $id -notin $Only) { continue }
  Say "== $id ($kind)"
  $env:SB_FAIL = if ($id -in 'install-sparse', 'updates') { '1' }; $env:SB_BIN = if ($id -eq 'updates-bad') { '1' }
  New-World $kind; $o1 = Run-Ps $script $pa; $r1 = Shoot; [IO.File]::WriteAllLines("$SB\$id.ps.txt", @($o1) + '--- журнал' + $r1.log)
  New-World $kind; $o2 = Run-Rs $ra; $r2 = Shoot; [IO.File]::WriteAllLines("$SB\$id.rs.txt", @($o2) + '--- журнал' + $r2.log)
  if ($kind -eq 'full' -or $id -in 'extract', 'iso-stub', 'iso-wim', 'rebuild-isoonly', 'update', 'update-plain') {
    New-World $kind; $before = Shoot; $o3 = Run-Rs "$ra|--plan"; $r3 = Shoot; [IO.File]::WriteAllLines("$SB\$id.plan.txt", @($o3))
    Same 'план ничего не меняет' (@($before.files) + $before.reg + $before.log) (@($r3.files) + $r3.reg + $r3.log)
    $x = @(Norm (Acts $r1.log)); $y = @(Norm (Acts $o3))
    Same 'план против прежнего скрипта' $x $y
    $p = @($x | Where-Object { $y -ccontains $_ }); $q = @($y | Where-Object { $x -ccontains $_ })
    Say "    порядок общих действий тот же: $(($p -join "`n") -ceq ($q -join "`n")) ($($p.Count))"
  }
  $pick = { param($l) $l | Where-Object { $_ -match '^(exec|http|body|ТОКЕН|НЕТ|СТРАН)' } }
  Same 'запуски программ' (Norm (& $pick $r1.log)) (Norm (& $pick $r2.log))
  if ($id -like 'updates*') { $say = { param($l) $l | Where-Object { $_ -match '^  \S' } }; Same 'сообщения' (& $say $o1) (& $say $o2) }
  Same 'файлы' $r1.files $r2.files
  Same 'реестр' $r1.reg $r2.reg
  Say "    итог: было $(@($o1 | Where-Object { $_ -match 'ОШИБКА' }) -join ' ') / стало $(@($o2 | Where-Object { $_ -match '^ИТОГ|panicked' }) -join ' ')"
}
Say "ВСЕГО РАСХОЖДЕНИЙ: $bad"

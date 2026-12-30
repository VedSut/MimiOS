# Подмены для прежних скриптов: действия пишутся в журнал теми же словами, что и mimibuild --plan. Реестр — свои кусты.
$global:SB = $env:SB
function global:L($t) { [IO.File]::AppendAllText("$SB\log.txt", "$t`n") }
$dll = "$SB\app.dll"
if (-not (Test-Path $dll)) { Add-Type -OutputAssembly $dll -TypeDefinition @'
using System; using System.IO; using System.Linq; using System.Runtime.InteropServices; using Microsoft.Win32; using Microsoft.Win32.SafeHandles;
public static class App {
  [DllImport("advapi32.dll",CharSet=CharSet.Unicode)] static extern int RegLoadAppKeyW(string f, out IntPtr k, int sam, int opt, int res);
  public static RegistryKey Open(string path, bool make = false) {
    var p = path.Split(new[]{'\\'}, 2);
    var map = Environment.GetEnvironmentVariable("SB") + "\\hives.map"; if (!File.Exists(map)) return null;
    var line = File.ReadAllLines(map).LastOrDefault(l => l.StartsWith(p[0] + "=")); if (line == null) return null;
    IntPtr k; int r = RegLoadAppKeyW(line.Substring(p[0].Length + 1), out k, 0xF003F, 0, 0); if (r != 0) throw new Exception("куст " + line + " " + r);
    using (var root = RegistryKey.FromHandle(new SafeRegistryHandle(k, true))) return p.Length == 1 ? root.OpenSubKey("", true) : make ? root.CreateSubKey(p[1]) : root.OpenSubKey(p[1], true);
  }
  public static void Delete(string path) { var p = path.Split(new[]{'\\'}, 2); using (var r = Open(p[0])) r.DeleteSubKeyTree(p[1], false); }
}
'@ }
$global:AppDll = $dll
Add-Type -Path $dll
function global:RegPath($a) { foreach ($x in $a) { if ("$x" -like 'Registry::HKEY_LOCAL_MACHINE\*') { return "$x".Substring(29) } } }
function global:Test-Path { $r = RegPath $args; if ($r) { $k = [App]::Open($r); $null -ne $k; if ($k) { $k.Close() } } else { Microsoft.PowerShell.Management\Test-Path @args } }
function global:Get-Item { $r = RegPath $args; if ($r) { [App]::Open($r) } else { Microsoft.PowerShell.Management\Get-Item @args } }
function global:Get-ItemProperty { $r = RegPath $args; if ($r) { $k = [App]::Open($r); $h = @{}; foreach ($n in $k.GetValueNames()) { $h[$n] = $k.GetValue($n) }; $k.Close(); [pscustomobject]$h } else { Microsoft.PowerShell.Management\Get-ItemProperty @args } }
function global:Kids($r) { $k = [App]::Open($r); foreach ($n in $k.GetSubKeyNames()) { [App]::Open("$r\$n"); Kids "$r\$n" } }
function global:Get-ChildItem { $r = RegPath $args; if ($r) { Kids $r } else { Microsoft.PowerShell.Management\Get-ChildItem @args } }
function global:Remove-Item {
  param([Parameter(Position = 0)][string[]]$Path, [string[]]$LiteralPath, [switch]$Recurse, [switch]$Force)
  foreach ($p in @($Path) + @($LiteralPath) | Where-Object { $_ }) {
    $r = RegPath $p
    if ($r) { $k = [App]::Open($r); if ($k) { $k.Close(); L "delkey HKLM\$r"; [App]::Delete($r) }; continue }
    foreach ($i in @(Microsoft.PowerShell.Management\Get-Item $p -Force -ErrorAction SilentlyContinue)) { L "delete $($i.FullName)"; Microsoft.PowerShell.Management\Remove-Item -LiteralPath $i.FullName -Recurse:$Recurse -Force:$Force }
  }
}
function global:Copy-Item {
  param([Parameter(Position = 0, ValueFromPipeline)]$Path, [Parameter(Position = 1)][string]$Destination, [switch]$Recurse, [switch]$Force)
  process {
    foreach ($p in $Path) {
      if ($p -is [IO.FileSystemInfo]) { $p = $p.FullName }
      $all = @(Microsoft.PowerShell.Management\Get-Item $p -ErrorAction SilentlyContinue)
      if (-not $all) { L "НЕТ ФАЙЛА $p" }
      foreach ($i in $all) {
        $to = if ($Destination.EndsWith('\') -or [IO.Directory]::Exists($Destination)) { $Destination.TrimEnd('\') + '\' + $i.Name } else { $Destination }
        if ($i.PSIsContainer) { foreach ($f in [IO.Directory]::GetFiles($i.FullName, '*', 'AllDirectories')) { L "copy   $f -> $to$($f.Substring($i.FullName.Length))" } } else { L "copy   $($i.FullName) -> $to" }
      }
      Microsoft.PowerShell.Management\Copy-Item $p $Destination -Recurse:$Recurse -Force:$Force
    }
  }
}
function global:New-Item { param([Parameter(Position = 0)][string[]]$Path, $ItemType, [switch]$Force) foreach ($p in $Path) { L "mkdir  $p"; Microsoft.PowerShell.Management\New-Item -ItemType $ItemType -Force:$Force $p } }
function global:Rename-Item { param($Path, $NewName) $to = if ($NewName -like '*:\*') { $NewName } else { "$(Split-Path $Path)\$NewName" }; L "rename $Path -> $to"; Microsoft.PowerShell.Management\Rename-Item $Path $NewName -ErrorAction Stop }
function global:Set-Content {
  param([Parameter(Position = 0)][string]$Path, [string]$LiteralPath, $Encoding, [Parameter(ValueFromPipeline)]$Value)
  begin { $v = @() } process { $v += $Value }
  end { $p = "$Path$LiteralPath"; L "write  $p"; $h = @{ LiteralPath = $p }; if ($Encoding) { $h.Encoding = $Encoding }; $v | Microsoft.PowerShell.Management\Set-Content @h }
}
function global:Start-Sleep { }
function global:ForceSet($key, $name, $kind, $val) {
  L "set    $key [$name] = ${kind}:$val"
  $k = [App]::Open(($key -replace '^HKLM\\', ''), $true)
  switch ($kind) { 'dword' { $k.SetValue($name, [BitConverter]::ToInt32([BitConverter]::GetBytes([uint32]$val), 0), 'DWord') } 'sz' { $k.SetValue($name, "$val", 'String') } 'exp' { $k.SetValue($name, "$val", 'ExpandString') } }
  $k.Close()
}
# DISM через PowerShell и через dism.exe — одно и то же действие: записывается как вызов dism.exe
function global:Ask($image, $what, $a, $b) { L "exec   dism.exe /English /Image:$image /$what"; $f = $null; foreach ($l in Get-Content "$SB\$what.txt" -Encoding UTF8) { if ($l -match "^$a : (.*)") { $f = $matches[1] } elseif ($f -and $l -match "^$b : (.*)") { , @($f, $matches[1]); $f = $null } } }
function global:Get-AppxProvisionedPackage($Path) { Ask $Path Get-ProvisionedAppxPackages DisplayName PackageName | ForEach-Object { [pscustomobject]@{ DisplayName = $_[0]; PackageName = $_[1] } } }
function global:Get-WindowsCapability($Path) { Ask $Path Get-Capabilities 'Capability Identity' State | ForEach-Object { [pscustomobject]@{ Name = $_[0]; State = $_[1] } } }
function global:Get-WindowsOptionalFeature($Path) { Ask $Path Get-Features 'Feature Name' State | ForEach-Object { [pscustomobject]@{ FeatureName = $_[0]; State = $_[1] } } }
function global:Get-WindowsPackage($Path) { Ask $Path Get-Packages 'Package Identity' State | ForEach-Object { [pscustomobject]@{ PackageName = $_[0]; PackageState = $_[1] } } }
function global:Remove-AppxProvisionedPackage($Path, $PackageName) { L "exec   dism.exe /English /Image:$Path /Remove-ProvisionedAppxPackage /PackageName:$PackageName" }
function global:Remove-WindowsCapability($Path, $Name) { L "exec   dism.exe /English /Image:$Path /Remove-Capability /CapabilityName:$Name" }
function global:Get-CimInstance($c, $Filter) { [pscustomobject]@{ Index = 1; InterfaceType = 'USB'; Model = 'Kingston DataTraveler 3.0 USB Device'; Size = 31GB } }
function global:Get-CimAssociatedInstance { [CmdletBinding()] param([Parameter(ValueFromPipeline)]$i, $ResultClassName) process { $i } }
function global:Invoke-RestMethod {
  param([Parameter(Position = 0)][string]$Uri, $Method = 'Get', $Headers, $ContentType, $Body)
  L "http   $($Method.ToUpper()) $Uri"
  if ($Body) { L "body   $(if ($Body -is [byte[]]) { [Text.Encoding]::UTF8.GetString($Body) } else { $Body })" }
  $rel = { param($a, $d) "{`"url`":`"https://api/rel/1`",`"upload_url`":`"https://up/rel/1/assets{?name,label}`",`"html_url`":`"https://page`",`"draft`":$d,`"assets`":[$a]}" | ConvertFrom-Json }
  if ($Uri -like '*/tags/*') { throw '404' }
  switch ($Method) { 'Post' { & $rel '{"name":"Mimi.exe","url":"https://api/asset/7"}' 'true' } 'Get' { & $rel (Get-Content "$SB\apk.json" -Raw) 'true' } 'Patch' { & $rel '' 'false' } }
}

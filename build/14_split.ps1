# Разрезать ISO на части меньше 2 ГБ для выпуска на GitHub: имя.iso.001, .002… и SHA256SUMS.txt (суммы частей и целого).
# Это простое разрезание без сжатия: такие части качает и склеивает MimiUSB, а вручную — 7-Zip или copy /b a.iso.001+a.iso.002 a.iso
# Пример: 14_split.ps1 -Iso D:\MimiOS-build\out\MimiOS_10_Lite_2026.12.27_v2.0.2.iso -Name MimiOS_10_Lite_v2.0.2.iso
param([Parameter(Mandatory)][string]$Iso, [string]$Name = '', [string]$Out = 'D:\MimiOS-build\out\split', [int]$PartMB = 1900)
$ErrorActionPreference = 'Stop'
$Iso = (Resolve-Path $Iso).Path
if (-not $Name) { $Name = Split-Path $Iso -Leaf }
# имя попадает в адрес GitHub, а MimiUSB берёт только такие
if ($Name -notmatch '^[A-Za-z0-9._-]+\.iso$') { throw "имя $Name не подходит: только латиница, цифры, точка, дефис и подчёркивание, в конце .iso" }
if ($PartMB -lt 1 -or $PartMB -ge 2048) { throw 'часть должна быть меньше 2 ГБ' }
if ((Get-Item $Iso).Length -gt 999 * $PartMB * 1MB) { throw 'частей больше 999' }
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
if (Get-ChildItem $Out | Where-Object { $_.Name -like "$Name.*" -or $_.Name -eq 'SHA256SUMS.txt' }) { throw "в $Out уже лежат части или SHA256SUMS.txt: возьми пустую папку" }

function Hex($h) { ([BitConverter]::ToString($h.Hash) -replace '-', '').ToLower() }
$buf = New-Object byte[] (4MB)
$parts = @()
$src = [IO.File]::OpenRead($Iso)
try {
  $all = [Security.Cryptography.SHA256]::Create()
  while ($src.Position -lt $src.Length) {
    $p = '{0}\{1}.{2:000}' -f $Out, $Name, ($parts.Count + 1)
    $parts += $p
    $left = [long]$PartMB * 1MB
    $dst = [IO.File]::Create($p)
    try {
      while ($left -gt 0 -and ($n = $src.Read($buf, 0, [Math]::Min($left, $buf.Length))) -gt 0) {
        $dst.Write($buf, 0, $n)
        [void]$all.TransformBlock($buf, 0, $n, $null, 0)
        $left -= $n
      }
    } finally { $dst.Close() }
  }
  [void]$all.TransformFinalBlock($buf, 0, 0)
} finally { $src.Close() }

# суммы считаются по записанным файлам; заодно видно, что вместе они снова дают тот же образ
$joined = [Security.Cryptography.SHA256]::Create()
$lines = foreach ($p in $parts) {
  $one = [Security.Cryptography.SHA256]::Create()
  $f = [IO.File]::OpenRead($p)
  try {
    while (($n = $f.Read($buf, 0, $buf.Length)) -gt 0) {
      [void]$one.TransformBlock($buf, 0, $n, $null, 0)
      [void]$joined.TransformBlock($buf, 0, $n, $null, 0)
    }
  } finally { $f.Close() }
  [void]$one.TransformFinalBlock($buf, 0, 0)
  '{0}  {1}' -f (Hex $one), (Split-Path $p -Leaf)
}
[void]$joined.TransformFinalBlock($buf, 0, 0)
if ((Hex $joined) -ne (Hex $all)) { throw 'части не складываются в тот же образ' }
$text = (@('{0}  {1}' -f (Hex $all), $Name) + $lines) -join "`n"
[IO.File]::WriteAllText("$Out\SHA256SUMS.txt", "$text`n", (New-Object Text.UTF8Encoding $false))
$text

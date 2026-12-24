# Выпуск обновления Mimi на GitHub: тег vX.Y.Z из apps\mimi\Cargo.toml, вложения Mimi.exe (для версий до 1.2) и подписанный
# пакет обновления, который ставит Mimi Store. Скрипт пакета: -UpdateScript путь.cmd, перезагрузка: -Reboot.
# Образ и прочие файлы: -Files путь1,путь2 (каждый меньше 2 ГБ), текст выпуска: -NotesFile notes.md.
# Всё лежит в одном открытом репозитории -Repo: исходники, выпуски и пакет обновления, который берёт Mimi Store. Пакет нужен
# в каждом выпуске: Mimi Store смотрит только на последний.
# Выпуск сначала черновик и публикуется, когда всё загружено.
# Токен берётся из Git Credential Manager (тот же вход, что для git push).
param([string]$Repo = 'VedSut/MimiOS', [string]$Notes = '', [string]$NotesFile = '', [string[]]$Files = @(), [string]$UpdateScript = '', [switch]$Reboot)
$ErrorActionPreference = 'Stop'
# без метки BOM: с ней git и curl не понимают то, что им подают на вход
$OutputEncoding = New-Object Text.UTF8Encoding $false
[Console]::InputEncoding = New-Object Text.UTF8Encoding $false
if ($NotesFile) { $Notes = [IO.File]::ReadAllText((Resolve-Path $NotesFile), [Text.Encoding]::UTF8) }
foreach ($f in $Files) { if ((Get-Item $f).Length -ge 2GB) { throw "$f больше 2 ГБ: GitHub не примет" } }
$SRC = Split-Path $PSScriptRoot -Parent
$exe = "$SRC\apps\mimi\target\release\Mimi.exe"
$ver = (Select-String -Path "$SRC\apps\mimi\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$ver"
& "$PSScriptRoot\13_update.ps1" -Script $UpdateScript -Reboot:$Reboot
$pack = 'D:\MimiOS-build\out\update\MimiOS-update.zip', 'D:\MimiOS-build\out\update\MimiOS-update.sig'

$cred = "protocol=https`nhost=github.com`n`n" | & git credential fill
$token = ($cred | Where-Object { $_ -like 'password=*' }) -replace '^password=', ''
if (-not $token) { throw 'нет токена GitHub в Git Credential Manager' }
$h = @{ Authorization = "Bearer $token"; Accept = 'application/vnd.github+json'; 'User-Agent' = 'MimiOS-release' }
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# curl передаёт файл потоком; токен идёт через stdin, а не в командной строке
function Send-Asset($rel, $path) {
  $name = Split-Path $path -Leaf
  foreach ($a in $rel.assets) { if ($a.name -eq $name) { Invoke-RestMethod -Method Delete -Headers $h $a.url | Out-Null } }
  $up = ($rel.upload_url -replace '\{.*\}$', '') + "?name=$name"
  $out = "header = `"Authorization: Bearer $token`"" | & curl.exe -sS --fail-with-body --http1.1 --retry 3 -K - -H 'Content-Type: application/octet-stream' -H 'User-Agent: MimiOS-release' -X POST -T $path $up
  $code = $LASTEXITCODE
  $got = $null
  try { $got = $out -join '' | ConvertFrom-Json } catch { }
  if ($code -ne 0 -or -not $got.size) {
    # GitHub на больших файлах бывает отвечает 504, хотя файл принят: смотрим, что лежит в выпуске на самом деле
    Start-Sleep 20
    $got = (Invoke-RestMethod -Headers $h $rel.url).assets | Where-Object { $_.name -eq $name -and $_.state -eq 'uploaded' }
    $sum = 'sha256:' + (Get-FileHash $path).Hash.ToLower()
    if (-not $got -or $got.digest -ne $sum) { throw "$name -> curl $code $out" }
  }
  if ($got.size -ne (Get-Item $path).Length) { throw "$name загружен не полностью" }
  "$name -> $($got.size) байт, $($got.digest)"
}
function Publish-Release($repo, $text, $list) {
  $rel = $null
  try { $rel = Invoke-RestMethod -Headers $h "https://api.github.com/repos/$repo/releases/tags/$tag" } catch { }
  if (-not $rel) {
    if (-not $text) { $text = "MimiOS $ver" }
    $body = @{ tag_name = $tag; name = "MimiOS $ver"; body = $text; target_commitish = 'main'; draft = $true } | ConvertTo-Json
    $rel = Invoke-RestMethod -Method Post -Headers $h -ContentType 'application/json; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($body)) "https://api.github.com/repos/$repo/releases"
  }
  foreach ($f in $list) { Send-Asset $rel $f }
  if ($rel.draft) {
    $rel = Invoke-RestMethod -Method Patch -Headers $h -ContentType 'application/json' -Body '{"draft":false,"make_latest":"true"}' $rel.url
  }
  "$tag -> $($rel.html_url)"
}
# выпуск остаётся черновиком, пока не загрузится всё: обновление появляется у людей последним
Publish-Release $Repo $Notes (@($exe) + $pack + $Files)

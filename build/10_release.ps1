# Выпуск обновления Mimi на GitHub: тег vX.Y.Z из apps\mimi\Cargo.toml, вложение Mimi.exe.
# Токен берётся из Git Credential Manager (тот же вход, что для git push).
param([string]$Repo = 'VedSut/MimiOS', [string]$Notes = '')
$ErrorActionPreference = 'Stop'
$SRC = Split-Path $PSScriptRoot -Parent
$exe = "$SRC\apps\mimi\target\release\Mimi.exe"
$ver = (Select-String -Path "$SRC\apps\mimi\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$tag = "v$ver"

$cred = "protocol=https`nhost=github.com`n`n" | & git credential fill
$token = ($cred | Where-Object { $_ -like 'password=*' }) -replace '^password=', ''
if (-not $token) { throw 'нет токена GitHub в Git Credential Manager' }
$h = @{ Authorization = "Bearer $token"; Accept = 'application/vnd.github+json'; 'User-Agent' = 'MimiOS-release' }
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$rel = $null
try { $rel = Invoke-RestMethod -Headers $h "https://api.github.com/repos/$Repo/releases/tags/$tag" } catch { }
if (-not $rel) {
  if (-not $Notes) { $Notes = "MimiOS $ver" }
  $body = @{ tag_name = $tag; name = "MimiOS $ver"; body = $Notes; target_commitish = 'main' } | ConvertTo-Json
  $rel = Invoke-RestMethod -Method Post -Headers $h -ContentType 'application/json; charset=utf-8' -Body ([Text.Encoding]::UTF8.GetBytes($body)) "https://api.github.com/repos/$Repo/releases"
}
foreach ($a in $rel.assets) { if ($a.name -eq 'Mimi.exe') { Invoke-RestMethod -Method Delete -Headers $h $a.url | Out-Null } }
$up = ($rel.upload_url -replace '\{.*\}$', '') + '?name=Mimi.exe'
$asset = Invoke-RestMethod -Method Post -Headers $h -ContentType 'application/octet-stream' -InFile $exe $up
"$tag -> $($asset.browser_download_url)"

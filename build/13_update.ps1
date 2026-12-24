# Пакет обновления для Mimi Store: out\update\MimiOS-update.zip и подпись MimiOS-update.sig.
# Внутри те же файлы, что 07_shell.ps1 кладёт в образ. Если меняется что-то ещё (реестр, службы), положить
# скрипт рядом и передать -Script путь.cmd: он выполнится с правами системы. -Reboot — попросить перезагрузку.
# Ключ подписи лежит вне git: %LOCALAPPDATA%\MimiOS-build\update.key. Без него обновления не выпустить.
param([string]$Exe = '', [string]$Out = 'D:\MimiOS-build\out\update', [string]$Script = '', [switch]$Reboot)
$ErrorActionPreference = 'Stop'
$SRC = Split-Path $PSScriptRoot -Parent
$KEY = "$env:LOCALAPPDATA\MimiOS-build\update.key"
if (-not (Test-Path $KEY)) { $KEY = 'D:\MimiOS-key\update.key' }  # копия, которая переживает переустановку Windows
if (-not (Test-Path $KEY)) { throw "нет ключа подписи: $KEY" }
$ver = (Select-String -Path "$SRC\apps\mimi\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $Exe) {
  # всегда свежая сборка: старый Mimi.exe под новым номером обновлялся бы снова и снова
  $ErrorActionPreference = 'Continue'
  Push-Location "$SRC\apps\mimi"; & cargo build --release; $rc = $LASTEXITCODE; Pop-Location
  if ($rc -ne 0) { throw "cargo build -> $rc" }
  $ErrorActionPreference = 'Stop'
  $Exe = "$SRC\apps\mimi\target\release\Mimi.exe"
}

$T = "$Out\tree"
if (Test-Path $T) { Remove-Item $T -Recurse -Force }
$W = "$T\Windows"
New-Item -ItemType Directory -Force "$W\MimiOS\sounds", "$W\MimiOS\conpty", "$W\Web\Screen", "$W\Cursors\MimiOS" | Out-Null
Copy-Item $Exe "$W\MimiOS\Mimi.exe"
Copy-Item "$SRC\apps\mimi\sounds\*.wav" "$W\MimiOS\sounds\"
Copy-Item "$SRC\apps\mimi\assets\conpty\*" "$W\MimiOS\conpty\"
Copy-Item "$SRC\art\out\Windows\Web\Screen\mimios_lock.jpg", "$SRC\art\out\Windows\Web\Screen\mimios_welcome.png" "$W\Web\Screen\"
Copy-Item "$SRC\art\out\Windows\Cursors\MimiOS\*" "$W\Cursors\MimiOS\"
$m = @("version=$ver", "reboot=$([int][bool]$Reboot)")
if ($Script) { Copy-Item $Script "$T\update.cmd"; $m += 'run=update.cmd' }
[IO.File]::WriteAllLines("$T\manifest.txt", $m)

$zip = "$Out\MimiOS-update.zip"; $sig = "$Out\MimiOS-update.sig"
Remove-Item $zip, $sig -Force -ErrorAction SilentlyContinue
& "$env:WINDIR\System32\tar.exe" -a -c -f $zip -C $T manifest.txt Windows $(if ($Script) { 'update.cmd' })
if ($LASTEXITCODE -ne 0) { throw "tar -> $LASTEXITCODE" }
$ErrorActionPreference = 'Continue'   # cargo пишет ход сборки в stderr
Push-Location "$SRC\apps\mimi"
& cargo run -q --example sign -- sign $KEY $zip $sig
$rc = $LASTEXITCODE; Pop-Location
if ($rc -ne 0 -or (Get-Item $sig).Length -ne 64) { throw "подпись -> $rc" }
Remove-Item $T -Recurse -Force
"$ver -> $zip, $([math]::Round((Get-Item $zip).Length / 1MB, 1)) МБ"

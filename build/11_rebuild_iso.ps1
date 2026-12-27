# Пересборка ISO по готовому work\install.wim: свежие Mimi.exe, MimiSetup и звуки (07_shell),
# среда установки (03_boot), сжатие в ESD (06_export), ISO (04_iso). Запускать от администратора.
param([string]$Suffix = '', [switch]$IsoOnly, [switch]$Split)
# -IsoOnly: только упаковать ISO из готовых boot_final.wim и install.esd; -Split: образ частями .swm, если .esd больше 4 ГБ
$ErrorActionPreference = 'Stop'
$B = 'D:\MimiOS-build'
$status = "$B\work\11_rebuild.status"
'running' | Set-Content $status

# папка монтирования должна быть пустой: занятую снимаем без сохранения, остатки откладываем в сторону
function Reset-MountDir($dir) {
  $info = (& dism.exe /English /Get-MountedWimInfo) -join "`n"
  if ($info -match [regex]::Escape($dir)) { & dism.exe /English /Unmount-Image "/MountDir:$dir" /Discard | Out-Null }
  if ((Test-Path $dir) -and (Get-ChildItem $dir -Force | Select-Object -First 1)) {
    $old = $dir + '_stale_' + (Get-Date -Format 'yyyyMMdd_HHmmss')
    Rename-Item $dir $old
    Write-Host "leftovers -> $old"
  }
  New-Item -ItemType Directory -Force $dir | Out-Null
}

try {
  if (-not $IsoOnly) {
    & dism.exe /English /Cleanup-Wim | Out-Null
    Reset-MountDir "$B\mount"
    Reset-MountDir "$B\bmount"
    Reset-MountDir "$B\srcmount"  # исходный образ, подключается только для чтения
    & "$PSScriptRoot\07_shell.ps1"
    & "$PSScriptRoot\03_boot.ps1"
    & "$PSScriptRoot\06_export.ps1" -Split:$Split
  }
  $r = & "$PSScriptRoot\04_iso.ps1" -Suffix $Suffix
  $r
  "ok $r" | Set-Content $status
} catch {
  "fail $($_.Exception.Message)" | Set-Content $status
  throw
}

# Шаг 4: собрать ISO только из нужного: загрузчики, boot.wim, install.esd (или install*.swm), папка Drivers.
param([switch]$Stub, [switch]$Wim, [string]$Suffix = '')  # -Wim: тестовая сборка, install.wim без сжатия в ESD
$ErrorActionPreference = 'Stop'
$B     = 'D:\MimiOS-build'
$ISO   = "$B\iso"
$STAGE = "$B\stage"
$OUT   = "$B\out"
$OSC   = 'C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg'
$name  = 'MimiOS_10_Lite_' + (Get-Date -Format 'yyyy.MM.dd') + $Suffix + '.iso'

Remove-Item $STAGE -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$STAGE\sources", "$STAGE\Drivers", $OUT | Out-Null
& robocopy.exe "$ISO\boot" "$STAGE\boot" /E /R:1 /W:1 /NFL /NDL /NJH /NJS | Out-Null
& robocopy.exe "$ISO\efi"  "$STAGE\efi"  /E /R:1 /W:1 /NFL /NDL /NJH /NJS | Out-Null
Copy-Item "$ISO\bootmgr", "$ISO\bootmgr.efi" $STAGE
Copy-Item "$B\work\boot_final.wim" "$STAGE\sources\boot.wim"
if ($Stub) { $name = 'MimiOS_stub_test.iso'; 'stub' | Set-Content "$STAGE\sources\install.esd" }
elseif ($Wim) { $name = 'MimiOS_test_wim.iso'; Copy-Item "$B\work\install.wim" "$STAGE\sources\install.wim" }
else {
  # install.esd или части install*.swm (06_export -Split)
  $img = Get-ChildItem "$ISO\sources\install*" -Include install.esd, install*.swm
  if (-not $img) { throw "нет образа в $ISO\sources: сначала 06_export.ps1" }
  $img | Copy-Item -Destination "$STAGE\sources\"
}
'MimiOS 10 Lite' | Set-Content -Encoding ASCII "$STAGE\mimios.tag"
@"
Сюда можно положить свои драйверы (папки с .inf-файлами).
Mimi найдёт их сама: драйверы дисков и сети загрузятся прямо в установщик,
а все отмеченные попадут в установленную систему.
Можно и вручную: кнопка «Добавить папку…» на шаге «Драйверы».
"@ | Set-Content -Encoding UTF8 "$STAGE\Drivers\README.txt"

# меню загрузки: «MimiOS» вместо «Windows Setup», без логотипа Windows (первой появится Mimi)
foreach ($store in "$STAGE\boot\bcd", "$STAGE\efi\microsoft\boot\bcd") {
  & attrib.exe -r -s -h $store
  & bcdedit.exe /store $store /set '{default}' description 'MimiOS 10 Lite' | Out-Null
  & bcdedit.exe /store $store /set '{default}' bootuxdisabled on | Out-Null
  & bcdedit.exe /store $store /deletevalue '{default}' bootmenupolicy 2>$null | Out-Null
}

# oscdimg пишет прогресс в stderr: при Stop PowerShell принял бы его за ошибку и оборвал запись
$ErrorActionPreference = 'Continue'
$bd = "2#p0,e,b$STAGE\boot\etfsboot.com#pEF,e,b$STAGE\efi\microsoft\boot\efisys.bin"
& "$OSC\oscdimg.exe" -m -o -u2 -udfver102 -lMIMIOS "-bootdata:$bd" $STAGE "$OUT\$name"
if ($LASTEXITCODE -ne 0) { throw "oscdimg -> $LASTEXITCODE" }
$iso = Get-Item "$OUT\$name"
'{0}  {1:N2} GB' -f $iso.FullName, ($iso.Length / 1GB)

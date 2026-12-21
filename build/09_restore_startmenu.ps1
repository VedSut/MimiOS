# Возвращает StartMenuExperienceHost в work\install.wim из исходного pro_src.wim (вместе с правами доступа)
$ErrorActionPreference = 'Continue'
$B = 'D:\MimiOS-build'; $M = "$B\mount"; $R = "$B\srcmount"
$app = 'Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy'
New-Item -ItemType Directory -Force $R | Out-Null
& dism.exe /English /Mount-Image "/ImageFile:$B\work\pro_src.wim" /Index:1 "/MountDir:$R" /ReadOnly
if ($LASTEXITCODE -ne 0) { throw "mount src -> $LASTEXITCODE" }
& dism.exe /English /Mount-Image "/ImageFile:$B\work\install.wim" /Index:1 "/MountDir:$M"
if ($LASTEXITCODE -ne 0) { throw "mount -> $LASTEXITCODE" }
& robocopy.exe "$R\$app" "$M\$app" /E /COPYALL /B /R:0 /W:0 /NFL /NDL /NJH
Write-Host "robocopy $LASTEXITCODE"
& icacls.exe "$M\$app" /setowner 'NT SERVICE\TrustedInstaller' /T /C /Q | Out-Null
& dism.exe /English /Unmount-Image "/MountDir:$R" /Discard
& dism.exe /English /Unmount-Image "/MountDir:$M" /Commit
if ($LASTEXITCODE -ne 0) { throw "commit -> $LASTEXITCODE" }
Write-Host 'restored'

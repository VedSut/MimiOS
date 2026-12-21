# MimiOS: оформление текущего пользователя (основное уже вшито в профиль по умолчанию)
$ErrorActionPreference = 'SilentlyContinue'
$wall = "$env:WINDIR\Web\Wallpaper\Windows\img0.jpg"
Set-ItemProperty 'HKCU:\Control Panel\Desktop' -Name Wallpaper -Value $wall
Set-ItemProperty 'HKCU:\Control Panel\Desktop' -Name WallpaperStyle -Value '10'
Add-Type -Namespace Mimi -Name Spi -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int SystemParametersInfo(int a, int b, string c, int d);'
[Mimi.Spi]::SystemParametersInfo(0x14, 0, $wall, 3) | Out-Null
# тёмная тема и акцент Mimi на случай, если профиль создавался до копирования настроек
$p = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
New-Item $p -Force | Out-Null
Set-ItemProperty $p -Name AppsUseLightTheme -Value 0 -Type DWord
Set-ItemProperty $p -Name SystemUsesLightTheme -Value 0 -Type DWord
Set-ItemProperty $p -Name ColorPrevalence -Value 1 -Type DWord

@echo off
rem пароль автовхода unattend больше не нужен: стираем его отовсюду
reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v DefaultPassword /f >nul 2>&1
reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v AutoAdminLogon /t REG_SZ /d 0 /f >nul
del /f /q "%WINDIR%\Panther\unattend.xml" "%WINDIR%\Panther\unattend-original.xml" >nul 2>&1
rem этап настройки Windows сам переводит Центр обновления из «Отключена» во «Вручную»: возвращаем
sc config wuauserv start= disabled >nul 2>&1
sc stop wuauserv >nul 2>&1
schtasks /create /tn "MimiOS\KeepUpdatesOff" /tr "%WINDIR%\MimiOS\keepoff.cmd" /sc onstart /ru SYSTEM /rl highest /f >nul 2>&1
rmdir /s /q "%~dp0..\payload"
exit /b 0

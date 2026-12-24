@echo off
rem MimiOS 1.4.2 (also covers a jump from 1.2.0): turn Windows notification services back on (NVIDIA App needs them). Takes effect after reboot.
set K=HKLM\SYSTEM\CurrentControlSet\Services
reg add "%K%\WpnService" /v Start /t REG_DWORD /d 2 /f >nul || exit /b 1
reg add "%K%\WpnUserService" /v Start /t REG_DWORD /d 2 /f >nul || exit /b 1
for /f "delims=" %%S in ('reg query "%K%" ^| findstr /i /r "\\WpnUserService_[0-9a-f]*$"') do reg add "%%S" /v Start /t REG_DWORD /d 2 /f >nul
rem the elevated shell task, so that the next logon does not ask for administrator rights
start "" /wait "%SystemRoot%\MimiOS\Mimi.exe" --admin update-setup
exit /b 0

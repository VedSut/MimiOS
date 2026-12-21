@echo off
set P=%~dp0..\payload
set T=%TEMP%\mimios_dx
"%P%\dx_jun2010.exe" /Q /T:"%T%"
"%T%\DXSETUP.exe" /silent
rmdir /s /q "%T%"
exit /b 0

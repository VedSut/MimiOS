@echo off
rem MimiOS: выполняется от SYSTEM после OOBE, до первого входа
set P=%WINDIR%\Setup\MimiOS\payload
set L=%WINDIR%\Setup\MimiOS\setupcomplete.log
echo [%date% %time%] start>>"%L%"
"%P%\firefox.exe" /S /DesktopShortcut=true /PreventRebootRequired=true>>"%L%" 2>&1
echo firefox %errorlevel%>>"%L%"
"%P%\7zip.exe" /S /D="%ProgramFiles%\7-Zip">>"%L%" 2>&1
echo 7zip %errorlevel%>>"%L%"
del /f /q "%P%\firefox.exe" "%P%\7zip.exe"
powercfg -h off
echo [%date% %time%] done>>"%L%"

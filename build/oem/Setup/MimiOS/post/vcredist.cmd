@echo off
set P=%~dp0..\payload
"%P%\vc2005_x86.exe" /q
"%P%\vc2005_x64.exe" /q
"%P%\vc2008_x86.exe" /q
"%P%\vc2008_x64.exe" /q
"%P%\vc2010_x86.exe" /q /norestart
"%P%\vc2010_x64.exe" /q /norestart
"%P%\vc2012_x86.exe" /install /quiet /norestart
"%P%\vc2012_x64.exe" /install /quiet /norestart
"%P%\vc2013_x86.exe" /install /quiet /norestart
"%P%\vc2013_x64.exe" /install /quiet /norestart
"%P%\vc2022_x86.exe" /install /quiet /norestart
"%P%\vc2022_x64.exe" /install /quiet /norestart
exit /b 0

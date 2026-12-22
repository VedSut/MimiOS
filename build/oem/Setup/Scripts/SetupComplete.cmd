@echo off
rem MimiOS: выполняется от SYSTEM после OOBE, до первого входа
set P=%WINDIR%\Setup\MimiOS\payload
set L=%WINDIR%\Setup\MimiOS\setupcomplete.log
echo [%date% %time%] start>>"%L%"
"%P%\firefox.exe" /S /DesktopShortcut=true /PreventRebootRequired=true>>"%L%" 2>&1
>>"%L%" echo firefox %errorlevel%
"%P%\7zip.exe" /S /D="%ProgramFiles%\7-Zip">>"%L%" 2>&1
>>"%L%" echo 7zip %errorlevel%
del /f /q "%P%\firefox.exe" "%P%\7zip.exe"
powercfg -h off
rem задача, которая ставит обновления из Mimi Store
start "" /wait "%WINDIR%\MimiOS\Mimi.exe" --admin update-setup
>>"%L%" echo update-setup %errorlevel%
rem ненужные фоновые задачи. Первая при выключенной синхронизации зависает и не даёт перезагрузиться
for %%t in (
  "International\Synchronize Language Settings"
  "Application Experience\MareBackup"
  "Application Experience\Microsoft Compatibility Appraiser"
  "Application Experience\ProgramDataUpdater"
  "Application Experience\StartupAppTask"
  "Customer Experience Improvement Program\Consolidator"
  "Customer Experience Improvement Program\UsbCeip"
  "Autochk\Proxy"
  "DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector"
  "Feedback\Siuf\DmClient"
  "Feedback\Siuf\DmClientOnScenarioDownload"
  "Flighting\FeatureConfig\ReconcileFeatures"
  "Flighting\FeatureConfig\UsageDataFlushing"
  "Flighting\FeatureConfig\UsageDataReporting"
  "Flighting\OneSettings\RefreshCache"
  "CloudRestore\Backup"
  "AppListBackup\Backup"
  "AppListBackup\BackupNonMaintenance"
  "Maintenance\WinSAT"
  "Device Information\Device"
  "Device Information\Device User"
  "Diagnosis\Scheduled"
  "Diagnosis\RecommendedTroubleshootingScanner"
  "Input\LocalUserSyncDataAvailable"
  "Input\MouseSyncDataAvailable"
  "Input\PenSyncDataAvailable"
  "Input\TouchpadSyncDataAvailable"
) do schtasks /change /tn "\Microsoft\Windows\%%~t" /disable >nul 2>&1
schtasks /query /tn "\Microsoft\Windows\International\Synchronize Language Settings">>"%L%" 2>&1
echo [%date% %time%] done>>"%L%"

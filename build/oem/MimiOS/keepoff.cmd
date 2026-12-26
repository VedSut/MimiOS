@echo off
rem Обслуживание Windows после установки компонентов включает Центр обновления обратно: при каждой загрузке выключаем
rem Microsoft Store без wuauserv не работает: если он включён в настройках, эту службу не трогаем
set "wu=wuauserv"
reg query HKLM\SYSTEM\CurrentControlSet\Services\InstallService /v Start 2>nul | find "0x4" >nul || set "wu="
for %%s in (%wu% UsoSvc WaaSMedicSvc) do (
  sc config %%s start= disabled >nul 2>&1
  sc stop %%s >nul 2>&1
)
exit /b 0

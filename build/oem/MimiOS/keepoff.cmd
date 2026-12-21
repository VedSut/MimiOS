@echo off
rem Обслуживание Windows после установки компонентов включает Центр обновления обратно: при каждой загрузке выключаем
for %%s in (wuauserv UsoSvc WaaSMedicSvc) do (
  sc config %%s start= disabled >nul 2>&1
  sc stop %%s >nul 2>&1
)
exit /b 0

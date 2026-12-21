@echo off
chcp 65001 >nul
rem «Максимальная производительность» (Ultimate Performance) с постоянным GUID
powercfg -duplicatescheme e9a42b02-d5df-448d-aa00-03f14749eb61 4d1d1d1d-1111-4aaa-9999-0000d0d0d0d0 >nul 2>&1
powercfg -changename 4d1d1d1d-1111-4aaa-9999-0000d0d0d0d0 "MimiOS Performance" "Максимальная производительность" >nul 2>&1
powercfg -setactive 4d1d1d1d-1111-4aaa-9999-0000d0d0d0d0 >nul 2>&1 || powercfg -setactive 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c
powercfg -h off
exit /b 0

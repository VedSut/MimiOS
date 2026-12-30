@echo off
rem Windows сама запускает файл с этим именем от SYSTEM после OOBE, до первого входа. Вся работа — в apps\mimi\src\first.rs
start "" /wait "%WINDIR%\MimiOS\Mimi.exe" --first after-setup

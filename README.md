# MimiOS 10 Lite

Облегчённая Windows 10 Pro 22H2 со своей оболочкой и помощницей Mimi.

## Что внутри
- `installer/` — установщик MimiSetup (WinPE): драйверы, диск, учётная запись, программы, оформление, починка установленной системы.
- `apps/mimi/` — `Mimi.exe`: док, Пуск, поиск, уведомления, Alt+Tab, Win+V, снимки экрана, виджеты, меню рабочего стола, Mimi Files, Mimi Settings, Mimi Monitor, Mimi Store, питомец.
- `build/` — сборка образа (PowerShell, DISM, от администратора): `01_extract` → `02_install` → `05_stage1` → `07_shell` → `03_boot` → `06_export` → `04_iso`. Рабочая папка `D:\MimiOS-build`.
- `voice/`, `art/`, `theme/`, `tools/` — голос, картинки, тема окон и вспомогательные скрипты.

## Сборка
```
cd apps\mimi && cargo build --release
cd installer && cargo build --release
powershell -File build\11_rebuild_iso.ps1   # от администратора: образ и ISO по готовому work\install.wim
```

## Выпуск обновления Mimi
`build\10_release.ps1` создаёт выпуск `vX.Y.Z` (версия из `apps\mimi\Cargo.toml`) и прикладывает `Mimi.exe`. Mimi Update в системе
берёт его из этого репозитория, когда репозиторий открыт для чтения без входа.

## Важно
- В системе нет Защитника Windows, обновления Windows выключены (включаются в Mimi Settings → Функции Windows).
- Логотип загрузки (HackBGRT) ставится, только если Secure Boot выключен.

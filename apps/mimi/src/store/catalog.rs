//! Каталог Mimi Store. Ссылки ведут на официальные сайты и релизы разработчиков
//! и всегда отдают последнюю версию.

use crate::widgets::Ic;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cat { Browsers, Chat, Games, Media, Work, Dev }

impl Cat {
    pub const ALL: [Cat; 6] = [Cat::Browsers, Cat::Chat, Cat::Games, Cat::Media, Cat::Work, Cat::Dev];
    pub fn title(self) -> &'static str {
        match self { Cat::Browsers => "Браузеры", Cat::Chat => "Общение", Cat::Games => "Игры", Cat::Media => "Музыка и видео", Cat::Work => "Работа и учёба", Cat::Dev => "Для разработчиков" }
    }
    pub fn icon(self) -> Ic {
        match self { Cat::Browsers => Ic::Globe, Cat::Chat => Ic::Bell, Cat::Games => Ic::Rocket, Cat::Media => Ic::Music, Cat::Work => Ic::Doc, Cat::Dev => Ic::Terminal }
    }
}

pub enum Source {
    /// прямая ссылка, имя файла
    Direct(&'static str, &'static str),
    /// репозиторий GitHub и маска файла в последнем выпуске
    GitHub(&'static str, &'static str),
    /// страница-список файлов и маска
    Listing(&'static str, &'static str),
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// exe: ключи тихой установки (пусто — откроется обычный установщик) и нужны ли права администратора
    Exe(&'static str, bool),
    /// msi: msiexec /qn с правами администратора
    Msi,
}

pub struct Entry {
    pub name: &'static str,
    pub cat: Cat,
    pub desc: &'static str,
    pub kw: &'static str,
    pub mono: &'static str,
    pub color: (u8, u8, u8),
    pub source: Source,
    pub kind: Kind,
    /// части DisplayName в списке установленных программ
    pub detect: &'static [&'static str],
    /// известные пути exe (с переменными среды) — на случай, если в списке программ её нет
    pub exe: &'static [&'static str],
    /// короткая пометка под кнопкой
    pub note: &'static str,
}

pub const CATALOG: &[Entry] = &[
    // браузеры
    Entry { name: "Firefox", cat: Cat::Browsers, desc: "Быстрый браузер, который не следит за вами. Уже стоит в MimiOS.", kw: "браузер mozilla интернет", mono: "F", color: (255, 112, 57),
        source: Source::Direct("https://download.mozilla.org/?product=firefox-latest-ssl&os=win64&lang=ru", "FirefoxSetup.exe"), kind: Kind::Exe("/S", true),
        detect: &["Mozilla Firefox"], exe: &[r"%ProgramFiles%\Mozilla Firefox\firefox.exe"], note: "" },
    Entry { name: "Google Chrome", cat: Cat::Browsers, desc: "Браузер Google с синхронизацией закладок и паролей.", kw: "браузер хром гугл интернет", mono: "C", color: (66, 133, 244),
        source: Source::Direct("https://dl.google.com/dl/chrome/install/googlechromestandaloneenterprise64.msi", "ChromeSetup.msi"), kind: Kind::Msi,
        detect: &["Google Chrome"], exe: &[r"%ProgramFiles%\Google\Chrome\Application\chrome.exe"], note: "" },
    Entry { name: "Brave", cat: Cat::Browsers, desc: "Браузер на основе Chromium со встроенной блокировкой рекламы.", kw: "браузер реклама блокировщик", mono: "B", color: (251, 84, 43),
        source: Source::Direct("https://laptop-updates.brave.com/latest/winx64", "BraveBrowserSetup.exe"), kind: Kind::Exe("", false),
        detect: &["Brave"], exe: &[r"%ProgramFiles%\BraveSoftware\Brave-Browser\Application\brave.exe", r"%LOCALAPPDATA%\BraveSoftware\Brave-Browser\Application\brave.exe"], note: "Поставится сам за минуту" },
    // общение
    Entry { name: "Telegram", cat: Cat::Chat, desc: "Мессенджер: чаты, каналы, звонки и файлы до 2 ГБ.", kw: "телеграм мессенджер чат", mono: "T", color: (42, 171, 238),
        source: Source::Direct("https://telegram.org/dl/desktop/win64", "tsetup-x64.exe"), kind: Kind::Exe("", false),
        detect: &["Telegram Desktop"], exe: &[r"%APPDATA%\Telegram Desktop\Telegram.exe"], note: "Откроется установщик" },
    Entry { name: "Discord", cat: Cat::Chat, desc: "Голосовые каналы и чаты для друзей и игровых сообществ.", kw: "дискорд голос чат игры", mono: "D", color: (88, 101, 242),
        source: Source::Direct("https://discord.com/api/downloads/distributions/app/installers/latest?channel=stable&platform=win&arch=x64", "DiscordSetup.exe"), kind: Kind::Exe("-s", false),
        detect: &["Discord"], exe: &[r"%LOCALAPPDATA%\Discord\Update.exe"], note: "" },
    // игры
    Entry { name: "Steam", cat: Cat::Games, desc: "Магазин и библиотека игр от Valve.", kw: "стим игры магазин valve", mono: "S", color: (23, 26, 33),
        source: Source::Direct("https://cdn.cloudflare.steamstatic.com/client/installer/SteamSetup.exe", "SteamSetup.exe"), kind: Kind::Exe("/S", true),
        detect: &["Steam"], exe: &[r"%ProgramFiles(x86)%\Steam\steam.exe"], note: "" },
    Entry { name: "Epic Games", cat: Cat::Games, desc: "Лаунчер Epic: Fortnite и бесплатные игры каждую неделю.", kw: "эпик игры fortnite лаунчер", mono: "E", color: (42, 42, 42),
        source: Source::Direct("https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncherInstaller.msi", "EpicInstaller.msi"), kind: Kind::Msi,
        detect: &["Epic Games Launcher"], exe: &[r"%ProgramFiles(x86)%\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"], note: "" },
    Entry { name: "Roblox", cat: Cat::Games, desc: "Миллионы игр, которые делают сами игроки.", kw: "роблокс игры", mono: "R", color: (226, 35, 26),
        source: Source::Direct("https://www.roblox.com/download/client?os=win", "RobloxPlayerInstaller.exe"), kind: Kind::Exe("", false),
        detect: &["Roblox Player"], exe: &[], note: "Поставится сам" },
    Entry { name: "Minecraft Launcher", cat: Cat::Games, desc: "Официальный лаунчер Minecraft: Java и Bedrock.", kw: "майнкрафт лаунчер игры", mono: "M", color: (96, 160, 64),
        source: Source::Direct("https://launcher.mojang.com/download/MinecraftInstaller.exe", "MinecraftInstaller.exe"), kind: Kind::Exe("", true),
        detect: &["Minecraft Launcher"], exe: &[r"%ProgramFiles(x86)%\Minecraft Launcher\MinecraftLauncher.exe"], note: "Откроется установщик" },
    // музыка и видео
    Entry { name: "VLC", cat: Cat::Media, desc: "Плеер, который открывает любое видео и музыку.", kw: "плеер видео фильмы музыка", mono: "V", color: (255, 136, 0),
        source: Source::Listing("https://get.videolan.org/vlc/last/win64/", "vlc-*-win64.exe"), kind: Kind::Exe("/S", true),
        detect: &["VLC media player"], exe: &[r"%ProgramFiles%\VideoLAN\VLC\vlc.exe"], note: "" },
    Entry { name: "MPC-HC", cat: Cat::Media, desc: "Лёгкий классический видеоплеер.", kw: "плеер видео media player classic", mono: "M", color: (60, 60, 70),
        source: Source::GitHub("clsid2/mpc-hc", "MPC-HC.*.x64.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["MPC-HC"], exe: &[r"%ProgramFiles%\MPC-HC\mpc-hc64.exe"], note: "" },
    Entry { name: "Spotify", cat: Cat::Media, desc: "Музыка и подкасты.", kw: "спотифай музыка", mono: "S", color: (30, 215, 96),
        source: Source::Direct("https://download.scdn.co/SpotifySetup.exe", "SpotifySetup.exe"), kind: Kind::Exe("", false),
        detect: &["Spotify"], exe: &[r"%APPDATA%\Spotify\Spotify.exe"], note: "Поставится сам" },
    Entry { name: "OBS Studio", cat: Cat::Media, desc: "Запись экрана и стримы.", kw: "запись экрана стрим обс", mono: "O", color: (48, 46, 60),
        source: Source::GitHub("obsproject/obs-studio", "OBS-Studio-*-Windows-x64-Installer.exe"), kind: Kind::Exe("/S", true),
        detect: &["OBS Studio"], exe: &[r"%ProgramFiles%\obs-studio\bin\64bit\obs64.exe"], note: "" },
    Entry { name: "Audacity", cat: Cat::Media, desc: "Запись и обработка звука.", kw: "звук аудио редактор запись", mono: "A", color: (0, 86, 214),
        source: Source::GitHub("audacity/audacity", "audacity-win-*-x86_64.msi"), kind: Kind::Msi,
        detect: &["Audacity"], exe: &[r"%ProgramFiles%\Audacity\Audacity.exe"], note: "" },
    // работа
    Entry { name: "ONLYOFFICE", cat: Cat::Work, desc: "Документы, таблицы и презентации, совместимые с Word и Excel.", kw: "офис word excel документы таблицы", mono: "O", color: (255, 111, 61),
        source: Source::GitHub("ONLYOFFICE/DesktopEditors", "DesktopEditors_x64.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["ONLYOFFICE"], exe: &[r"%ProgramFiles%\ONLYOFFICE\DesktopEditors\DesktopEditors.exe"], note: "" },
    Entry { name: "Notepad++", cat: Cat::Work, desc: "Удобный текстовый редактор с вкладками и подсветкой.", kw: "блокнот текст редактор notepad", mono: "N", color: (144, 224, 80),
        source: Source::GitHub("notepad-plus-plus/notepad-plus-plus", "npp.*.Installer.x64.exe"), kind: Kind::Exe("/S", true),
        detect: &["Notepad++"], exe: &[r"%ProgramFiles%\Notepad++\notepad++.exe"], note: "" },
    Entry { name: "qBittorrent", cat: Cat::Work, desc: "Торрент-клиент без рекламы.", kw: "торрент скачать", mono: "q", color: (50, 120, 200),
        source: Source::GitHub("qbittorrent/qBittorrent", "qbittorrent_*_x64_setup.exe"), kind: Kind::Exe("/S", true),
        detect: &["qBittorrent"], exe: &[r"%ProgramFiles%\qBittorrent\qbittorrent.exe"], note: "" },
    // разработка
    Entry { name: "Visual Studio Code", cat: Cat::Dev, desc: "Редактор кода с расширениями для любого языка.", kw: "код редактор vscode программирование", mono: "<>", color: (0, 122, 204),
        source: Source::Direct("https://code.visualstudio.com/sha/download?build=stable&os=win32-x64-user", "VSCodeUserSetup.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART /MERGETASKS=!runcode", false),
        detect: &["Microsoft Visual Studio Code"], exe: &[r"%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe"], note: "" },
    Entry { name: "Git", cat: Cat::Dev, desc: "Контроль версий и Git Bash.", kw: "гит git bash версии", mono: "G", color: (240, 80, 50),
        source: Source::GitHub("git-for-windows/git", "Git-*-64-bit.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["Git"], exe: &[r"%ProgramFiles%\Git\git-bash.exe"], note: "" },
];

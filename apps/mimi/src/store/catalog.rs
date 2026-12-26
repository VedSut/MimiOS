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
    /// страница загрузки: первая ссылка, где имя файла подходит под маску
    Page(&'static str, &'static str),
    /// Node.js: последняя версия с долгой поддержкой
    Node,
}

/// как узнать последнюю версию. Первое поле — начало путей программы: пока она оттуда запущена, обновлять нельзя
pub enum Fresh {
    /// следит за новыми версиями сама
    Own,
    /// спросить негде: rustup-init обновляет только себя, а не компилятор
    Unknown,
    /// номер стоит в имени установщика на месте звёздочки
    File(&'static str),
    /// номер в метке выпуска GitHub
    Tag(&'static str),
    /// номер в тексте по адресу, между двумя кусочками
    Text(&'static str, &'static str, &'static str, &'static str),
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
    /// значок 96×96 с прозрачным фоном (assets/store)
    pub icon: &'static [u8],
    pub source: Source,
    pub kind: Kind,
    /// части DisplayName в списке установленных программ
    pub detect: &'static [&'static str],
    /// известные пути exe (с переменными среды) — на случай, если в списке программ её нет
    pub exe: &'static [&'static str],
    pub fresh: Fresh,
    /// у программы нет окна: команда, с которой открыть терминал (пусто — обычная программа)
    pub run: &'static str,
    /// короткая пометка под кнопкой
    pub note: &'static str,
}

macro_rules! icon { ($n:literal) => { include_bytes!(concat!("../../assets/store/", $n, ".png")) }; }

pub const CATALOG: &[Entry] = &[
    // браузеры
    Entry { name: "Firefox", cat: Cat::Browsers, desc: "Быстрый браузер, который не следит за вами. Уже стоит в MimiOS.", kw: "браузер mozilla интернет", icon: icon!("firefox"),
        source: Source::Direct("https://download.mozilla.org/?product=firefox-latest-ssl&os=win64&lang=ru", "FirefoxSetup.exe"), kind: Kind::Exe("/S", true),
        detect: &["Mozilla Firefox"], exe: &[r"%ProgramFiles%\Mozilla Firefox\firefox.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Google Chrome", cat: Cat::Browsers, desc: "Браузер Google с синхронизацией закладок и паролей.", kw: "браузер хром гугл интернет", icon: icon!("chrome"),
        source: Source::Direct("https://dl.google.com/dl/chrome/install/googlechromestandaloneenterprise64.msi", "ChromeSetup.msi"), kind: Kind::Msi,
        detect: &["Google Chrome"], exe: &[r"%ProgramFiles%\Google\Chrome\Application\chrome.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Brave", cat: Cat::Browsers, desc: "Браузер на основе Chromium со встроенной блокировкой рекламы.", kw: "браузер реклама блокировщик", icon: icon!("brave"),
        source: Source::Direct("https://laptop-updates.brave.com/latest/winx64", "BraveBrowserSetup.exe"), kind: Kind::Exe("", false),
        detect: &["Brave"], exe: &[r"%ProgramFiles%\BraveSoftware\Brave-Browser\Application\brave.exe", r"%LOCALAPPDATA%\BraveSoftware\Brave-Browser\Application\brave.exe"], fresh: Fresh::Own, run: "", note: "Поставится сам за минуту" },
    // общение
    Entry { name: "Telegram", cat: Cat::Chat, desc: "Мессенджер: чаты, каналы, звонки и файлы до 2 ГБ.", kw: "телеграм мессенджер чат", icon: icon!("telegram"),
        source: Source::Direct("https://telegram.org/dl/desktop/win64", "tsetup-x64.exe"), kind: Kind::Exe("", false),
        detect: &["Telegram Desktop"], exe: &[r"%APPDATA%\Telegram Desktop\Telegram.exe"], fresh: Fresh::Own, run: "", note: "Откроется установщик" },
    Entry { name: "Discord", cat: Cat::Chat, desc: "Голосовые каналы и чаты для друзей и игровых сообществ.", kw: "дискорд голос чат игры", icon: icon!("discord"),
        source: Source::Direct("https://discord.com/api/downloads/distributions/app/installers/latest?channel=stable&platform=win&arch=x64", "DiscordSetup.exe"), kind: Kind::Exe("-s", false),
        detect: &["Discord"], exe: &[r"%LOCALAPPDATA%\Discord\Update.exe"], fresh: Fresh::Own, run: "", note: "" },
    // игры
    Entry { name: "Steam", cat: Cat::Games, desc: "Магазин и библиотека игр от Valve.", kw: "стим игры магазин valve", icon: icon!("steam"),
        source: Source::Direct("https://cdn.cloudflare.steamstatic.com/client/installer/SteamSetup.exe", "SteamSetup.exe"), kind: Kind::Exe("/S", true),
        detect: &["Steam"], exe: &[r"%ProgramFiles(x86)%\Steam\steam.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Epic Games", cat: Cat::Games, desc: "Лаунчер Epic: Fortnite и бесплатные игры каждую неделю.", kw: "эпик игры fortnite лаунчер", icon: icon!("epic"),
        source: Source::Direct("https://launcher-public-service-prod06.ol.epicgames.com/launcher/api/installer/download/EpicGamesLauncherInstaller.msi", "EpicInstaller.msi"), kind: Kind::Msi,
        detect: &["Epic Games Launcher"], exe: &[r"%ProgramFiles(x86)%\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Roblox", cat: Cat::Games, desc: "Миллионы игр, которые делают сами игроки.", kw: "роблокс игры", icon: icon!("roblox"),
        source: Source::Direct("https://www.roblox.com/download/client?os=win", "RobloxPlayerInstaller.exe"), kind: Kind::Exe("", false),
        detect: &["Roblox Player"], exe: &[], fresh: Fresh::Own, run: "", note: "Поставится сам" },
    Entry { name: "Minecraft Launcher", cat: Cat::Games, desc: "Официальный лаунчер Minecraft: Java и Bedrock.", kw: "майнкрафт лаунчер игры", icon: icon!("minecraft"),
        source: Source::Direct("https://launcher.mojang.com/download/MinecraftInstaller.exe", "MinecraftInstaller.exe"), kind: Kind::Exe("", true),
        detect: &["Minecraft Launcher"], exe: &[r"%ProgramFiles(x86)%\Minecraft Launcher\MinecraftLauncher.exe"], fresh: Fresh::Own, run: "", note: "Откроется установщик" },
    // музыка и видео
    Entry { name: "VLC", cat: Cat::Media, desc: "Плеер, который открывает любое видео и музыку.", kw: "плеер видео фильмы музыка", icon: icon!("vlc"),
        source: Source::Listing("https://get.videolan.org/vlc/last/win64/", "vlc-*-win64.exe"), kind: Kind::Exe("/S", true),
        detect: &["VLC media player"], exe: &[r"%ProgramFiles%\VideoLAN\VLC\vlc.exe"], fresh: Fresh::File(r"%ProgramFiles%\VideoLAN\VLC\"), run: "", note: "" },
    Entry { name: "MPC-HC", cat: Cat::Media, desc: "Лёгкий классический видеоплеер.", kw: "плеер видео media player classic", icon: icon!("mpc"),
        source: Source::GitHub("clsid2/mpc-hc", "MPC-HC.*.x64.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["MPC-HC"], exe: &[r"%ProgramFiles%\MPC-HC\mpc-hc64.exe"], fresh: Fresh::File(r"%ProgramFiles%\MPC-HC\"), run: "", note: "" },
    Entry { name: "Spotify", cat: Cat::Media, desc: "Музыка и подкасты.", kw: "спотифай музыка", icon: icon!("spotify"),
        source: Source::Direct("https://download.scdn.co/SpotifySetup.exe", "SpotifySetup.exe"), kind: Kind::Exe("", false),
        detect: &["Spotify"], exe: &[r"%APPDATA%\Spotify\Spotify.exe"], fresh: Fresh::Own, run: "", note: "Поставится сам" },
    Entry { name: "OBS Studio", cat: Cat::Media, desc: "Запись экрана и стримы.", kw: "запись экрана стрим обс", icon: icon!("obs"),
        source: Source::GitHub("obsproject/obs-studio", "OBS-Studio-*-Windows-x64-Installer.exe"), kind: Kind::Exe("/S", true),
        detect: &["OBS Studio"], exe: &[r"%ProgramFiles%\obs-studio\bin\64bit\obs64.exe"], fresh: Fresh::File(r"%ProgramFiles%\obs-studio\"), run: "", note: "" },
    Entry { name: "Audacity", cat: Cat::Media, desc: "Запись и обработка звука.", kw: "звук аудио редактор запись", icon: icon!("audacity"),
        source: Source::GitHub("audacity/audacity", "audacity-win-*-x86_64.msi"), kind: Kind::Msi,
        detect: &["Audacity"], exe: &[r"%ProgramFiles%\Audacity\Audacity.exe"], fresh: Fresh::File(r"%ProgramFiles%\Audacity\"), run: "", note: "" },
    // работа
    Entry { name: "ONLYOFFICE", cat: Cat::Work, desc: "Документы, таблицы и презентации, совместимые с Word и Excel.", kw: "офис word excel документы таблицы", icon: icon!("onlyoffice"),
        source: Source::GitHub("ONLYOFFICE/DesktopEditors", "DesktopEditors_x64.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["ONLYOFFICE"], exe: &[r"%ProgramFiles%\ONLYOFFICE\DesktopEditors\DesktopEditors.exe"], fresh: Fresh::Tag(r"%ProgramFiles%\ONLYOFFICE\"), run: "", note: "" },
    Entry { name: "Notepad++", cat: Cat::Work, desc: "Удобный текстовый редактор с вкладками и подсветкой.", kw: "блокнот текст редактор notepad", icon: icon!("npp"),
        source: Source::GitHub("notepad-plus-plus/notepad-plus-plus", "npp.*.Installer.x64.exe"), kind: Kind::Exe("/S", true),
        detect: &["Notepad++"], exe: &[r"%ProgramFiles%\Notepad++\notepad++.exe"], fresh: Fresh::File(r"%ProgramFiles%\Notepad++\"), run: "", note: "" },
    Entry { name: "qBittorrent", cat: Cat::Work, desc: "Торрент-клиент без рекламы.", kw: "торрент скачать", icon: icon!("qbittorrent"),
        source: Source::GitHub("qbittorrent/qBittorrent", "qbittorrent_*_x64_setup.exe"), kind: Kind::Exe("/S", true),
        detect: &["qBittorrent"], exe: &[r"%ProgramFiles%\qBittorrent\qbittorrent.exe"], fresh: Fresh::File(r"%ProgramFiles%\qBittorrent\"), run: "", note: "" },
    // разработка
    Entry { name: "Visual Studio Code", cat: Cat::Dev, desc: "Редактор кода с расширениями для любого языка.", kw: "код редактор vscode программирование", icon: icon!("vscode"),
        source: Source::Direct("https://code.visualstudio.com/sha/download?build=stable&os=win32-x64-user", "VSCodeUserSetup.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART /MERGETASKS=!runcode", false),
        detect: &["Microsoft Visual Studio Code"], exe: &[r"%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Git", cat: Cat::Dev, desc: "Контроль версий и Git Bash.", kw: "гит git bash версии", icon: icon!("git"),
        source: Source::GitHub("git-for-windows/git", "Git-*-64-bit.exe"), kind: Kind::Exe("/VERYSILENT /NORESTART", true),
        detect: &["Git"], exe: &[r"%ProgramFiles%\Git\git-bash.exe"], fresh: Fresh::File(r"%ProgramFiles%\Git\"), run: "", note: "" },
    Entry { name: "Visual Studio", cat: Cat::Dev, desc: "Большая среда от Microsoft для C#, C++ и игр. Версия Community, бесплатно.", kw: "вижуал студио студия c# c++ программирование ide майкрософт", icon: icon!("vs"),
        source: Source::Direct("https://aka.ms/vs/18/stable/vs_community.exe", "vs_community.exe"), kind: Kind::Exe("", true),
        detect: &["Visual Studio Community"], exe: &[r"%ProgramFiles%\Microsoft Visual Studio\18\Community\Common7\IDE\devenv.exe"], fresh: Fresh::Own, run: "", note: "Спросит, какие языки нужны" },
    Entry { name: "Node.js", cat: Cat::Dev, desc: "JavaScript вне браузера и менеджер пакетов npm.", kw: "нода node npm javascript джаваскрипт программирование", icon: icon!("node"),
        source: Source::Node, kind: Kind::Msi,
        detect: &["Node.js"], exe: &[r"%ProgramFiles%\nodejs\node.exe"], fresh: Fresh::File(r"%ProgramFiles%\nodejs\"), run: "node --version", note: "" },
    Entry { name: "Python", cat: Cat::Dev, desc: "Язык для скриптов, анализа данных и нейросетей. С pip.", kw: "питон пайтон python pip программирование", icon: icon!("python"),
        source: Source::Page("https://www.python.org/downloads/", "python-*-amd64.exe"), kind: Kind::Exe("/quiet InstallAllUsers=1 PrependPath=1", true),
        detect: &["Python 3"], exe: &[], fresh: Fresh::File(r"%ProgramFiles%\Python3"), run: "python --version", note: "" },
    Entry { name: "GitHub Desktop", cat: Cat::Dev, desc: "Проекты с GitHub без командной строки.", kw: "гитхаб git репозиторий", icon: icon!("github"),
        source: Source::Direct("https://central.github.com/deployments/desktop/desktop/latest/win32", "GitHubDesktopSetup.exe"), kind: Kind::Exe("-s", false),
        detect: &["GitHub Desktop"], exe: &[r"%LOCALAPPDATA%\GitHubDesktop\GitHubDesktop.exe"], fresh: Fresh::Own, run: "", note: "" },
    // установщик закрывает запущенный jetbrains-toolbox.exe: сам он должен называться иначе
    Entry { name: "JetBrains Toolbox", cat: Cat::Dev, desc: "Ставит и обновляет IntelliJ IDEA, PyCharm, Rider и другие среды.", kw: "джетбрейнс idea pycharm rider webstorm clion ide", icon: icon!("jetbrains"),
        source: Source::Direct("https://data.services.jetbrains.com/products/download?code=TBA&platform=windows", "toolbox-setup.exe"), kind: Kind::Exe("/S", false),
        detect: &["JetBrains Toolbox"], exe: &[r"%LOCALAPPDATA%\JetBrains\Toolbox\bin\jetbrains-toolbox.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Android Studio", cat: Cat::Dev, desc: "Приложения для Android: редактор, сборка и эмулятор.", kw: "андроид студио kotlin java приложения", icon: icon!("android"),
        source: Source::Page("https://developer.android.com/studio", "android-studio-*-windows.exe"), kind: Kind::Exe("/S", true),
        detect: &["Android Studio"], exe: &[r"%ProgramFiles%\Android\Android Studio\bin\studio64.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "Unity Hub", cat: Cat::Dev, desc: "Ставит редактор Unity и хранит список игр, которые вы делаете.", kw: "юнити unity игры движок c#", icon: icon!("unity"),
        source: Source::Direct("https://public-cdn.cloud.unity3d.com/hub/prod/UnityHubSetup-x64.exe", "UnityHubSetup.exe"), kind: Kind::Exe("/S", true),
        detect: &["Unity Hub"], exe: &[r"%ProgramFiles%\Unity Hub\Unity Hub.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: ".NET SDK", cat: Cat::Dev, desc: "Сборка и запуск программ на C# и F#.", kw: "дотнет dotnet c# net sdk", icon: icon!("dotnet"),
        source: Source::Direct("https://aka.ms/dotnet/10.0/dotnet-sdk-win-x64.exe", "dotnet-sdk.exe"), kind: Kind::Exe("/install /quiet /norestart", true),
        detect: &["Microsoft .NET SDK"], exe: &[], fresh: Fresh::Text(r"%ProgramFiles%\dotnet\", "https://builds.dotnet.microsoft.com/dotnet/Sdk/10.0/latest.version", "", "\n"), run: "dotnet --version", note: "" },
    Entry { name: "Java", cat: Cat::Dev, desc: "JDK 25 от Eclipse Temurin: запускать и писать программы на Java.", kw: "джава jdk java temurin openjdk", icon: icon!("java"),
        source: Source::Direct("https://api.adoptium.net/v3/installer/latest/25/ga/windows/x64/jdk/hotspot/normal/eclipse", "temurin-jdk.msi"), kind: Kind::Msi,
        detect: &["Eclipse Temurin JDK"], exe: &[], fresh: Fresh::Text(r"%ProgramFiles%\Eclipse Adoptium\jdk-25", "https://api.adoptium.net/v3/assets/latest/25/hotspot?os=windows&architecture=x64&image_type=jdk", "\"release_name\": \"jdk-", "\""), run: "java --version", note: "" },
    Entry { name: "Go", cat: Cat::Dev, desc: "Язык Go для серверов и утилит.", kw: "го голанг golang программирование", icon: icon!("go"),
        source: Source::Page("https://go.dev/dl/", "go*.windows-amd64.msi"), kind: Kind::Msi,
        detect: &["Go Programming Language"], exe: &[r"%ProgramFiles%\Go\bin\go.exe"], fresh: Fresh::File(r"%ProgramFiles%\Go\"), run: "go version", note: "" },
    Entry { name: "Rust", cat: Cat::Dev, desc: "Язык Rust и сборщик Cargo.", kw: "раст rust cargo rustup программирование", icon: icon!("rust"),
        source: Source::Direct("https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe", "rustup-init.exe"), kind: Kind::Exe("-y", false),
        detect: &["Rustup"], exe: &[r"%USERPROFILE%\.cargo\bin\rustc.exe"], fresh: Fresh::Unknown, run: "rustc --version", note: "Нужен Visual Studio с C++" },
    Entry { name: "Postman", cat: Cat::Dev, desc: "Проверка API: запросы, ответы, коллекции.", kw: "постман api rest запросы http", icon: icon!("postman"),
        source: Source::Direct("https://dl.pstmn.io/download/latest/win64", "PostmanSetup.exe"), kind: Kind::Exe("-s", false),
        detect: &["Postman"], exe: &[r"%LOCALAPPDATA%\Postman\Postman.exe"], fresh: Fresh::Own, run: "", note: "" },
    Entry { name: "DBeaver", cat: Cat::Dev, desc: "Базы данных: PostgreSQL, MySQL, SQLite и ещё десятки.", kw: "базы данных sql postgres mysql sqlite", icon: icon!("dbeaver"),
        source: Source::Direct("https://dbeaver.io/files/dbeaver-ce-latest-x86_64-setup.exe", "dbeaver-setup.exe"), kind: Kind::Exe("/S /allusers", true),
        detect: &["DBeaver"], exe: &[r"%ProgramFiles%\DBeaver\dbeaver.exe"], fresh: Fresh::Text(r"%ProgramFiles%\DBeaver\", "https://dbeaver.io/product/version.xml", "<number>", "</number>"), run: "", note: "" },
];

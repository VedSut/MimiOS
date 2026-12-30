//! Образ Windows по шагам: носитель, облегчение, вид и службы, оболочка Mimi, среда установки, упаковка, ISO.

use crate::act::*;
use crate::reg::{self, V};
use crate::say;
use std::path::Path;

const ICONS: &str = r"%SystemRoot%\MimiOS\icons";
const START: &str = r"Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy";
pub const START_FILES: [&str; 4] = ["StartMenuExperienceHost.exe", "StartUI.dll", "AppxManifest.xml", "resources.pri"];
const TASKS: &str = r"HKLM\zSOFT\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache";

pub fn hives(m: &str) -> [(&'static str, String); 3] {
    [("zSYS", format!(r"{m}\Windows\System32\config\SYSTEM")), ("zSOFT", format!(r"{m}\Windows\System32\config\SOFTWARE")), ("zDEF", format!(r"{m}\Users\Default\NTUSER.DAT"))]
}

/// удалить задачи планировщика из реестра образа: записи по Id, потом сам узел
pub fn drop_task(c: &Ctx, path: &str, ids: &[String]) {
    // пустой Id удалил бы все задачи сразу
    for id in ids.iter().filter(|i| !i.is_empty()) {
        for k in ["Tasks", "Plain", "Logon", "Boot", "Maintenance"] { c.del_key(&format!(r"{TASKS}\{k}\{id}")); }
    }
    c.del_key(&format!(r"{TASKS}\Tree\{path}"));
}

fn has_inf(dir: &str) -> bool { tree(dir).iter().any(|f| ends(f, ".inf")) }

/// подключить install.wim, если ещё не подключён
fn mount_main(c: &Ctx, wim: &str, m: &str) -> Res {
    if Path::new(&format!(r"{m}\Windows\explorer.exe")).exists() { return Ok(()); }
    say!(c, "== mount");
    c.mkdir(m)?;
    c.mount(wim, m, &[])
}

/// build\oem целиком: шаги первого входа и всё, что им нужно. Каких файлов там нет, тех и не ждём
fn copy_oem(c: &Ctx, m: &str) -> Res {
    c.copy_tree(&format!(r"{}\build\oem\Setup", src()), &format!(r"{m}\Windows\Setup"))?;
    c.copy_tree(&format!(r"{}\build\oem\MimiOS", src()), &format!(r"{m}\Windows\MimiOS"))
}

fn copy_setup(c: &Ctx, m: &str) -> Res { c.copy(&format!(r"{}\installer\target\release\MimiSetup.exe", src()), &format!(r"{m}\Windows\Setup\MimiOS\MimiSetup.exe")) }

/// из официального ESD достаём носитель, WinPE (Setup) и Windows 10 Pro
pub fn extract(c: &Ctx) -> Res {
    let b = base();
    let esd = format!(r"{b}\downloads\win10_ru_x64.esd");
    let (iso, w) = (format!(r"{b}\iso"), format!(r"{b}\work"));
    c.mkdir(&iso)?;
    c.mkdir(&w)?;
    if !c.exists(&format!(r"{iso}\setup.exe")) {
        say!(c, "== media files (index 1)");
        c.dism(&["/Apply-Image", &format!("/ImageFile:{esd}"), "/Index:1", &format!("/ApplyDir:{iso}")])?;
    }
    for (title, index, name, how) in [("Windows Setup PE (index 3)", 3, "boot_src.wim", "/Bootable"), ("Windows 10 Pro (index 7)", 7, "pro_src.wim", "/CheckIntegrity")] {
        let to = format!(r"{w}\{name}");
        if c.exists(&to) { continue; }
        say!(c, "== {title}");
        c.dism(&["/Export-Image", &format!("/SourceImageFile:{esd}"), &format!("/SourceIndex:{index}"), &format!("/DestinationImageFile:{to}"), "/Compress:max", how])?;
    }
    say!(c, "extract done");
    Ok(())
}

/// облегчение и оформление Windows 10 Pro (install.wim), упаковка в install.esd
pub fn install(c: &Ctx, skip_cleanup: bool, skip_export: bool) -> Res {
    let (b, src) = (base(), src());
    let (m, wim, iso) = (format!(r"{b}\mount"), format!(r"{b}\work\install.wim"), format!(r"{b}\iso"));
    let (m, image) = (m.as_str(), format!("/Image:{b}\\mount"));
    reg::privileges(c.plan)?;
    c.log(&format!(r"{b}\work\02_install.log"))?;
    if !Path::new(&format!(r"{m}\Windows\explorer.exe")).exists() && !Path::new(&wim).exists() { c.copy(&format!(r"{b}\work\pro_src.wim"), &wim)?; }
    mount_main(c, &wim, m)?;

    say!(c, "== provisioned apps");
    let keep = ["Microsoft.WindowsCalculator", "Microsoft.DesktopAppInstaller", "Microsoft.VCLibs.140.00"];
    if c.plan { println!("  дальше удаляются все программы из ответа, кроме {}", keep.join(", ")); }
    for (n, package) in c.dism_list(&[&image, "/Get-ProvisionedAppxPackages"], "DisplayName", "PackageName")? {
        if keep.iter().any(|k| k.eq_ignore_ascii_case(&n)) { continue; }
        say!(c, "  - {n}");
        forgiving(c, &[&image, "/Remove-ProvisionedAppxPackage", &format!("/PackageName:{package}")])?;
    }

    say!(c, "== capabilities");
    let caps = ["App.StepsRecorder", "App.Support.QuickAssist", "Browser.InternetExplorer", "Hello.Face", "Language.Handwriting", "Language.OCR", "Language.Speech", "Language.TextToSpeech",
        "MathRecognizer", "Microsoft.Windows.PowerShell.ISE", "Microsoft.Windows.WordPad", "OneCoreUAP.OneSync", "Print.Fax.Scan", "Print.Management.Console"];
    if c.plan { println!("  дальше удаляются установленные компоненты с именами на {}", caps.join(", ")); }
    for (n, state) in c.dism_list(&[&image, "/Get-Capabilities"], "Capability Identity", "State")? {
        if state != "Installed" || !caps.iter().any(|p| n.starts_with(p)) { continue; }
        say!(c, "  - {n}");
        forgiving(c, &[&image, "/Remove-Capability", &format!("/CapabilityName:{n}")])?;
    }

    say!(c, "== optional features");
    for f in ["WorkFolders-Client", "Printing-XPSServices-Features", "MSRDC-Infrastructure"] {
        c.quiet("dism.exe", &["/English", &image, "/Disable-Feature", &format!("/FeatureName:{f}"), "/NoRestart"])?;
    }
    say!(c, "  + NetFx3 (.NET 3.5 для старых игр)");
    c.dism(&[&image, "/Enable-Feature", "/FeatureName:NetFx3", "/All", "/LimitAccess", &format!(r"/Source:{iso}\sources\sxs")])?;

    say!(c, "== system apps, Edge, OneDrive, Defender files");
    for s in ["Microsoft.MicrosoftEdgeDevToolsClient_8wekyb3d8bbwe", "Microsoft.Windows.PeopleExperienceHost_cw5n1h2txyewy", "Microsoft.Windows.SecHealthUI_cw5n1h2txyewy",
        "Microsoft.XboxGameCallableUI_cw5n1h2txyewy", "ParentalControls_cw5n1h2txyewy", "microsoft.windows.narratorquickstart_8wekyb3d8bbwe", "Microsoft.Windows.CallingShellApp_cw5n1h2txyewy",
        "Microsoft.Windows.SecureAssessmentBrowser_cw5n1h2txyewy", "Microsoft.BioEnrollment_cw5n1h2txyewy"] { c.junk(&format!(r"{m}\Windows\SystemApps\{s}"))?; }
    for p in ["Edge", "EdgeUpdate", "EdgeCore", "EdgeWebView", "Temp"] { c.junk(&format!(r"{m}\Program Files (x86)\Microsoft\{p}"))?; }
    for p in [r"ProgramData\Microsoft\Windows\Start Menu\Programs\Microsoft Edge.lnk", r"Users\Public\Desktop\Microsoft Edge.lnk", r"Windows\System32\OneDriveSetup.exe", r"Windows\SysWOW64\OneDriveSetup.exe",
        r"Program Files\Windows Defender", r"Program Files (x86)\Windows Defender", r"Program Files\Windows Defender Advanced Threat Protection", r"ProgramData\Microsoft\Windows Defender",
        r"Windows\System32\SecurityHealthService.exe", r"Windows\System32\SecurityHealthSystray.exe", r"Windows\System32\SecurityHealthHost.exe", r"Windows\System32\drivers\wd"] { c.junk(&format!(r"{m}\{p}"))?; }

    say!(c, "== registry");
    c.hives(&hives(m), || install_registry(c, m))?;

    say!(c, "== branding");
    let art = format!(r"{src}\art\out");
    for f in tree(&art) {
        let to = format!(r"{m}\{f}");
        let dir = to.rsplit_once('\\').unwrap().0;
        if !c.exists(dir) { c.mkdir(dir)?; }
        c.own(&to)?;
        c.copy(&format!(r"{art}\{f}"), &to)?;
    }
    say!(c, "  wallpapers, lock screen, avatars, OEM logo");

    say!(c, "== setup files");
    copy_oem(c, m)?;
    copy_setup(c, m)?;
    let payload = format!(r"{m}\Windows\Setup\MimiOS\payload");
    c.mkdir(&payload)?;
    c.copy_all(&format!(r"{b}\payload"), |n| ends(n, ".exe"), &payload)?;
    let shell = format!(r"{m}\Users\Default\AppData\Local\Microsoft\Windows\Shell");
    c.mkdir(&shell)?;
    c.copy(&format!(r"{src}\build\LayoutModification.xml"), &format!(r"{shell}\LayoutModification.xml"))?;
    c.dism(&[&image, &format!(r"/Import-DefaultAppAssociations:{src}\build\DefaultAssociations.xml")])?;

    if has_inf(&format!(r"{b}\drivers")) {
        say!(c, "== drivers (build-time)");
        c.dism(&[&image, "/Add-Driver", &format!(r"/Driver:{b}\drivers"), "/Recurse", "/ForceUnsigned"])?;
    }

    if !skip_cleanup {
        say!(c, "== component cleanup (WinSxS)");
        // после отключения компонентов офлайн остаются отложенные операции (0x800f0806), и ResetBase
        // недоступен: тогда обычная очистка, а если и она не идёт, просто пропускаем шаг
        if c.plan { println!("  второй запуск без /ResetBase — только если первый не удался"); }
        let clean = [image.as_str(), "/Cleanup-Image", "/StartComponentCleanup"];
        if c.dism(&[&clean[..], &["/ResetBase"]].concat()).is_err() && c.dism(&clean).is_err() { say!(c, "  cleanup skipped (pending operations)"); }
    }
    say!(c, "== unmount");
    c.unmount(m, "/Commit")?;
    if !skip_export {
        say!(c, "== export install.esd");
        export(c, false)?;
    }
    say!(c, "install image done");
    Ok(())
}

/// отказ DISM удалить одну программу сборку не останавливает, но виден
fn forgiving(c: &Ctx, args: &[&str]) -> Res {
    let n = c.quiet("dism.exe", &[&["/English"], args].concat())?;
    if n != 0 { say!(c, "    не удалено: код {n}"); }
    Ok(())
}

fn install_registry(c: &Ctx, m: &str) -> Res {
    let s = r"HKLM\zSYS\ControlSet001";
    // службы: защитник, обновления, телеметрия, Xbox, поиск-индексатор, Edge
    for svc in ["WinDefend", "WdNisSvc", "WdNisDrv", "WdFilter", "WdBoot", "Sense", "SecurityHealthService", "wscsvc", "SgrmBroker", "SgrmAgent", "wuauserv", "UsoSvc", "WaaSMedicSvc", "DoSvc", "DiagTrack",
        "dmwappushservice", "MapsBroker", "lfsvc", "RetailDemo", "WerSvc", "XblAuthManager", "XblGameSave", "XboxNetApiSvc", "WSearch", "edgeupdate", "edgeupdatem", "MicrosoftEdgeElevationService", "PcaSvc",
        "diagnosticshub.standardcollector.service"] {
        let k = format!(r"{s}\Services\{svc}");
        if c.has(&k) { c.dword(&k, "Start", 4); say!(c, "  svc off: {svc}"); }
    }
    for svc in ["edgeupdate", "edgeupdatem", "MicrosoftEdgeElevationService"] { c.del_key(&format!(r"{s}\Services\{svc}")); }
    let dwords = |root: &str, list: &[(&str, &str, u32)]| for (k, n, v) in list { c.dword(&format!(r"{root}\{k}"), n, *v); };
    dwords(s, &[(r"Control\Power", "HibernateEnabled", 0), (r"Control\Power", "HibernateEnabledDefault", 0), (r"Control\Session Manager\Power", "HiberbootEnabled", 0), (r"Control\FileSystem", "LongPathsEnabled", 1), (r"Control\CrashControl", "DisplayParameters", 1)]);

    let w = r"HKLM\zSOFT";
    let cv = r"HKLM\zSOFT\Microsoft\Windows\CurrentVersion";
    // защитник и SmartScreen
    let p = r"HKLM\zSOFT\Policies\Microsoft";
    dwords(p, &[("Windows Defender", "DisableAntiSpyware", 1), (r"Windows Defender\Real-Time Protection", "DisableRealtimeMonitoring", 1), (r"Windows Defender\Spynet", "SpynetReporting", 0),
        (r"Windows Defender\Spynet", "SubmitSamplesConsent", 2), (r"Windows\System", "EnableSmartScreen", 0)]);
    c.sz(&format!(r"{cv}\Explorer"), "SmartScreenEnabled", "Off");
    c.dword(&format!(r"{p}\Windows Defender Security Center\Notifications"), "DisableNotifications", 1);
    c.del_value(&format!(r"{cv}\Run"), "SecurityHealth");
    dwords(p, &[
        // обновления
        (r"Windows\WindowsUpdate\AU", "NoAutoUpdate", 1), (r"Windows\WindowsUpdate", "DoNotConnectToWindowsUpdateInternetLocations", 1), (r"Windows\WindowsUpdate", "ExcludeWUDriversInQualityUpdate", 1)]);
    c.dword(&format!(r"{cv}\DriverSearching"), "SearchOrderConfig", 0);
    // телеметрия, реклама, подсказки
    dwords(p, &[(r"Windows\DataCollection", "AllowTelemetry", 0), (r"Windows\DataCollection", "DoNotShowFeedbackNotifications", 1), (r"Windows\CloudContent", "DisableWindowsConsumerFeatures", 1),
        (r"Windows\CloudContent", "DisableSoftLanding", 1), (r"Windows\CloudContent", "DisableCloudOptimizedContent", 1), (r"Windows\AdvertisingInfo", "DisabledByGroupPolicy", 1),
        (r"Windows\System", "EnableActivityFeed", 0), (r"Windows\System", "PublishUserActivities", 0), (r"Windows\System", "UploadUserActivities", 0), (r"Windows\Windows Search", "AllowCortana", 0),
        (r"Windows\Windows Search", "DisableWebSearch", 1), (r"Windows\Windows Search", "ConnectedSearchUseWeb", 0), (r"Windows\Windows Feeds", "EnableFeeds", 0), (r"Windows\Windows Error Reporting", "Disabled", 1),
        (r"Windows\GameDVR", "AllowGameDVR", 0), (r"Windows\OneDrive", "DisableFileSyncNGSC", 1), (r"MicrosoftEdge\Main", "AllowPrelaunch", 0)]);
    c.dword(&format!(r"{w}\Microsoft\EdgeUpdate"), "DoNotUpdateToEdgeWithChromium", 1);
    dwords(cv, &[("ReserveManager", "ShippedWithReserves", 0), (r"Policies\Explorer", "UseDefaultTile", 1), (r"Policies\Explorer", "HideSCAMeetNow", 1)]);
    for u in ["Microsoft Edge", "Microsoft Edge Update", "Microsoft EdgeWebView"] {
        for r in ["Microsoft", r"WOW6432Node\Microsoft"] { c.del_key(&format!(r"{w}\{r}\Windows\CurrentVersion\Uninstall\{u}")); }
    }
    // «Объёмные объекты» в «Этот компьютер»
    for r in ["Microsoft", r"WOW6432Node\Microsoft"] { c.del_key(&format!(r"{w}\{r}\Windows\CurrentVersion\Explorer\MyComputer\NameSpace\{{0DB7E03F-FC29-4DC6-9020-FF41B59E513A}}")); }
    // сведения о системе
    let oem = format!(r"{cv}\OEMInformation");
    for (n, v) in [("Manufacturer", "MimiOS"), ("Model", "MimiOS 10 Lite (Windows 10 Pro 22H2)"), ("Logo", r"C:\Windows\System32\oobe\info\mimios.bmp"), ("SupportHours", "Mimi всегда рядом")] { c.sz(&oem, n, v); }
    c.sz(&format!(r"{w}\Microsoft\Windows NT\CurrentVersion"), "RegisteredOrganization", "MimiOS");
    // классический просмотрщик фотографий
    for e in [".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".bmp", ".dib", ".gif", ".ico", ".tif", ".tiff", ".wdp"] {
        c.sz(&format!(r"{w}\Microsoft\Windows Photo Viewer\Capabilities\FileAssociations"), e, "PhotoViewer.FileAssoc.Tiff");
    }

    // планировщик: телеметрия, обновления, защитник, Edge
    for t in [r"Microsoft\Windows\Application Experience", r"Microsoft\Windows\Customer Experience Improvement Program", r"Microsoft\Windows\Autochk\Proxy",
        r"Microsoft\Windows\DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector", r"Microsoft\Windows\Feedback", r"Microsoft\Windows\Windows Error Reporting", r"Microsoft\Windows\UpdateOrchestrator",
        r"Microsoft\Windows\WindowsUpdate", r"Microsoft\Windows\WaaSMedic", r"Microsoft\Windows\Windows Defender", r"Microsoft\Windows\CloudExperienceHost", r"Microsoft\Windows\Maps",
        r"Microsoft\Windows\XblGameSave", r"Microsoft\Windows\InstallService", r"Microsoft\Windows\Flighting", r"Microsoft\Windows\PI", "MicrosoftEdgeUpdateTaskMachineCore", "MicrosoftEdgeUpdateTaskMachineUA"] {
        let node = format!(r"{TASKS}\Tree\{t}");
        if c.has(&node) {
            let mut ids = Vec::new();
            if c.plan { ids.push(format!("<Id {}>", name(t))); } else {
                // Id в реестре хранится с завершающим нулём
                reg::walk(&node, &mut |_, n, v| if n.eq_ignore_ascii_case("Id") { ids.push(v.split_once(':').unwrap().1.trim_matches(['\0', ' ']).to_string()); }).map_err(|e| format!("{node}: {e}"))?;
            }
            drop_task(c, t, &ids);
            say!(c, "  task: {t}");
        }
        c.junk(&format!(r"{m}\Windows\System32\Tasks\{t}"))?;
    }

    // профиль по умолчанию: тёмная тема, акцент Mimi, без рекламы и мусора на панели
    let d = r"HKLM\zDEF";
    let dcv = r"HKLM\zDEF\Software\Microsoft\Windows\CurrentVersion";
    for v in ["ContentDeliveryAllowed", "FeatureManagementEnabled", "OemPreInstalledAppsEnabled", "PreInstalledAppsEnabled", "PreInstalledAppsEverEnabled", "SilentInstalledAppsEnabled", "SoftLandingEnabled",
        "SystemPaneSuggestionsEnabled", "RotatingLockScreenEnabled", "RotatingLockScreenOverlayEnabled", "SubscribedContentEnabled", "SubscribedContent-310093Enabled", "SubscribedContent-338387Enabled",
        "SubscribedContent-338388Enabled", "SubscribedContent-338389Enabled", "SubscribedContent-338393Enabled", "SubscribedContent-353694Enabled", "SubscribedContent-353696Enabled", "SubscribedContent-353698Enabled"] {
        c.dword(&format!(r"{dcv}\ContentDeliveryManager"), v, 0);
    }
    c.del_value(&format!(r"{dcv}\Run"), "OneDriveSetup");
    dwords(dcv, &[(r"Themes\Personalize", "AppsUseLightTheme", 0), (r"Themes\Personalize", "SystemUsesLightTheme", 0), (r"Themes\Personalize", "EnableTransparency", 1), (r"Themes\Personalize", "ColorPrevalence", 0)]);
    // акцент: розовый Mimi (#E86A92) и оттенки
    let acc = format!(r"{dcv}\Explorer\Accent");
    c.set(&acc, "AccentPalette", V::Bin(crate::unhex("FFB9D100FF9BBE00F47CA600E86A9200C24E76009C3A5C006E27410088179800")));
    for (n, v) in [("AccentColorMenu", 0xFF926AE8), ("StartColorMenu", 0xFF764EC2)] { c.dword(&acc, n, v); }
    dwords(d, &[(r"Software\Microsoft\Windows\DWM", "AccentColor", 0xFF926AE8), (r"Software\Microsoft\Windows\DWM", "ColorizationColor", 0xC4E86A92), (r"Software\Microsoft\Windows\DWM", "ColorizationAfterglow", 0xC4E86A92),
        (r"Software\Microsoft\Windows\DWM", "ColorPrevalence", 0)]);
    for (k, n, v) in [("Desktop", "AutoColorization", "0"), ("Desktop", "Wallpaper", r"C:\Windows\Web\Wallpaper\Windows\img0.jpg"), ("Desktop", "WallpaperStyle", "10"), ("Desktop", "MenuShowDelay", "100"),
        // мышь без акселерации (для игр), залипание клавиш не спрашивает
        ("Mouse", "MouseSpeed", "0"), ("Mouse", "MouseThreshold1", "0"), ("Mouse", "MouseThreshold2", "0"), (r"Accessibility\StickyKeys", "Flags", "506")] { c.sz(&format!(r"{d}\Control Panel\{k}"), n, v); }
    dwords(dcv, &[(r"Explorer\Advanced", "HideFileExt", 0), (r"Explorer\Advanced", "LaunchTo", 1), (r"Explorer\Advanced", "ShowTaskViewButton", 0), (r"Explorer\Advanced", "ShowCortanaButton", 0),
        (r"Explorer\Advanced", "Start_TrackDocs", 0), (r"Explorer\Advanced\People", "PeopleBand", 0), ("Search", "SearchboxTaskbarMode", 1), ("Search", "BingSearchEnabled", 0), ("Search", "CortanaConsent", 0),
        ("Feeds", "ShellFeedsTaskbarViewMode", 2)]);
    c.dword(&format!(r"{d}\Software\Policies\Microsoft\Windows\Explorer"), "DisableSearchBoxSuggestions", 1);
    c.dword(&format!(r"{dcv}\Explorer\Serialize"), "StartupDelayInMSec", 0);
    dwords(d, &[(r"System\GameConfigStore", "GameDVR_Enabled", 0), (r"Software\Microsoft\GameBar", "AutoGameModeEnabled", 1), (r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", 0)]);
    dwords(dcv, &[("AdvertisingInfo", "Enabled", 0), ("Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 0), ("UserProfileEngagement", "ScoobeSystemSettingEnabled", 0)]);
    Ok(())
}

/// Этап 1: ~30 процессов в простое, своя тема окон (светлая и тёмная), свои значки.
/// Работает поверх уже обработанного work\install.wim (результат install)
pub fn stage1(c: &Ctx, no_commit: bool) -> Res {
    let (b, src) = (base(), src());
    let m = format!(r"{b}\mount");
    let (w, mi, themes) = (format!(r"{m}\Windows"), format!(r"{m}\Windows\MimiOS"), format!(r"{m}\Windows\Resources\Themes"));
    reg::privileges(c.plan)?;
    c.log(&format!(r"{b}\work\05_stage1.log"))?;
    mount_main(c, &format!(r"{b}\work\install.wim"), &m)?;
    for d in [format!(r"{mi}\icons"), format!(r"{themes}\MimiOS\ru-RU"), format!(r"{themes}\MimiOS\en-US")] { c.mkdir(&d)?; }

    say!(c, "== files: window theme, SecureUxTheme, icons");
    c.copy_all(&format!(r"{src}\theme\out\MimiOS"), |n| ends(n, ".msstyles"), &format!(r"{themes}\MimiOS"))?;
    for lang in ["ru-RU", "en-US"] {
        let mui = format!(r"{themes}\aero\{lang}\aero.msstyles.mui");
        if c.exists(&mui) { for v in ["mimios_light", "mimios_dark"] { c.copy(&mui, &format!(r"{themes}\MimiOS\{lang}\{v}.msstyles.mui"))?; } }
    }
    for (from, to) in [("System64", "System32"), ("System", "SysWOW64")] {
        c.own(&format!(r"{w}\{to}\SecureUxTheme4.dll"))?;
        for f in ["SecureUxTheme4.dll", "ThemeUiProxy.dll"] { c.copy(&format!(r"{b}\downloads\tools\sut_x\{from}\{f}"), &format!(r"{w}\{to}\{f}"))?; }
    }
    c.copy_all(&format!(r"{src}\art\icons"), |n| ends(n, ".ico"), &format!(r"{mi}\icons"))?;
    copy_oem(c, &m)?;
    copy_setup(c, &m)?;

    // .theme: светлая (фиолетовый акцент) и тёмная (розовый акцент), обои те же
    for (n, f, mode, col) in [("MimiOS Light", "mimios_light", "Light", "0XC45C54E6"), ("MimiOS Dark", "mimios_dark", "Dark", "0XC4E86A92")] {
        c.write(&format!(r"{themes}\{f}.theme"), &format!(r"[Theme]
DisplayName={n}

[Control Panel\Desktop]
Wallpaper=%SystemRoot%\Web\Wallpaper\Windows\img0.jpg
WallpaperStyle=10
TileWallpaper=0

[VisualStyles]
Path=%SystemRoot%\resources\Themes\MimiOS\{f}.msstyles
ColorStyle=NormalColor
Size=NormalSize
AutoColorization=0
ColorizationColor={col}
SystemMode={mode}
AppMode={mode}

[MasterThemeSelector]
MTSM=RJSPBS"), Enc::Utf16)?;
    }

    say!(c, "== registry");
    c.hives(&hives(&m), || stage1_registry(c, &mi))?;

    // значки известных папок в профиле по умолчанию (desktop.ini)
    say!(c, "== default profile folder icons");
    for (f, icon) in [("Documents", "folder_documents"), ("Downloads", "folder_downloads"), ("Music", "folder_music"), ("Pictures", "folder_pictures"), ("Videos", "folder_videos"), ("Desktop", "folder_desktop"),
        ("Favorites", "folder_favorite")] {
        let ini = format!(r"{m}\Users\Default\{f}\desktop.ini");
        if !c.exists(&ini) { continue; }
        c.quiet("attrib.exe", &["-s", "-h", "-r", &ini])?;
        let line = format!(r"IconResource={ICONS}\{icon}.ico,0");
        if c.plan { println!("  write  {ini}   (строка {line} после [.ShellClassInfo])"); } else {
            let raw = std::fs::read(&ini).map_err(|e| format!("{ini}: {e}"))?;
            match folder_icon(&String::from_utf16_lossy(&raw.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect::<Vec<_>>()), &line) {
                Some(t) => c.write(&ini, &t, Enc::Utf16)?,
                None => say!(c, r"  no [.ShellClassInfo] in {f}\desktop.ini"),
            }
        }
        c.quiet("attrib.exe", &["+s", "+h", &ini])?;
    }

    // поиск Windows (SearchApp.exe) не нужен: есть свой поиск Mimi
    say!(c, "== remove SearchApp");
    for app in ["Microsoft.Windows.Search_cw5n1h2txyewy", "Microsoft.Windows.Cortana_cw5n1h2txyewy"] { c.junk(&format!(r"{w}\SystemApps\{app}"))?; }

    if !no_commit {
        say!(c, "== unmount (commit)");
        c.unmount(&m, "/Commit")?;
    }
    say!(c, "stage 1 done");
    Ok(())
}

/// desktop.ini с нашим значком папки вместо прежнего
fn folder_icon(t: &str, line: &str) -> Option<String> {
    let mut v: Vec<&str> = t.trim_start_matches('\u{feff}').lines().filter(|l| !starts(l, "IconResource=")).collect();
    let i = v.iter().position(|l| *l == "[.ShellClassInfo]")?;
    v.insert(i + 1, line);
    Some(v.join("\n"))
}

fn stage1_registry(c: &Ctx, mi: &str) -> Res {
    let (s, sw, d) = (r"HKLM\zSYS\ControlSet001", r"HKLM\zSOFT", r"HKLM\zDEF");
    let dcv = r"HKLM\zDEF\Software\Microsoft\Windows\CurrentVersion";
    let icon = |key: String, name: &str, i: &str| c.exp(&key, name, &format!(r"{ICONS}\{i}.ico,0"));

    // svchost: все службы группы в одном процессе, как в Atlas (иначе при >3,5 ГБ ОЗУ каждая отдельно)
    c.dword(&format!(r"{s}\Control"), "SvcHostSplitThresholdInKB", 0xFFFFFFFF);

    // службы. Исходные значения Start пишутся в services_default.txt, чтобы Mimi Settings могла вернуть
    let off = [
        // печать и сканеры
        "Spooler", "PrintNotify", "PrintWorkflowUserSvc", "Fax", "StiSvc",
        // WpnService и WpnUserService не трогаем: без платформы уведомлений NVIDIA App не запускает свою фоновую часть
        // диагностика, отчёты, телеметрия
        "DPS", "WdiServiceHost", "WdiSystemHost", "diagsvc", "WerSvc", "wercplsupport", "TroubleshootingSvc", "dmwappushservice", "TrkWks", "DusmSvc",
        // синхронизация, контакты, сообщения, буфер обмена между устройствами
        "CDPSvc", "CDPUserSvc", "OneSyncSvc", "PimIndexMaintenanceSvc", "UnistoreSvc", "UserDataSvc", "MessagingService", "cbdhsvc", "CaptureService", "BcastDVRUserService", "P9RdrService", "AarSvc",
        "CredentialEnrollmentManagerUserSvc", "PenService",
        // карты, геолокация, датчики, телефон, платежи, демо
        "lfsvc", "MapsBroker", "SensorService", "SensrSvc", "SensorDataService", "PhoneSvc", "TapiSrv", "SEMgrSvc", "RetailDemo", "wisvc", "WalletService", "SmsRouter", "WpcMonSvc", "icssvc",
        // сеть: обнаружение, UPnP, IPv6-туннели, удалённый рабочий стол, общий доступ
        "SSDPSRV", "upnphost", "FDResPub", "fdPHost", "lmhosts", "iphlpsvc", "SharedAccess", "NcdAutoSetup", "lltdsvc", "TermService", "SessionEnv", "UmRdpService", "RemoteRegistry", "PolicyAgent", "LanmanServer",
        "AJRouter", "ALG", "NetTcpPortSharing", "WinRM", "p2psvc", "p2pimsvc", "PNRPsvc", "PNRPAutoReg",
        // Hyper-V гостевые службы, смарт-карты, биометрия, Windows Hello, офлайн-файлы
        "HvHost", "vmickvpexchange", "vmicguestinterface", "vmicshutdown", "vmicheartbeat", "vmicvmsession", "vmicrdv", "vmictimesync", "vmicvss", "SCardSvr", "ScDeviceEnum", "SCPolicySvc", "CertPropSvc",
        "WbioSrvc", "NgcSvc", "NgcCtnrSvc", "CscService", "wlidsvc", "SgrmBroker",
        // прочее: SysMain (предзагрузка), автозапуск носителей, магазин, смешанная реальность, корп. функции
        "SysMain", "ShellHWDetection", "InstallService", "PushToInstall", "DisplayEnhancementService", "MixedRealityOpenXRSvc", "spectrum", "perceptionsimulation", "SharedRealitySvc", "NaturalAuthentication",
        "wcncsvc", "WFDSConMgrSvc", "embeddedmode", "EntAppSvc", "DmEnrollmentSvc", "DialogBlockingService", "uhssvc", "WMPNetworkSvc", "AppVClient", "UevAgentService", "WarpJITSvc", "tzautoupdate", "MsKeyboardFilter",
        // сенсорная клавиатура и панель эмодзи (TextInputHost). RmSvc не трогаем: без неё
        // не работают переключатели Wi-Fi, Bluetooth и режима полёта в быстрых настройках, а сама она запускается по требованию
        "TabletInputService"];
    // то же, что отключает install: в прежних образах защищённые ключи там молча не записывались
    let off02 = ["WinDefend", "WdNisSvc", "WdNisDrv", "WdFilter", "WdBoot", "Sense", "SecurityHealthService", "wscsvc", "SgrmAgent", "wuauserv", "UsoSvc", "WaaSMedicSvc", "DoSvc", "DiagTrack", "XblAuthManager",
        "XblGameSave", "XboxNetApiSvc", "WSearch", "edgeupdate", "edgeupdatem", "MicrosoftEdgeElevationService", "PcaSvc", "diagnosticshub.standardcollector.service"];
    let key = |svc: &str| format!(r"{s}\Services\{svc}");
    let mut was = Vec::new();
    for svc in off.iter().filter(|x| c.has(&key(x))) {
        let old = if c.plan { None } else { reg::get_dword(&key(svc), "Start") };
        was.push(format!("{svc}={}", old.map_or(String::new(), |n| n.to_string())));
        c.dword(&key(svc), "Start", 4);
    }
    for svc in off02.iter().filter(|x| c.has(&key(x))) { c.dword(&key(svc), "Start", 4); }
    // проверка: что осталось не выключенным
    if !c.plan {
        let left: Vec<&str> = off.iter().chain(&off02).copied().filter(|x| c.has(&key(x)) && reg::get_dword(&key(x), "Start") != Some(4)).collect();
        say!(c, "  still on: {}", left.join(", "));
    }

    // синхронизация настроек (SettingSyncHost) и вопрос «Разрешить обнаружение в сети?»
    c.dword(&format!(r"{sw}\Policies\Microsoft\Windows\SettingSync"), "DisableSettingSync", 2);
    c.dword(&format!(r"{sw}\Policies\Microsoft\Windows\SettingSync"), "DisableSettingSyncUserOverride", 1);
    c.sz(&format!(r"{s}\Control\Network\NewNetworkWindowOff"), "", "");
    // при повторном запуске службы уже выключены: исходный список не перезаписываем
    let list = format!(r"{mi}\services_default.txt");
    if !Path::new(&list).exists() { c.write(&list, &was.join("\n"), Enc::Utf8)?; }
    say!(c, "  services off: {}", was.len());

    for (k, n, v) in [
        // уведомления, центр уведомлений, фоновые приложения
        (r"zDEF\Software\Policies\Microsoft\Windows\Explorer", "DisableNotificationCenter", 1), (r"zDEF\Software\Microsoft\Windows\CurrentVersion\PushNotifications", "ToastEnabled", 0),
        (r"zSOFT\Policies\Microsoft\Windows\AppPrivacy", "LetAppsRunInBackground", 2), (r"zDEF\Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications", "GlobalUserDisabled", 1),
        (r"zDEF\Software\Microsoft\Windows\CurrentVersion\Search", "BackgroundAppGlobalToggle", 0),
        // поиск: без Bing, без Кортаны, без значка на панели
        (r"zSOFT\Policies\Microsoft\Windows\Windows Search", "AllowCortana", 0), (r"zSOFT\Policies\Microsoft\Windows\Windows Search", "DisableWebSearch", 1),
        (r"zDEF\Software\Microsoft\Windows\CurrentVersion\Search", "SearchboxTaskbarMode", 0), (r"zDEF\Software\Microsoft\Windows\CurrentVersion\Search", "BingSearchEnabled", 0),
        // без кнопки «Люди», представления задач и «Новостей»
        (r"zDEF\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "ShowTaskViewButton", 0), (r"zDEF\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\People", "PeopleBand", 0)] {
        c.dword(&format!(r"HKLM\{k}"), n, v);
    }

    // SecureUxTheme: winlogon подгружает хук, и система принимает несертифицированную тему
    let ifeo = format!(r"{sw}\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\winlogon.exe");
    c.sz(&ifeo, "VerifierDlls", "SecureUxTheme4.dll");
    c.dword(&ifeo, "GlobalFlag", 0x100);

    // тема по умолчанию для новых профилей: MimiOS Dark
    let tm = format!(r"{dcv}\ThemeManager");
    c.exp(&tm, "DllName", r"%SystemRoot%\resources\Themes\MimiOS\mimios_dark.msstyles");
    for (n, v) in [("ColorName", "NormalColor"), ("SizeName", "NormalSize"), ("ThemeActive", "1")] { c.sz(&tm, n, v); }
    c.exp(&format!(r"{dcv}\Themes"), "CurrentTheme", r"%SystemRoot%\resources\Themes\mimios_dark.theme");
    c.exp(&format!(r"{sw}\Microsoft\Windows\CurrentVersion\Themes"), "InstallTheme", r"%SystemRoot%\resources\Themes\mimios_dark.theme");
    c.dword(&format!(r"{dcv}\Themes\Personalize"), "ColorPrevalence", 1);
    c.dword(&format!(r"{d}\Software\Microsoft\Windows\DWM"), "ColorPrevalence", 1);

    // значки
    let ex = format!(r"{sw}\Microsoft\Windows\CurrentVersion\Explorer");
    for (n, i) in [("3", "folder"), ("4", "folder"), ("0", "file"), ("1", "file"), ("2", "file"), ("7", "drive_usb"), ("8", "drive"), ("9", "drive_net"), ("10", "drive_net"), ("11", "drive_disc"), ("12", "drive_disc"),
        ("15", "this_pc"), ("17", "network"), ("31", "recycle_empty"), ("32", "recycle_full")] { icon(format!(r"{ex}\Shell Icons"), n, i); }
    icon(format!(r"{ex}\DriveIcons\C\DefaultIcon"), "", "drive_system");
    // «Этот компьютер», корзина, сеть, папка пользователя и известные папки (через классы текущего пользователя)
    // пользовательские классы живут в UsrClass.dat, а не в NTUSER.DAT: пишем в системные классы
    let cls = format!(r"{sw}\Classes\CLSID");
    let map = [("{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "this_pc"), ("{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}", "network"), ("{59031a47-3f72-44a7-89c5-5595fe6b30ee}", "folder_user"),
        ("{d3162b92-9365-467a-956b-92703aca08af}", "folder_documents"), ("{088e3905-0323-4b02-9826-5d99428e115f}", "folder_downloads"), ("{3dfdf296-dbec-4fb4-81d1-6a3438bcf4de}", "folder_music"),
        ("{24ad3ad4-a569-4530-98e1-ab02f9417aa8}", "folder_pictures"), ("{f86fa3ab-70d2-4fc7-9c99-fcbf05467f3a}", "folder_videos"), ("{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}", "folder_desktop"),
        ("{679f85cb-0220-4080-b29b-5540cc05aab6}", "folder_favorite")];
    for (g, i) in map { icon(format!(r"{cls}\{g}\DefaultIcon"), "", i); }
    // известные папки профиля: Windows создаёт их по FolderDescriptions и берёт значок оттуда
    for (g, i) in [("{374DE290-123F-4565-9164-39C4925E467B}", "folder_downloads"), ("{7d83ee9b-2244-4e70-b1f5-5393042af1e4}", "folder_downloads"), ("{FDD39AD0-238F-46AF-ADB4-6C85480369C7}", "folder_documents"),
        ("{f42ee2d3-909f-4907-8871-4c22fc0bf756}", "folder_documents"), ("{33E28130-4E1E-4676-835A-98395C3BC3BB}", "folder_pictures"), ("{0ddd015d-b06c-45d5-8c4c-f59713854639}", "folder_pictures"),
        ("{4BD8D571-6D19-48D3-BE97-422220080E43}", "folder_music"), ("{a0c69a99-21c8-4671-8703-7934162fcf1d}", "folder_music"), ("{18989B1D-99B5-455B-841C-AB7C74E4DDFC}", "folder_videos"),
        ("{35286a68-3c57-41a1-bbb1-0eae73d76c95}", "folder_videos"), ("{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}", "folder_desktop"), ("{754AC886-DF64-4CBA-86B5-F7FBF4FBCEF5}", "folder_desktop"),
        ("{5E6C858F-0E22-4760-9AFE-EA3317B67173}", "folder_user")] {
        let k = format!(r"{ex}\FolderDescriptions\{g}");
        if c.has(&k) { icon(k, "Icon", i); }
    }
    // картинки открывает «Просмотр фотографий»: значок берётся с его ProgId
    for pv in ["Tiff", "Png", "Jpeg", "Gif", "Bitmap"] { icon(format!(r"{sw}\Classes\PhotoViewer.FileAssoc.{pv}\DefaultIcon"), "", "file_image"); }
    // значки рабочего стола читаются ещё и из Explorer\CLSID профиля
    let dcl = format!(r"{dcv}\Explorer\CLSID");
    for (g, i) in &map[..3] { icon(format!(r"{dcl}\{g}\DefaultIcon"), "", i); }
    for r in [&cls, &dcl] {
        for (n, i) in [("", "recycle_empty"), ("Empty", "recycle_empty"), ("Full", "recycle_full")] { icon(format!(r"{r}\{{645FF040-5081-101B-9F08-00AA002F954E}}\DefaultIcon"), n, i); }
    }

    // типы файлов: значок ставится на ProgId, который сейчас связан с расширением
    let mut n = 0;
    for (i, list) in [("file_text", "txt log ini md cfg csv"), ("file_image", "png jpg jpeg gif bmp webp tif tiff"), ("file_audio", "mp3 wav flac ogg m4a aac wma opus"), ("file_video", "mp4 mkv avi mov webm wmv m4v"),
        ("file_archive", "zip 7z rar tar gz xz cab"), ("file_code", "json xml yml yaml py js ts css c cpp h rs ps1 bat cmd reg")] {
        for ext in list.split(' ') {
            let k = format!(r"{sw}\Classes\.{ext}");
            let prog = if c.plan { Some(format!("<тип .{ext}>")) } else { reg::get_sz(&k, "") }.unwrap_or_else(|| {
                // у расширения нет обработчика: свой ProgId только со значком (открытие спросит программу)
                let p = format!("MimiOS.{i}");
                c.sz(&k, "", &p);
                p
            });
            icon(format!(r"{sw}\Classes\{prog}\DefaultIcon"), "", i);
            n += 1;
        }
    }
    say!(c, "  file types: {n}");
    Ok(())
}

/// Этапы 2–5: оболочка Mimi (док, Пуск, поиск, питомец), Mimi Files, Mimi Settings, Mimi Monitor,
/// голосовые звуки системы, экран блокировки. Работает поверх work\install.wim после stage1
pub fn shell(c: &Ctx, no_commit: bool) -> Res {
    let (b, src) = (base(), src());
    let m = format!(r"{b}\mount");
    let (w, mi) = (format!(r"{m}\Windows"), format!(r"{m}\Windows\MimiOS"));
    reg::privileges(c.plan)?;
    c.log(&format!(r"{b}\work\07_shell.log"))?;
    mount_main(c, &format!(r"{b}\work\install.wim"), &m)?;

    say!(c, "== files");
    // OneDrive удалён, а его ярлык для новых пользователей оставался в Пуске
    c.remove(&format!(r"{m}\Users\Default\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\OneDrive.lnk"))?;
    // первый вход (выбор программ и оформления из установщика) выполняет MimiSetup внутри системы
    copy_setup(c, &m)?;
    copy_oem(c, &m)?;
    let sounds = copy_mimi(c, &format!(r"{src}\apps\mimi\target\release\Mimi.exe"), &w)?;
    say!(c, "  sounds: {sounds}");

    // StartMenuExperienceHost обязателен: без него explorer на любое дошедшее до него нажатие Win показывает
    // «Критическая ошибка: меню "Пуск" не работает». Нет в образе — берём из исходного вместе с правами.
    if !c.exists(&format!(r"{m}\{START}\StartMenuExperienceHost.exe")) {
        say!(c, "== start menu host");
        let r = format!(r"{b}\srcmount");
        c.mkdir(&r)?;
        c.mount(&format!(r"{b}\work\pro_src.wim"), &r, &["/ReadOnly"])?;
        let done = (|| {
            let to = format!(r"{m}\{START}");
            let n = c.quiet("robocopy.exe", &[&format!(r"{r}\{START}"), &to, "/E", "/COPYALL", "/B", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH"])?;
            if n >= 8 { return Err(format!("robocopy startmenu -> {n}")); }
            c.quiet("icacls.exe", &[&to, "/setowner", r"NT SERVICE\TrustedInstaller", "/T", "/C", "/Q"]).map(|_| ())
        })();
        let off = c.unmount(&r, "/Discard");
        done.and(off)?;
    }
    for f in START_FILES {
        if !c.exists(&format!(r"{m}\{START}\{f}")) { return Err(format!(r"в образе нет {START}\{f}: без него «Пуск» показывает ошибку")); }
    }

    say!(c, "== registry");
    c.hives(&hives(&m), || shell_registry(c, &mi))?;

    // LockApp рисует часы поверх экрана Mimi на обычном рабочем столе. Имя «.off» понимает и Mimi Settings:
    // выключение «Экраны входа и блокировки от Mimi» возвращает папку на место
    say!(c, "== lock app");
    let la = format!(r"{w}\SystemApps\Microsoft.LockApp_cw5n1h2txyewy");
    if c.exists(&la) { c.own(&la)?; c.rename(&la, &format!("{la}.off"))?; }

    if !no_commit {
        say!(c, "== unmount (commit)");
        c.unmount(&m, "/Commit")?;
    }
    say!(c, "stage 2-5 done");
    Ok(())
}

/// файлы Mimi в папку Windows: одни и те же для образа (shell) и пакета обновления (update)
pub fn copy_mimi(c: &Ctx, exe: &str, w: &str) -> Res<usize> {
    let src = src();
    let mi = format!(r"{w}\MimiOS");
    for d in [format!(r"{mi}\sounds"), format!(r"{mi}\conpty"), format!(r"{w}\Web\Screen"), format!(r"{w}\Cursors\MimiOS")] { c.mkdir(&d)?; }
    c.copy(exe, &format!(r"{mi}\Mimi.exe"))?;
    let sounds = c.copy_all(&format!(r"{src}\apps\mimi\sounds"), |n| ends(n, ".wav"), &format!(r"{mi}\sounds"))?;
    // консоль для Mimi Terminal: встроенная в Windows 10 не передаёт программам колесо мыши
    c.copy_all(&format!(r"{src}\apps\mimi\assets\conpty"), |_| true, &format!(r"{mi}\conpty"))?;
    // экран блокировки и фон экрана приветствия (служба MimiGreet, apps\mimi\src\greet.rs)
    for f in ["mimios_lock.jpg", "mimios_welcome.png"] { c.copy(&format!(r"{src}\art\out\Windows\Web\Screen\{f}"), &format!(r"{w}\Web\Screen\{f}"))?; }
    // курсоры-лапки (art\make_cursors.py)
    c.copy_all(&format!(r"{src}\art\out\Windows\Cursors\MimiOS"), |_| true, &format!(r"{w}\Cursors\MimiOS"))?;
    Ok(sounds)
}

fn shell_registry(c: &Ctx, mi: &str) -> Res {
    let (sw, d) = (r"HKLM\zSOFT", r"HKLM\zDEF");
    let (cv, dcv) = (r"HKLM\zSOFT\Microsoft\Windows\CurrentVersion", r"HKLM\zDEF\Software\Microsoft\Windows\CurrentVersion");
    let exe = r"C:\Windows\MimiOS\Mimi.exe";
    let exe_e = r"%SystemRoot%\MimiOS\Mimi.exe";

    // оболочка при входе каждого пользователя
    // эти три значения без кавычек: такими они и были во всех образах (PowerShell терял кавычки при вызове reg.exe), в пути нет пробелов
    c.exp(&format!(r"{cv}\Run"), "MimiShell", &format!("{exe_e} --shell"));
    // без задержки запуска программ автозагрузки
    c.dword(&format!(r"{dcv}\Explorer\Serialize"), "StartupDelayInMSec", 0);
    // диспетчер задач (Ctrl+Shift+Esc, Ctrl+Alt+Del) -> Mimi Monitor
    c.sz(&format!(r"{sw}\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe"), "Debugger", &format!("{exe} --monitor"));

    // папки и диски открываются в Mimi Files
    let cl = format!(r"{sw}\Classes");
    let open = format!("\"{exe}\" --files \"%1\"");
    for x in ["Directory", "Drive"] {
        let k = format!(r"{cl}\{x}\shell");
        c.sz(&k, "", "mimifiles");
        c.sz(&format!(r"{k}\mimifiles"), "", "Открыть в Mimi Files");
        c.sz(&format!(r"{k}\mimifiles"), "Icon", exe);
        c.sz(&format!(r"{k}\mimifiles\command"), "", &open);
        // явный глагол «open» (ShellExecute из программ) тоже ведёт в Mimi Files
        c.sz(&format!(r"{k}\open\command"), "", &open);
    }
    // «Этот компьютер», «Корзина», папка пользователя на рабочем столе; explorer.exe без параметров и Win+E
    for (id, what) in [("{20D04FE0-3AEA-1069-A2D8-08002B30309D}", ""), ("{645FF040-5081-101B-9F08-00AA002F954E}", " ::{645FF040-5081-101B-9F08-00AA002F954E}"), ("{59031a47-3f72-44a7-89c5-5595fe6b30ee}", " \"%USERPROFILE%\"")] {
        let k = format!(r"{cl}\CLSID\{id}\shell");
        c.sz(&k, "", "mimifiles");
        c.sz(&format!(r"{k}\mimifiles"), "", "Открыть");
        c.exp(&format!(r"{k}\mimifiles\command"), "", &format!("\"{exe}\" --files{what}"));
    }
    let nw = format!(r"{cl}\CLSID\{{52205fd8-5dfb-447d-801a-d0b52f2e83e1}}\shell\opennewwindow\command");
    c.sz(&nw, "", &format!("\"{exe}\" --files"));
    c.sz(&nw, "DelegateExecute", "");

    // панель задач Windows: автоскрытие с первого входа (оболочка Mimi прячет её совсем)
    c.set(&format!(r"{dcv}\Explorer\StuckRects3"), "Settings", V::Bin(crate::unhex("30000000feffffff0300000003000000300000003000000000000000d002000000050000000300006000000001000000")));

    // экран блокировки и входа: Astolfo с Mimi, без размытия поверх
    let csp = format!(r"{cv}\PersonalizationCSP");
    for n in ["LockScreenImagePath", "LockScreenImageUrl"] { c.sz(&csp, n, r"C:\Windows\Web\Screen\mimios_lock.jpg"); }
    c.dword(&csp, "LockScreenImageStatus", 1);
    c.dword(&format!(r"{sw}\Policies\Microsoft\Windows\System"), "DisableAcrylicBackgroundOnLogon", 1);
    for n in ["RotatingLockScreenEnabled", "RotatingLockScreenOverlayEnabled"] { c.dword(&format!(r"{dcv}\ContentDeliveryManager"), n, 0); }

    // свой экран «Добро пожаловать»: служба ждёт входа и показывает окно поверх надписи Windows
    let svc = r"HKLM\zSYS\ControlSet001\Services";
    let gs = format!(r"{svc}\MimiGreet");
    for (n, v) in [("Type", 16), ("Start", 2), ("ErrorControl", 0)] { c.dword(&gs, n, v); }
    c.exp(&gs, "ImagePath", &format!("{exe_e} --greet-service"));
    c.sz(&gs, "ObjectName", "LocalSystem");
    c.sz(&gs, "DisplayName", "MimiOS: экран приветствия");
    // экран с часами показывает Mimi: собственный занавес Windows не нужен (LockApp убирается ниже)
    c.dword(&format!(r"{sw}\Policies\Microsoft\Windows\Personalization"), "NoLockScreen", 1);

    // «Служба управления радио»: без неё не работают переключатели Wi-Fi и Bluetooth.
    // Ранняя версия stage1 выключила её в образе, поэтому запуск вручную возвращаем явно
    c.dword(&format!(r"{svc}\RmSvc"), "Start", 3);
    // Платформа уведомлений Windows: без неё NVIDIA App не работает («Платформа уведомлений недоступна»).
    // Ранняя версия stage1 выключила её в образе, поэтому автозапуск возвращаем явно
    for s in ["WpnService", "WpnUserService"] { c.dword(&format!(r"{svc}\{s}"), "Start", 2); }

    // курсоры-лапки по умолчанию (выключаются в Mimi Settings → Оформление)
    let cur = format!(r"{d}\Control Panel\Cursors");
    c.sz(&cur, "", "MimiOS");
    for (n, f) in [("Arrow", "arrow.cur"), ("Hand", "link.cur"), ("Wait", "busy.ani"), ("AppStarting", "working.ani")] { c.sz(&cur, n, &format!(r"C:\Windows\Cursors\MimiOS\{f}")); }

    // звуковая схема «MimiOS»: голос Mimi
    let ae = format!(r"{d}\AppEvents\Schemes");
    c.sz(&ae, "", "MimiOS");
    c.sz(&format!(r"{ae}\Names\MimiOS"), "", "MimiOS");
    for (k, f) in [(r".Default\.Default", "default"), (r".Default\SystemHand", "error"), (r".Default\SystemExclamation", "exclamation"), (r".Default\SystemAsterisk", "asterisk"), (r".Default\SystemQuestion", "question"),
        (r".Default\DeviceConnect", "device_connect"), (r".Default\DeviceDisconnect", "device_disconnect"), (r".Default\WindowsUAC", "uac"), (r".Default\WindowsLogoff", "logoff"),
        (r".Default\LowBatteryAlarm", "battery_low"), (r"Explorer\EmptyRecycleBin", "empty_bin")] {
        if !c.exists(&format!(r"{mi}\sounds\{f}.wav")) { say!(c, "  no sound {f}"); continue; }
        for x in ["MimiOS", ".Current"] { c.exp(&format!(r"{ae}\Apps\{k}\{x}"), "", &format!(r"%SystemRoot%\MimiOS\sounds\{f}.wav")); }
    }
    // звук входа Windows молчит: Mimi здоровается сама
    c.dword(&format!(r"{cv}\Authentication\LogonUI\BootAnimation"), "DisableStartupSound", 1);
    Ok(())
}

/// среда установки (boot.wim из Windows Setup PE): вместо setup.exe запускается MimiSetup
pub fn boot(c: &Ctx) -> Res {
    let (b, src) = (base(), src());
    let (bm, wim) = (format!(r"{b}\bmount"), format!(r"{b}\work\boot.wim"));
    let image = format!("/Image:{bm}");
    reg::privileges(c.plan)?;
    if !Path::new(&format!(r"{bm}\Windows\System32\winpeshl.exe")).exists() {
        c.copy(&format!(r"{b}\work\boot_src.wim"), &wim)?;
        c.mkdir(&bm)?;
        c.mount(&wim, &bm, &[])?;
    }

    say!(c, "== MimiSetup");
    c.mkdir(&format!(r"{bm}\MimiOS\Drivers"))?;
    c.copy(&format!(r"{src}\installer\target\release\MimiSetup.exe"), &format!(r"{bm}\MimiOS\MimiSetup.exe"))?;
    // логотип загрузки: HackBGRT (ставится установщиком, только если Secure Boot выключена)
    let hb = format!(r"{bm}\MimiOS\HackBGRT");
    c.mkdir(&hb)?;
    c.copy(&format!(r"{b}\downloads\tools\hb\HackBGRT-2.6.0\efi-signed\bootx64.efi"), &format!(r"{hb}\loader.efi"))?;
    c.copy(&format!(r"{src}\art\out\boot\splash.bmp"), &format!(r"{hb}\splash.bmp"))?;
    c.write(&format!(r"{hb}\config.txt"), "boot=MS\nimage= path=splash.bmp\nresolution=-1x-1\nlog=0\ndebug=0", Enc::Utf8)?;
    // winpeshl: сначала wpeinit (PnP, сеть, звук), потом Mimi. Закрылась Mimi = перезагрузка.
    c.write(&format!(r"{bm}\Windows\System32\winpeshl.ini"), "[LaunchApps]\n%SYSTEMROOT%\\System32\\wpeinit.exe\n%SYSTEMDRIVE%\\MimiOS\\MimiSetup.exe", Enc::Utf8)?;

    say!(c, "== audio stack for WinPE (wave mapper, resampler, ACM codecs)");
    // Setup PE уже содержит audiosrv/AudioEndpointBuilder/HD Audio, но без msacm32.drv (wave mapper)
    // и resampledmo.dll waveOut отвечает BADDEVICEID. Файлы взяты из того же образа 19045.3803.
    let n = c.quiet("robocopy.exe", &[&format!(r"{b}\work\pe_audio"), &format!(r"{bm}\Windows\System32"), "/E", "/B", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS"])?;
    if n >= 8 { say!(c, "  robocopy pe_audio -> {n}: часть файлов звука не скопирована"); }
    c.hives(&[("pSOFT", format!(r"{bm}\Windows\System32\config\SOFTWARE"))], || {
        c.import(&format!(r"{src}\build\pe_audio.reg"))?;
        let k = r"HKLM\pSOFT\Microsoft\Windows NT\CurrentVersion\Drivers32";
        if c.plan || reg::get_sz(k, "wavemapper").is_some_and(|v| v.contains("msacm32")) { Ok(()) } else { Err("pe_audio.reg not applied".into()) }
    })?;

    if has_inf(&format!(r"{b}\drivers")) {
        say!(c, "== drivers (build-time) -> WinPE");
        c.dism(&[&image, "/Add-Driver", &format!(r"/Driver:{b}\drivers"), "/Recurse", "/ForceUnsigned"])?;
    }
    // место в памяти под драйвер видеокарты (slim.rs: около 260 МБ); в исходном образе записано 32 МБ
    c.dism(&[&image, "/Set-ScratchSpace:512"])?;

    say!(c, "== unmount + export");
    c.unmount(&bm, "/Commit")?;
    let to = format!(r"{b}\work\boot_final.wim");
    c.remove(&to)?;
    c.dism(&["/Export-Image", &format!("/SourceImageFile:{wim}"), "/SourceIndex:1", &format!("/DestinationImageFile:{to}"), "/Compress:max", "/Bootable", "/DestinationName:MimiOS Setup"])?;
    say!(c, "boot image done");
    Ok(())
}

/// упаковка обработанного образа в install.esd для выпуска (recovery-сжатие, около 20–30 минут).
/// split: в install.swm, install2.swm… Файл больше 4 ГБ не влезает на флешку FAT32, а .esd DISM делить не умеет, только .wim
pub fn export(c: &Ctx, split: bool) -> Res {
    let b = base();
    let dir = format!(r"{b}\iso\sources");
    c.remove_images(&dir)?;
    let pack = |to: &str, how: &str| c.dism(&["/Export-Image", &format!(r"/SourceImageFile:{b}\work\install.wim"), "/SourceIndex:1", &format!("/DestinationImageFile:{to}"), how, "/DestinationName:MimiOS 10 Lite"]);
    if split {
        let tmp = format!(r"{b}\work\install_split.wim"); // экспорт выбрасывает то, на что образ больше не ссылается
        c.remove(&tmp)?;
        pack(&tmp, "/Compress:max")?;
        c.dism(&["/Split-Image", &format!("/ImageFile:{tmp}"), &format!(r"/SWMFile:{dir}\install.swm"), "/FileSize:3800"])?;
        if c.plan { println!("  delete {tmp}"); c.packed.set(Some("install*.swm")); return Ok(()); }
        c.remove(&tmp)?;
        for n in files(&dir, is_image) { say!(c, "{n} {}", gb(&format!(r"{dir}\{n}"))?); }
        return Ok(());
    }
    let esd = format!(r"{dir}\install.esd");
    pack(&esd, "/Compress:recovery")?;
    if c.plan { c.packed.set(Some("install.esd")); return Ok(()); }
    say!(c, "{}", gb(&esd)?);
    if size(&esd)? > u32::MAX as u64 { say!(c, "install.esd больше 4 ГБ: на FAT32 не влезет, нужен --split"); }
    Ok(())
}

/// собрать ISO только из нужного: загрузчики, boot.wim, install.esd (или install*.swm), папка Drivers.
/// wim: тестовая сборка, install.wim без сжатия в ESD
pub fn iso(c: &Ctx, stub: bool, wim: bool, suffix: &str) -> Res<String> {
    let b = base();
    let (iso, st, out) = (format!(r"{b}\iso"), format!(r"{b}\stage"), format!(r"{b}\out"));
    let osc = if cfg!(test) { "oscdimg.exe" } else { r"C:\Program Files (x86)\Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg\oscdimg.exe" };
    let name = if stub { "MimiOS_stub_test.iso".into() } else if wim { "MimiOS_test_wim.iso".into() } else { format!("MimiOS_10_Lite_{}{suffix}.iso", date()) };

    c.remove(&st)?;
    for d in [format!(r"{st}\sources"), format!(r"{st}\Drivers"), out.clone()] { c.mkdir(&d)?; }
    for d in ["boot", "efi"] {
        let n = c.quiet("robocopy.exe", &[&format!(r"{iso}\{d}"), &format!(r"{st}\{d}"), "/E", "/R:1", "/W:1", "/NFL", "/NDL", "/NJH", "/NJS"])?;
        if n >= 8 { return Err(format!("robocopy {d} -> {n}")); }
    }
    for f in ["bootmgr", "bootmgr.efi"] { c.copy(&format!(r"{iso}\{f}"), &format!(r"{st}\{f}"))?; }
    c.copy(&format!(r"{b}\work\boot_final.wim"), &format!(r"{st}\sources\boot.wim"))?;
    if stub { c.write(&format!(r"{st}\sources\install.esd"), "stub", Enc::Utf8)?; }
    else if wim { c.copy(&format!(r"{b}\work\install.wim"), &format!(r"{st}\sources\install.wim"))?; }
    else {
        let from = format!(r"{iso}\sources");
        if let Some(n) = c.packed.get().or(if c.plan && files(&from, is_image).is_empty() { Some("install.esd или install*.swm") } else { None }) { println!(r"  copy   {from}\{n} -> {st}\sources   (файл делает export)"); }
        else { c.copy_all(&from, is_image, &format!(r"{st}\sources")).map_err(|e| format!("{e}: нет образа, сначала export"))?; }
    }
    c.write(&format!(r"{st}\mimios.tag"), "MimiOS 10 Lite", Enc::Utf8)?;
    c.write(&format!(r"{st}\Drivers\README.txt"), "Сюда можно положить свои драйверы (папки с .inf-файлами).
Mimi найдёт их сама: драйверы дисков и сети загрузятся прямо в установщик,
а все отмеченные попадут в установленную систему.
Можно и вручную: кнопка «Добавить папку…» на шаге «Драйверы».", Enc::Utf8Bom)?;

    // меню загрузки: «MimiOS» вместо «Windows Setup», без логотипа Windows (первой появится Mimi)
    for s in [format!(r"{st}\boot\bcd"), format!(r"{st}\efi\microsoft\boot\bcd")] {
        c.quiet("attrib.exe", &["-r", "-s", "-h", &s])?;
        for a in [["description", "MimiOS 10 Lite"], ["bootuxdisabled", "on"]] {
            let n = c.quiet("bcdedit.exe", &["/store", &s, "/set", "{default}", a[0], a[1]])?;
            if n != 0 { say!(c, "  bcdedit {} -> {n}: {s}", a[0]); }
        }
        // такой записи может и не быть
        c.quiet("bcdedit.exe", &["/store", &s, "/deletevalue", "{default}", "bootmenupolicy"])?;
    }

    let to = format!(r"{out}\{name}");
    let bd = format!(r"-bootdata:2#p0,e,b{st}\boot\etfsboot.com#pEF,e,b{st}\efi\microsoft\boot\efisys.bin");
    let n = c.exec(None, osc, &["-m", "-o", "-u2", "-udfver102", "-lMIMIOS", &bd, &st, &to], Show::All)?.0;
    if n != 0 { return Err(format!("oscdimg -> {n}")); }
    let r = if c.plan { to } else { format!("{to}  {}", gb(&to)?) };
    say!(c, "{r}");
    Ok(r)
}

/// пересборка ISO по готовому work\install.wim: свежие Mimi.exe, MimiSetup и звуки (shell),
/// среда установки (boot), сжатие (export), ISO (iso).
/// iso_only: только упаковать ISO из готовых boot_final.wim и install.esd; split: образ частями .swm, если .esd больше 4 ГБ
pub fn rebuild(c: &Ctx, iso_only: bool, split: bool, suffix: &str) -> Res {
    let b = base();
    c.status(&format!(r"{b}\work\11_rebuild.status"), || {
        if !iso_only {
            c.quiet("dism.exe", &["/English", "/Cleanup-Wim"])?;
            // srcmount: исходный образ, подключается только для чтения
            for d in ["mount", "bmount", "srcmount"] { c.reset_mount(&format!(r"{b}\{d}"))?; }
            shell(c, false)?;
            boot(c)?;
            export(c, split)?;
        }
        iso(c, false, false, suffix)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_icon() {
        let t = "\u{feff}\r\n[.ShellClassInfo]\r\nLocalizedResourceName=@x\r\niconresource=old\r\nIconFile=y\r\n";
        assert_eq!(super::folder_icon(t, "IconResource=new").unwrap(), "\n[.ShellClassInfo]\nIconResource=new\nLocalizedResourceName=@x\nIconFile=y");
        assert_eq!(super::folder_icon("[x]\r\n", "a"), None);
        // раздел последней строкой: значок всё равно на месте
        assert_eq!(super::folder_icon("[.ShellClassInfo]", "a").unwrap(), "[.ShellClassInfo]\na");
    }
}

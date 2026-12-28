//! Mimi Guard. Правило одно: незнакомая программа — гость. Гость работает как обычно, но если он открывает чужие пароли,
//! приманку или прописывается в автозапуск, его процессы замораживаются, и решает человек.
//!
//! Кто открыл файл, сообщает Windows (ETW, Microsoft-Windows-Kernel-File): событие приходит после открытия, запретить его нельзя.
//! Настройки, разрешения и список автозапуска лежат в HKLM: обычная программа не может разрешить себя сама.
//! Своё ядро и драйверы не нужны; работает в оболочке, у которой высшие права.

use crate::util::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86};

#[cfg(not(test))]
const REG: &str = r"SOFTWARE\MimiOS\Guard";
#[cfg(test)]
const REG: &str = r"SOFTWARE\MimiOS\GuardTest";
const KFILE: GUID = GUID::from_u128(0xedd08927_9cc4_4e65_b970_c2560fb5c289);
const NAME: &str = "MimiGuard";

// ------------------------------------------------------------------ что считается чужим

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loot { Decoy, Browser, Discord, Telegram, Steam, Wallet, Chat, Game, Server, Vpn, Vault, Bait }

impl Loot {
    pub fn what(self) -> &'static str {
        match self {
            Loot::Decoy => "открывает поддельный профиль браузера. Обычным программам он не нужен, так ищут пароли",
            Loot::Browser => "открывает сохранённые пароли и входы браузера",
            Loot::Discord => "открывает данные входа Discord",
            Loot::Telegram => "открывает данные входа Telegram",
            Loot::Steam => "открывает данные входа Steam",
            Loot::Wallet => "открывает файлы криптокошелька",
            Loot::Chat => "открывает переписку и вход мессенджера",
            Loot::Game => "открывает данные входа в игровой аккаунт",
            Loot::Server => "открывает сохранённые пароли от серверов",
            Loot::Vpn => "открывает настройки и ключи VPN",
            Loot::Vault => "открывает хранилище менеджера паролей",
            Loot::Bait => "портит файлы в твоих документах. Так работают вирусы-шифровальщики",
        }
    }
}

/// несуществующие у пользователя браузеры, которые обычно перебирают стилеры
const DECOYS: [&str; 4] = [r"Kometa\User Data", r"360Browser\Browser\User Data", r"CentBrowser\User Data", r"Orbitum\User Data"];
/// приманка прежних версий: только убрать за собой
const OLD_DECOY: &str = r"Amigo\User Data";
/// файлы поддельного профиля. Без Web Data часть стилеров не считает папку профилем, а расширение MetaMask ищут все
const BAIT: [&str; 4] = [r"Default\Login Data", r"Default\Web Data", "Local State", r"Default\Local Extension Settings\nkbihfbeogaeaoehlefnkodbefgpgknn\000003.log"];

/// настоящие браузеры по папкам. Просто «User Data» мало: такую же папку заводят себе игры на NW.js
const BROWSERS: [&str; 18] = [r"\avast software\browser\user data\", r"\comodo\dragon\user data\", r"\coccoc\browser\user data\", r"\iridium\user data\", r"\slimjet\user data\", r"\google(x86)\chrome\user data\", r"\yandex\yandexbrowser beta\user data\",
    r"\google\chrome\user data\", r"\google\chrome beta\user data\", r"\google\chrome sxs\user data\", r"\microsoft\edge\user data\", r"\bravesoftware\brave-browser\user data\",
    r"\yandex\yandexbrowser\user data\", r"\vivaldi\user data\", r"\chromium\user data\", r"\opera software\", r"\epic privacy browser\user data\", r"\arc\user data\"];

/// остальное в AppData узнаётся по куску пути; второе — окончание имени файла, пустое — любой файл
const PLACES: [(&str, &str, Loot); 31] = [
    (r"\exodus\exodus.wallet\", "", Loot::Wallet), (r"\electrum\wallets\", "", Loot::Wallet), (r"\ethereum\keystore\", "", Loot::Wallet),
    (r"\atomic\local storage\leveldb\", "", Loot::Wallet), (r"\guarda\local storage\leveldb\", "", Loot::Wallet), (r"\coinomi\coinomi\wallets\", "", Loot::Wallet),
    (r"\com.liberty.jaxx\indexeddb\", "", Loot::Wallet), (r"\roaming\armory\", ".wallet", Loot::Wallet), (r"\roaming\zcash\", "wallet.dat", Loot::Wallet), (r"\roaming\bitcoin\", "wallet.dat", Loot::Wallet),
    (r"\roaming\bytecoin\", ".wallet", Loot::Wallet), (r"\ledger live\", "app.json", Loot::Wallet), (r"\sparrow\wallets\", "", Loot::Wallet),
    (r"\filezilla\", "sitemanager.xml", Loot::Server), (r"\filezilla\", "recentservers.xml", Loot::Server), (r"\ngrok\", "ngrok.yml", Loot::Server), (r"\playit_gg\", "playit.toml", Loot::Server),
    (r"\local\steam\", "local.vdf", Loot::Steam),
    (r"\riot games\", "riotgamesprivatesettings.yaml", Loot::Game), (r"\epicgameslauncher\saved\config\", "gameusersettings.ini", Loot::Game), (r"\roblox\", "robloxcookies.dat", Loot::Game),
    (r"\nordvpn\", "user.config", Loot::Vpn), (r"\protonvpn\", "user.config", Loot::Vpn), (r"\openvpn connect\profiles\", "", Loot::Vpn), (r"\local\surfshark\", ".dat", Loot::Vpn),
    (r"\signal\sql\", "", Loot::Chat), (r"\signal\", "config.json", Loot::Chat), (r"\element\local storage\leveldb\", "", Loot::Chat), (r"\.purple\", "accounts.xml", Loot::Chat),
    (r"\bitwarden\", "data.json", Loot::Vault), (r"\1password\data\", "", Loot::Vault),
];

/// путь к файлу (любой вид, хоть \Device\HarddiskVolume3\…) → чьи это секреты
pub fn loot(path: &str) -> Option<Loot> {
    let p = path.to_lowercase();
    let name = p.rsplit('\\').next().unwrap_or("");
    if DECOYS.iter().any(|d| p.contains(&format!(r"\appdata\local\{}\", d.to_lowercase()))) && BAIT.iter().any(|b| p.ends_with(&format!(r"\{}", b.to_lowercase()))) { return Some(Loot::Decoy); }
    if CANARIES.iter().any(|c| name == c.to_lowercase()) { return Some(Loot::Bait); }
    let roam = p.contains(r"\appdata\");
    if roam {
        let chromium = matches!(name, "login data" | "login data for account" | "cookies" | "web data" | "local state" | "ya passman data" | "ya credit cards");
        let browser = || BROWSERS.iter().any(|b| p.contains(b));
        if chromium && browser() { return Some(Loot::Browser); }
        // расширения: кошельки и менеджеры паролей. Остальные расширения хранят там же своё, но чужой программе и они ни к чему
        if p.contains(r"\local extension settings\") && (name.ends_with(".ldb") || name.ends_with(".log")) && browser() { return Some(Loot::Wallet); }
        if matches!(name, "logins.json" | "key4.db" | "cookies.sqlite") && p.contains(r"\profiles\") && [r"\mozilla\firefox\", r"\thunderbird\", r"\librewolf\", r"\waterfox\"].iter().any(|b| p.contains(b)) { return Some(Loot::Browser); }
        if [r"\roaming\discord\", r"\roaming\discordptb\", r"\roaming\discordcanary\", r"\roaming\lightcord\"].iter().any(|d| p.contains(d)) && (name == "local state" || p.contains(r"\local storage\leveldb\") && (name.ends_with(".ldb") || name.ends_with(".log"))) { return Some(Loot::Discord); }
        if let Some(x) = PLACES.iter().find(|x| !name.is_empty() && name.ends_with(x.1) && p.contains(x.0)) { return Some(x.2); }
    }
    // рядом с ключом лежат файлы входа: 16 шестнадцатеричных знаков и «s»
    let session = name.len() == 17 && name.ends_with('s') && name.as_bytes()[..16].iter().all(u8::is_ascii_hexdigit);
    if p.contains(r"\tdata\") && (session || matches!(name, "key_data" | "key_datas" | "key_data0" | "key_data1")) { return Some(Loot::Telegram); }
    if p.contains(r"\steam\") && (p.ends_with(r"\config\config.vdf") || name.starts_with("ssfn")) { return Some(Loot::Steam); }
    None
}

// ------------------------------------------------------------------ шифровальщики

/// скрытые файлы в личных папках: человеку они не нужны, а шифровальщик портит всё подряд. «!» ставит их первыми по алфавиту
const CANARIES: [&str; 3] = ["!Mimi Guard.docx", "!Mimi Guard.xlsx", "!Mimi Guard.jpg"];

fn canary_paths() -> Vec<PathBuf> {
    #[cfg(test)]
    let v = vec![std::env::temp_dir().join("mimi_guard_docs")];
    #[cfg(not(test))]
    let v = { let f = user_dirs(); vec![f.documents, f.desktop, f.pictures] };
    v.into_iter().flat_map(|d| CANARIES.map(|c| d.join(c))).collect()
}
fn canary_body() -> Vec<u8> { "Приманка Mimi Guard: если этот файл изменится, Mimi остановит программу, которая это сделала. Исчезнет, если выключить Guard.\r\n".bytes().cycle().take(4096).collect() }

/// вернуть приманки на место или убрать их
fn canaries(on: bool) {
    use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
    let body = canary_body();
    for p in canary_paths() {
        let now = std::fs::read(&p).ok();
        if on && now.as_ref() == Some(&body) || !on && now.is_none() { continue; }
        let _ = std::fs::remove_file(&p);
        if on && std::fs::write(&p, &body).is_ok() { unsafe { SetFileAttributesW(wide(&p.to_string_lossy()).as_ptr(), FILE_ATTRIBUTE_HIDDEN); } }
    }
}

/// испорчена ли хоть одна. Занятая файлом программа ещё пишет: ответа пока нет
fn spoiled() -> bool {
    let body = canary_body();
    canary_paths().iter().any(|p| match std::fs::read(p) { Ok(b) => b != body, Err(e) => e.kind() == std::io::ErrorKind::NotFound && p.parent().is_some_and(Path::exists) })
}

// ------------------------------------------------------------------ подмена кошелька

/// какой монеты адрес. Нужен только для сравнения двух подряд, поэтому контрольная сумма не проверяется
fn coin(t: &str) -> Option<&'static str> {
    let n = t.len();
    if !(25..=110).contains(&n) || !t.is_ascii() { return None; }
    let low = t.to_ascii_lowercase();
    let word = |s: &str| s.bytes().all(|c| c.is_ascii_alphanumeric());
    if let Some(h) = low.strip_prefix("0x") { return (h.len() == 40 && h.bytes().all(|c| c.is_ascii_hexdigit())).then_some("ETH"); }
    if let Some(h) = low.strip_prefix("bitcoincash:") { return word(h).then_some("BCH"); }
    if low.starts_with("bc1") && n <= 62 && word(t) { return Some("BTC"); }
    if low.starts_with("ltc1") && n <= 63 && word(t) { return Some("LTC"); }
    if n == 48 && (t.starts_with("UQ") || t.starts_with("EQ")) && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') { return Some("TON"); }
    if !t.bytes().all(|c| c.is_ascii_alphanumeric() && !matches!(c, b'0' | b'O' | b'I' | b'l')) { return None; }
    Some(match (t.as_bytes()[0], n) {
        (b'1' | b'3', 26..=35) => "BTC",
        (b'L' | b'M', 33..=34) => "LTC",
        (b'D', 34) => "DOGE",
        (b'T', 34) => "TRX",
        (b'r', 25..=35) => "XRP",
        (b'4' | b'8', 95 | 106) => "XMR",
        (_, 43 | 44) => "SOL",
        _ => return None,
    })
}

/// front — чьё окно было впереди; 0 — ничьё или невидимое: за таким прячутся
struct Copied { text: String, at: std::time::Instant, owner: u32, front: u32 }
/// последний скопированный адрес; живёт только в памяти, в журнал и реестр не попадает
static COPIED: Mutex<Option<Copied>> = Mutex::new(None);
/// адрес, который вернул сам Guard
static GIVEN: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Copy, PartialEq, Debug)]
enum Swap { Quick, Hidden }
/// Quick: человек не успеет скопировать второй адрес той же монеты в другой программе за полторы секунды.
/// Hidden: адрес положила программа, которой нет на переднем плане. Быстрый вирус успевает раньше, чем мы прочтём настоящий,
/// поэтому прежний адрес тут не нужен и возвращать его нельзя: он мог быть скопирован давно и для другого перевода.
/// У знакомых программ так бывает, поэтому важно, чья она
fn swapped(was: Option<&Copied>, now: &Copied) -> Option<Swap> {
    if coin(&now.text).is_none() { return None; }
    if let Some(was) = was {
        if was.text == now.text || now.owner != 0 && now.owner == was.owner { return None; }
        if coin(&was.text) == coin(&now.text) && now.at.duration_since(was.at).as_millis() < 1500 { return Some(Swap::Quick); }
    }
    (now.owner != 0 && now.owner != now.front).then_some(Swap::Hidden)
}

/// буфер обмена изменился (зовёт док)
pub fn on_clip() {
    static READER: OnceLock<Mutex<Sender<(std::time::Instant, u32, u32)>>> = OnceLock::new();
    if !RUNNING.load(Ordering::Relaxed) { return; }
    let at = std::time::Instant::now();
    let (mut owner, mut front) = (0, 0);
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let h = windows_sys::Win32::System::DataExchange::GetClipboardOwner();
        if !h.is_null() { GetWindowThreadProcessId(h, &mut owner); }
        let f = GetForegroundWindow();
        if !f.is_null() && IsWindowVisible(f) != 0 && IsIconic(f) == 0 { GetWindowThreadProcessId(f, &mut front); }
    }
    // текст Windows иногда просит у самой программы, и та отвечает не сразу: док ждать не должен
    let tx = READER.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || { urgent(); while let Ok((at, owner, front)) = rx.recv() { on_copied(at, owner, front); } });
        Mutex::new(tx)
    });
    if let Ok(t) = tx.lock() { let _ = t.send((at, owner, front)); }
}

fn on_copied(at: std::time::Instant, owner: u32, front: u32) {
    let text = clipboard_text().unwrap_or_default().trim().to_string();
    let Ok(mut g) = COPIED.lock() else { return };
    if coin(&text).is_none() { *g = None; return; }
    let now = Copied { text, at, owner, front };
    let mine = owner == std::process::id() || GIVEN.lock().map(|x| *x == now.text).unwrap_or(false);
    let how = if mine { None } else { swapped(g.as_ref(), &now) };
    let was = g.replace(now).map(|w| w.text).unwrap_or_default();
    drop(g);
    let Some(how) = how else { return };
    let gen = GEN.load(Ordering::SeqCst);
    std::thread::spawn(move || { urgent(); on_swap(gen, owner, front, was, how); });
}

/// команду запустили из окна, в котором человек сейчас работает (терминал, редактор). Рабочий стол и Mimi не в счёт: через них запускают всё
fn from_front(owner: u32, front: u32) -> bool {
    let v = all();
    let Some(f) = v.iter().find(|p| p.0 == front) else { return false };
    if front == std::process::id() || f.2.to_lowercase().ends_with(r"\explorer.exe") { return false; }
    let mut id = owner;
    for _ in 0..8 {
        let Some(p) = v.iter().find(|p| p.0 == id) else { return false };
        if p.1 == front { return true; }
        id = p.1;
    }
    false
}

/// owner = 0: буфер заполнили без окна, и чья это программа, Windows не говорит
fn on_swap(gen: u64, owner: u32, front: u32, was: String, how: Swap) {
    if !live(gen) { return; }
    let back = how == Swap::Quick;
    let exe = if owner == 0 { None } else { super::procs::exe_path(owner) };
    let mut fr = Vec::new();
    if let (Some(exe), Some(p)) = (&exe, pid(owner)) {
        if !back && (trusted(exe) || from_front(owner, front)) { return; }
        // человек уже разрешил эту программу
        if !hands(exe) && !look(exe).0 && trusted(exe) { return; }
        if !trusted(exe) && may_freeze(owner, exe) {
            let was = if back { was } else { String::new() };
            if back { if let Ok(mut g) = GIVEN.lock() { *g = was.clone(); } }
            // сначала вернуть адрес (или очистить буфер), потом остановить: замороженный владелец буфера запер бы его для всех.
            // Останавливаем, пока буфер держим мы, чтобы программа не успела подменить адрес снова
            let stop = { let exe = exe.clone(); move || { let mut v = hold(vec![p]); if !v.is_empty() { v.extend(hold(family(Some(owner), &exe).into_iter().filter(|q| *q != p).collect())); } v } };
            // дать ей дописать в буфер: многие делают это в два приёма, и мы ждали бы друг друга
            std::thread::sleep(std::time::Duration::from_millis(80));
            let late = std::sync::Arc::new(AtomicBool::new(false));
            let (tx, rx) = channel();
            let (s2, l2, w2) = (stop.clone(), late.clone(), was.clone());
            std::thread::spawn(move || { urgent(); set_clipboard_then(&w2, || { if !l2.swap(true, Ordering::SeqCst) { let _ = tx.send(s2()); } }); });
            // пока ждём, буфер держим мы, и чужой адрес никто не вставит. Программа не отвечает: останавливаем и так, адрес вернётся, когда её закроют
            fr = rx.recv_timeout(std::time::Duration::from_millis(2500)).unwrap_or_else(|_| if late.swap(true, Ordering::SeqCst) { rx.recv().unwrap_or_default() } else { stop() });
        }
    }
    // остановленная программа адрес больше не тронет. Остальные подменят снова, поэтому буфер лучше очистить
    let safe = back && !fr.is_empty();
    if fr.is_empty() { set_clipboard(""); }
    let exe = exe.unwrap_or_else(|| UNKNOWN.into());
    if !join(&exe, &fr, fr.is_empty()) { open_case(gen, exe, Why::Swap { safe }, fr); }
}

/// об этой программе уже спрашиваем: добавить к тому же вопросу
fn join(exe: &str, fr: &[Pid], same: bool) -> bool {
    let found = CASES.lock().map(|mut g| match g.iter_mut().find(|c| c.exe.eq_ignore_ascii_case(exe) && same) { Some(c) => { c.frozen.extend(fr); true } None => false }).unwrap_or(false);
    if found { unhold(); }
    found
}

// ------------------------------------------------------------------ кому верим

/// подписаны или лежат в Windows, но выполняют чужие команды: сами по себе доверия не дают
const HANDS: [&str; 28] = ["jsc.exe", "caspol.exe", "csc.exe", "vbc.exe", "cvtres.exe", "aspnet_compiler.exe", "powershell.exe", "powershell_ise.exe", "pwsh.exe", "cmd.exe", "wscript.exe", "cscript.exe", "mshta.exe", "rundll32.exe", "regsvr32.exe", "msbuild.exe",
    "installutil.exe", "regasm.exe", "regsvcs.exe", "python.exe", "pythonw.exe", "node.exe", "java.exe", "javaw.exe", "autohotkey.exe", "esentutl.exe", "robocopy.exe", "xcopy.exe"];

pub(super) fn hands(exe: &str) -> bool { let n = exe.rsplit('\\').next().unwrap_or("").to_lowercase(); HANDS.contains(&n.as_str()) }

/// файл самой Windows: из её папки, кроме мест, куда может писать кто угодно
fn of_windows(exe: &str) -> bool {
    let (e, w) = (exe.to_lowercase().replace('/', "\\"), windir().to_string_lossy().to_lowercase());
    let Some(r) = e.strip_prefix(&format!("{w}\\")) else { return false };
    !e.contains(r"\..\") && ![r"temp\", r"tasks\", r"tracing\", r"system32\tasks\", r"system32\spool\", r"debug\"].iter().any(|d| r.starts_with(d))
}

/// настоящий файл Windows. Одной папки мало: программа с правами администратора кладёт себя прямо в неё
fn genuine(exe: &str) -> bool { of_windows(exe) && (ours(exe) || !catalogs() || look(exe).0) }

/// сама Mimi, в том числе прежняя: после обновления её окна работают из папки для возврата, пока их не закроют.
/// Писать сюда может только администратор, а он и так сумел бы разрешить себя в HKLM
pub(super) fn ours(exe: &str) -> bool { exe.to_lowercase().starts_with(&format!(r"{}\mimios\", windir().to_string_lossy().to_lowercase())) }

/// подписи файлов Windows лежат отдельно, в каталогах. Служба каталогов не отвечает — верим папке: заморозить настоящую Windows хуже
fn catalogs() -> bool {
    static OK: AtomicBool = AtomicBool::new(false);
    if OK.load(Ordering::Relaxed) { return true; }
    let ok = in_catalog(&windir().join(r"System32\svchost.exe").to_string_lossy());
    OK.store(ok, Ordering::Relaxed);
    ok
}

/// подписан каталогом Windows
fn in_catalog(exe: &str) -> bool { catalog(exe).is_some() }

/// кто подписал каталог, в котором есть этот файл
fn catalog(exe: &str) -> Option<Signer> {
    use windows_sys::Win32::Security::Cryptography::Catalog::*;
    use windows_sys::Win32::Security::WinTrust::*;
    use std::os::windows::io::AsRawHandle;
    let file = std::fs::File::open(exe).ok()?;
    unsafe {
        let mut adm = 0isize;
        if CryptCATAdminAcquireContext2(&mut adm, std::ptr::null(), wide("SHA256").as_ptr(), std::ptr::null(), 0) == 0 { return None; }
        let mut hash = [0u8; 64];
        let mut n = hash.len() as u32;
        let mut ok = None;
        if CryptCATAdminCalcHashFromFileHandle2(adm, file.as_raw_handle() as HANDLE, &mut n, hash.as_mut_ptr(), 0) != 0 {
            let cat = CryptCATAdminEnumCatalogFromHash(adm, hash.as_ptr(), n, 0, std::ptr::null_mut());
            if cat != 0 {
                let mut ci: CATALOG_INFO = std::mem::zeroed();
                ci.cbStruct = std::mem::size_of::<CATALOG_INFO>() as u32;
                if CryptCATCatalogInfoFromContext(cat, &mut ci, 0) != 0 {
                    let tag = wide(&hash[..n as usize].iter().map(|b| format!("{b:02X}")).collect::<String>());
                    let path = wide(exe);
                    let mut c: WINTRUST_CATALOG_INFO = std::mem::zeroed();
                    c.cbStruct = std::mem::size_of::<WINTRUST_CATALOG_INFO>() as u32;
                    c.pcwszCatalogFilePath = ci.wszCatalogFile.as_ptr();
                    c.pcwszMemberTag = tag.as_ptr();
                    c.pcwszMemberFilePath = path.as_ptr();
                    c.pbCalculatedFileHash = hash.as_mut_ptr();
                    c.cbCalculatedFileHash = n;
                    c.hCatAdmin = adm;
                    let mut d: WINTRUST_DATA = std::mem::zeroed();
                    d.dwUnionChoice = WTD_CHOICE_CATALOG;
                    d.Anonymous.pCatalog = &mut c;
                    ok = verify(d);
                }
                CryptCATAdminReleaseCatalogContext(adm, cat, 0);
            }
        }
        CryptCATAdminReleaseContext(adm, 0);
        ok
    }
}

/// чья подпись
#[derive(Clone, Debug)]
pub struct Signer { pub name: String }
impl Signer {
    /// сама Windows; драйверы других фирм Microsoft подписывает другим именем
    pub fn windows(&self) -> bool { ["Microsoft Windows", "Microsoft Windows Publisher", "Microsoft Windows Hardware Abstraction Layer Publisher"].contains(&self.name.as_str()) }
}

/// издатель файла, если подпись действительна
pub fn signer(exe: &str) -> Option<Signer> { embedded(exe).or_else(|| catalog(exe)) }

unsafe fn verify(mut d: windows_sys::Win32::Security::WinTrust::WINTRUST_DATA) -> Option<Signer> {
    use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
    use windows_sys::Win32::Security::WinTrust::*;
    d.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    d.dwUIChoice = WTD_UI_NONE;
    d.fdwRevocationChecks = WTD_REVOKE_NONE;
    d.dwStateAction = WTD_STATEACTION_VERIFY;
    d.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL;
    let mut g = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let none = -1isize as HWND;
    let r = WinVerifyTrust(none, &mut g, &mut d as *mut _ as _);
    let who = (r == 0).then(|| {
        let mut b = [0u16; 256];
        let p = WTHelperProvDataFromStateData(d.hWVTStateData);
        let s = if p.is_null() { std::ptr::null_mut() } else { WTHelperGetProvSignerFromChain(p, 0, 0, 0) };
        if !s.is_null() && (*s).csCertChain > 0 { CertGetNameStringW((*(*s).pasCertChain).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), b.as_mut_ptr(), b.len() as u32); }
        Signer { name: from_wide(&b) }
    });
    d.dwStateAction = WTD_STATEACTION_CLOSE;
    WinVerifyTrust(none, &mut g, &mut d as *mut _ as _);
    who
}

/// действительная подпись издателя. Отзыв сертификата не проверяется: для этого нужен интернет
pub fn signed(exe: &str) -> bool { embedded(exe).is_some() }

fn embedded(exe: &str) -> Option<Signer> {
    use windows_sys::Win32::Security::WinTrust::*;
    let f = wide(exe);
    unsafe {
        let mut fi: WINTRUST_FILE_INFO = std::mem::zeroed();
        fi.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        fi.pcwszFilePath = f.as_ptr();
        let mut d: WINTRUST_DATA = std::mem::zeroed();
        d.dwUnionChoice = WTD_CHOICE_FILE;
        d.Anonymous.pFile = &mut fi;
        verify(d)
    }
}

pub fn sha256(file: &Path) -> Option<String> {
    use std::io::Read;
    use windows_sys::Win32::Security::Cryptography::*;
    let mut f = std::fs::File::open(file).ok()?;
    unsafe {
        let mut h = std::ptr::null_mut();
        if BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) != 0 { return None; }
        let mut buf = vec![0u8; 1 << 18];
        let mut ok = true;
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => if BCryptHashData(h, buf.as_ptr(), n as u32, 0) != 0 { ok = false; break; },
                Err(_) => { ok = false; break; }
            }
        }
        let mut out = [0u8; 32];
        ok &= BCryptFinishHash(h, out.as_mut_ptr(), 32, 0) == 0;
        BCryptDestroyHash(h);
        ok.then(|| out.iter().map(|b| format!("{b:02x}")).collect())
    }
}

/// разрешённые человеком: отпечаток|путь
pub fn allowed() -> Vec<(String, String)> {
    reg_multi(HKLM, REG, "Allowed").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}

fn save_allowed(v: &[(String, String)]) { reg_set_multi(HKLM, REG, "Allowed", &v.iter().map(|(a, b)| format!("{a}|{b}")).collect::<Vec<_>>()); }

pub fn allow(exe: &str) {
    let Some(h) = sha256(Path::new(exe)) else { return };
    let mut v = allowed();
    // новая версия той же программы заменяет прежнюю
    v.retain(|a| !a.1.eq_ignore_ascii_case(exe));
    v.push((h, exe.to_string()));
    save_allowed(&v);
}

pub fn forget(hash: &str) { let mut v = allowed(); v.retain(|a| a.0 != hash); save_allowed(&v); }

/// приоритет потока на время: остановить программу надо раньше, чем она дочитает, а подпись и отпечаток игре мешать не должны
struct Prio(i32);
impl Prio {
    fn set(to: i32) -> Prio { unsafe { let was = GetThreadPriority(GetCurrentThread()); SetThreadPriority(GetCurrentThread(), to); Prio(was) } }
}
impl Drop for Prio { fn drop(&mut self) { unsafe { SetThreadPriority(GetCurrentThread(), self.0); } } }
fn urgent() { unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); } }

pub(super) type Stamp = (u64, Option<std::time::SystemTime>);
pub(super) fn stamp(exe: &str) -> Stamp { std::fs::metadata(exe).map(|m| (m.len(), m.modified().ok())).unwrap_or((0, None)) }

/// подпись и отпечаток считаются один раз, пока файл не изменился
static SEEN: Mutex<Option<HashMap<String, (Stamp, bool, Option<String>)>>> = Mutex::new(None);

fn seen(exe: &str) -> Option<(bool, Option<String>)> {
    let (s, a, b) = SEEN.lock().ok()?.as_ref()?.get(&exe.to_lowercase()).cloned()?;
    (s == stamp(exe)).then_some((a, b))
}

fn look(exe: &str) -> (bool, Option<String>) {
    if let Some(r) = seen(exe) { return r; }
    let _p = Prio::set(THREAD_PRIORITY_NORMAL);
    let st = stamp(exe);
    let sg = signed(exe) || of_windows(exe) && in_catalog(exe);
    // отпечаток нужен только программам без подписи и тем, что выполняют чужие команды
    let h = if sg { None } else { sha256(Path::new(exe)) };
    if let Ok(mut g) = SEEN.lock() { g.get_or_insert_with(HashMap::new).insert(exe.to_lowercase(), (st, sg, h.clone())); }
    (sg, h)
}

/// знакомая программа: часть Windows, с подписью издателя или разрешённая
pub fn trusted(exe: &str) -> bool {
    if exe.is_empty() { return false; }
    if hands(exe) { return false; }
    if genuine(exe) { return true; }
    let (sg, h) = look(exe);
    sg || h.is_some_and(|h| allowed().iter().any(|a| a.0 == h))
}

// ------------------------------------------------------------------ заморозка

#[link(name = "ntdll")]
extern "system" { fn NtSuspendProcess(h: HANDLE) -> i32; fn NtResumeProcess(h: HANDLE) -> i32;
    fn NtQueryInformationProcess(h: HANDLE, c: i32, p: *mut u32, n: u32, r: *mut u32) -> i32; fn NtSetInformationProcess(h: HANDLE, c: i32, p: *const u32, n: u32) -> i32; }

fn born(h: HANDLE) -> u64 {
    unsafe {
        let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) == 0 { return 0; }
        (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64
    }
}

/// процесс, отличимый от нового с тем же номером
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pid { pub id: u32, pub born: u64 }

fn with_proc<R>(p: Pid, f: impl FnOnce(HANDLE) -> R) -> Option<R> { with_access(p, PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, f) }

fn with_access<R>(p: Pid, access: u32, f: impl FnOnce(HANDLE) -> R) -> Option<R> {
    unsafe {
        let h = OpenProcess(access, 0, p.id);
        if h.is_null() { return None; }
        let r = (born(h) == p.born).then(|| f(h));
        CloseHandle(h);
        r
    }
}

fn pid(id: u32) -> Option<Pid> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if h.is_null() { return None; }
        let b = born(h);
        CloseHandle(h);
        (b != 0).then_some(Pid { id, born: b })
    }
}

/// тот же процесс, и он ещё работает: завершённый остаётся виден, пока его кто-то держит открытым
fn alive(p: Pid) -> bool { with_access(p, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { let mut c = 0; GetExitCodeProcess(h, &mut c) != 0 && c == STILL_ACTIVE as u32 }).unwrap_or(false) }

/// записанные в реестре процессы, которые ещё живы: номер мог достаться уже другой программе
fn pids_at(root: windows_sys::Win32::System::Registry::HKEY, name: &str) -> Vec<Pid> {
    reg_multi(root, REG, name).iter().filter_map(|l| { let (a, b) = l.split_once('|')?; Some(Pid { id: a.parse().ok()?, born: b.parse().ok()? }) }).filter(|p| alive(*p)).collect()
}
fn save_pids(root: windows_sys::Win32::System::Registry::HKEY, name: &str, v: &[Pid]) -> bool { reg_set_multi(root, REG, name, &v.iter().map(|p| format!("{}|{}", p.id, p.born)).collect::<Vec<_>>()) }

/// системные процессы и сама Mimi неприкосновенны: остановишь — встанет вся Windows
fn may_freeze(id: u32, exe: &str) -> bool { id > 4 && id != std::process::id() && !exe.is_empty() && (hands(exe) || !genuine(exe)) }

/// настоящая программа Windows, внутри которой чужой код: «Блокноту» пароли браузера не нужны, а svchost запускает только services.exe
fn hollow(id: u32, exe: &str) -> bool {
    if !of_windows(exe) { return false; }
    let n = exe.rsplit('\\').next().unwrap_or("").to_lowercase();
    if matches!(n.as_str(), "notepad.exe" | "mspaint.exe" | "calc.exe" | "dwwin.exe" | "write.exe" | "charmap.exe") { return true; }
    if n != "svchost.exe" { return false; }
    let v = all();
    let Some(me) = v.iter().find(|p| p.0 == id) else { return false };
    // родителя уже нет или его не видно: не уверены — не трогаем
    v.iter().find(|p| p.0 == me.1 && !p.2.is_empty()).is_some_and(|p| !p.2.to_lowercase().ends_with(r"\system32\services.exe"))
}

fn freeze(p: Pid) -> bool { with_proc(p, |h| unsafe { NtSuspendProcess(h) } >= 0).unwrap_or(false) }
fn thaw(p: Pid) { with_proc(p, |h| unsafe { NtResumeProcess(h); }); }
/// завершить. Вирус может объявить себя незаменимым: завершишь такой процесс — синий экран, поэтому сначала снимаем отметку
fn finish(p: Pid) -> bool {
    const CRITICAL: i32 = 29;
    let get = || with_proc(p, |h| unsafe { let mut v = 0u32; NtQueryInformationProcess(h, CRITICAL, &mut v, 4, std::ptr::null_mut()) >= 0 && v != 0 }).unwrap_or(false);
    if get() {
        debug_right();
        with_access(p, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe { NtSetInformationProcess(h, CRITICAL, &0, 4) });
        if get() { return false; }
    }
    with_proc(p, |h| unsafe { TerminateProcess(h, 1); WaitForSingleObject(h, 3000); });
    true
}

/// право открывать процессы, которые закрыли к себе доступ
fn debug_right() { crate::settings::features::enable_privilege("SeDebugPrivilege"); }

/// тот же файл под другими именами: так вирус сторожит сам себя
fn twins(exe: &str) -> Vec<Pid> {
    let Ok(n) = std::fs::metadata(exe).map(|m| m.len()) else { return Vec::new() };
    let Some(h) = sha256(Path::new(exe)) else { return Vec::new() };
    let mut known: HashMap<String, bool> = HashMap::new();
    all().into_iter().filter(|p| !p.2.is_empty() && !p.2.eq_ignore_ascii_case(exe))
        .filter(|p| *known.entry(p.2.to_lowercase()).or_insert_with(|| std::fs::metadata(&p.2).is_ok_and(|m| m.len() == n) && sha256(Path::new(&p.2)).as_ref() == Some(&h)))
        .filter(|p| may_freeze(p.0, &p.2)).filter_map(|p| pid(p.0)).collect()
}

/// все процессы: номер, родитель, путь
fn all() -> Vec<(u32, u32, String)> { super::procs::Sampler::new().sample().into_iter().map(|p| (p.pid, p.ppid, p.path)).collect() }

/// процессы этого же файла и всё, что они запустили
fn family(root: Option<u32>, exe: &str) -> Vec<Pid> {
    let v = all();
    // powershell и подобные — общие: берём только сам процесс, а не всех однофамильцев
    let mut ids: Vec<u32> = v.iter().filter(|p| Some(p.0) == root || (!hands(exe) && !exe.is_empty() && p.2.eq_ignore_ascii_case(exe))).map(|p| p.0).collect();
    let mut i = 0;
    while i < ids.len() {
        let par = ids[i];
        let pb = pid(par).map(|p| p.born).unwrap_or(u64::MAX);
        // номер родителя мог достаться новому процессу: ребёнок не бывает старше родителя
        for p in v.iter().filter(|p| p.1 == par) { if !ids.contains(&p.0) && pid(p.0).is_some_and(|c| c.born >= pb) { ids.push(p.0); } }
        i += 1;
    }
    ids.iter().filter(|i| v.iter().any(|p| p.0 == **i && may_freeze(p.0, &p.2))).filter_map(|i| pid(*i)).collect()
}

// ------------------------------------------------------------------ автозапуск

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Place { UserRun, UserOnce, Run, Run32, Once, UserPolicy, Policy, Folder, Service, Task, Value, Extension }

/// одиночные значения, через которые запускаются в обход автозагрузки: куст, ключ, имя, что вернуть, если прежнее неизвестно
pub(super) fn values() -> [(windows_sys::Win32::System::Registry::HKEY, &'static str, &'static str, Option<&'static str>); 9] {
    const L: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
    [
        // без этих двух в Windows не войти: удалять их нельзя
        (HKLM, L, "Userinit", Some(r"C:\Windows\system32\userinit.exe,")), (HKLM, L, "Shell", Some("explorer.exe")), (HKCU, L, "Shell", None), (HKCU, L, "Userinit", None),
        (HKLM, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Windows", "AppInit_DLLs", None), (HKLM, r"SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\Windows", "AppInit_DLLs", None),
        (HKCU, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Windows", "Load", None),
        (HKCU, "Environment", "UserInitMprLogonScript", None), (HKCU, "Environment", "UserInitMgrLogonScriptName", None),
    ]
}
fn value_id(i: usize) -> String { let v = &values()[i]; format!(r"{}\{}\{}", if v.0 == HKLM { "HKLM" } else { "HKCU" }, v.1, v.2) }

/// браузеры ставят расширения из этих списков без вопроса
pub(super) const FORCED: [&str; 3] = [r"SOFTWARE\Policies\Google\Chrome\ExtensionInstallForcelist", r"SOFTWARE\Policies\Microsoft\Edge\ExtensionInstallForcelist", r"SOFTWARE\Policies\BraveSoftware\Brave\ExtensionInstallForcelist"];
/// «код;адрес»: из магазина Google или Microsoft. Без адреса браузер берёт из своего магазина
fn from_store(v: &str) -> bool {
    let Some((_, u)) = v.split_once(';') else { return true };
    let u = u.trim().to_lowercase();
    ["https://clients2.google.com/", "https://edge.microsoft.com/"].iter().any(|s| u.starts_with(s))
}
const EXTENSION: &str = "Расширение браузера";
const UNKNOWN: &str = "Неизвестная программа";

impl Place {
    fn key(self) -> Option<(windows_sys::Win32::System::Registry::HKEY, &'static str)> {
        const R: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        const O: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
        Some(match self { Place::UserRun => (HKCU, R), Place::UserOnce => (HKCU, O), Place::Run => (HKLM, R), Place::Once => (HKLM, O), Place::Run32 => (HKLM, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"),
            Place::UserPolicy => (HKCU, r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"), Place::Policy => (HKLM, r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"), _ => return None })
    }
    pub fn what(self) -> &'static str {
        match self {
            Place::Service => "добавляет себя в службы Windows, чтобы запускаться вместе с компьютером",
            Place::Task => "добавляет себя в планировщик заданий, чтобы запускаться без спроса",
            Place::Value => "встраивается во вход в Windows, чтобы запускаться раньше остальных",
            Place::Extension => "добавлено в браузер через системную политику, и не из магазина. Так крадут входы на сайты",
            Place::UserPolicy | Place::Policy => "добавляет себя в скрытую автозагрузку",
            _ => "добавляет себя в автозагрузку",
        }
    }
}

type Starts = BTreeMap<(Place, String), String>;

use super::startup::folders;

/// системная папка, какой её знает Windows: переменную среды обычная программа может подменить
fn system_dir(id: &GUID, var: &str) -> String { known_folder(id).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| env(var)) }

pub(super) fn tasks_dir() -> PathBuf { windir().join(r"System32\Tasks") }

pub(super) fn task_text(b: &[u8]) -> String {
    if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(b).into_owned() }
}

/// файлы всех заданий; видны только администратору
pub(super) fn task_files() -> Vec<PathBuf> {
    let (mut todo, mut v) = (vec![tasks_dir()], Vec::new());
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() { let p = e.path(); if e.file_type().is_ok_and(|t| t.is_dir()) { todo.push(p); } else { v.push(p); } }
    }
    v
}

/// команда из файла задания; задания без программы (обработчики Windows) не нужны
pub(super) fn task_cmd(b: &[u8]) -> Option<String> {
    let s = task_text(b);
    let tag = |t: &str| s.split_once(&format!("<{t}>")).and_then(|x| x.1.split_once(&format!("</{t}>"))).map(|x| x.0.trim().replace("&quot;", "\"").replace("&amp;", "&"));
    let c = tag("Command")?;
    Some(format!("\"{}\" {}", c.trim_matches('"'), tag("Arguments").unwrap_or_default()).trim().to_string())
}

/// prev — прошлый список: если запись сейчас не читается, она остаётся прежней, а не «пропадает»
fn starts(prev: &Starts) -> Starts {
    let mut m = Starts::new();
    for pl in [Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once, Place::UserPolicy, Place::Policy] {
        let (root, path) = pl.key().unwrap();
        // пустая запись ничего не запускает
        for (n, c) in reg_values(root, path) { if !c.trim().is_empty() { m.insert((pl, n), c); } }
    }
    for (i, v) in values().iter().enumerate() {
        if let Some(c) = reg_text(v.0, v.1, v.2).filter(|c| !c.trim().is_empty()) { m.insert((Place::Value, value_id(i)), c); }
    }
    for (h, root) in [("HKLM", HKLM), ("HKCU", HKCU)] { for k in FORCED { for (n, c) in reg_values(root, k) { m.insert((Place::Extension, format!(r"{h}\{k}\{n}")), c); } } }
    for d in folders() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let low = p.to_string_lossy().to_lowercase();
            if low.ends_with("desktop.ini") { continue; }
            let c = if low.ends_with(".lnk") { crate::shell::apps::lnk_target(&p).map(|t| t.0).unwrap_or_default() } else { p.to_string_lossy().into_owned() };
            m.insert((Place::Folder, p.to_string_lossy().into_owned()), c);
        }
    }
    const S: &str = r"SYSTEM\CurrentControlSet\Services";
    for n in reg_subkeys(HKLM, S) {
        let k = format!(r"{S}\{n}");
        // только обычные программы: драйверы без подписи Windows не загрузит сама
        if reg_dword(HKLM, &k, "Type").unwrap_or(0) & 0x30 == 0 { continue; }
        if let Some(c) = reg_text(HKLM, &k, "ImagePath") { m.insert((Place::Service, n), c); }
    }
    let root = tasks_dir();
    for p in task_files() {
        let k = (Place::Task, p.strip_prefix(&root).unwrap_or(&p).to_string_lossy().into_owned());
        let c = match std::fs::read(&p) { Ok(b) => task_cmd(&b), Err(_) => prev.get(&k).cloned() };
        if let Some(c) = c { m.insert(k, c); }
    }
    m
}

/// полный путь к программе из команды автозапуска
pub(super) fn target(cmd: &str) -> String {
    let c = cmd.trim().trim_start_matches(r"\??\");
    let mut e = super::startup::exe_of(c).trim_matches('"').to_string();
    if e.to_lowercase().starts_with(r"\systemroot\") { e = format!(r"{}\{}", windir().display(), &e[12..]); }
    if e.to_lowercase().starts_with(r"system32\") { e = windir().join(&e).to_string_lossy().into_owned(); }
    if !e.contains('\\') {
        for d in [windir().join("System32"), windir(), windir().join(r"System32\WindowsPowerShell\v1.0")] {
            for n in [e.clone(), format!("{e}.exe")] { let p = d.join(&n); if p.is_file() { return p.to_string_lossy().into_owned(); } }
        }
    }
    e
}

/// чью программу запускает запись. В некоторых значениях их несколько: важна первая незнакомая
fn culprit(k: &(Place, String), c: &str) -> String {
    match k.0 {
        // в папке автозагрузки значение — уже готовый путь
        Place::Folder => c.to_string(),
        Place::Extension => EXTENSION.into(),
        Place::Value if k.1.ends_with("Userinit") || k.1.ends_with("Shell") => pick(c.split(',')),
        Place::Value if k.1.ends_with("AppInit_DLLs") => pick(c.split([',', ' '])),
        _ => target(c),
    }
}
fn pick<'a>(v: impl Iterator<Item = &'a str>) -> String {
    let v: Vec<String> = v.map(str::trim).filter(|s| !s.is_empty()).map(target).collect();
    v.iter().find(|e| !trusted(e)).or(v.first()).cloned().unwrap_or_default()
}

const SEP: char = '\u{1}';
fn known() -> Option<Starts> {
    const P: [Place; 12] = [Place::UserPolicy, Place::Policy, Place::Value, Place::Extension, Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once, Place::Folder, Place::Service, Place::Task];
    let v = reg_multi(HKLM, REG, "Starts");
    (!v.is_empty()).then(|| v.iter().filter_map(|l| { let mut i = l.splitn(3, SEP); let p = i.next()?; Some(((*P.iter().find(|x| format!("{x:?}") == p)?, i.next()?.to_string()), i.next()?.to_string())) }).collect())
}
fn remember(m: &Starts) { reg_set_multi(HKLM, REG, "Starts", &m.iter().map(|(k, c)| format!("{:?}{SEP}{}{SEP}{c}", k.0, k.1)).collect::<Vec<_>>()); }

/// вернуть как было: новую запись убрать, изменённую — восстановить. То, что было до Guard, не удаляется никогда
fn undo(k: &(Place, String), was: Option<&String>) -> bool {
    match k.0 {
        Place::Folder => was.is_some() || take(&k.1).is_ok(),
        // служба может быть заморожена и на «стоп» не ответит, поэтому только удаляем запись
        Place::Service => match was {
            Some(c) => reg_set_text(HKLM, &format!(r"SYSTEM\CurrentControlSet\Services\{}", k.1), "ImagePath", c, true),
            None => run_capture("sc.exe", &["delete", &k.1]).is_some_and(|r| r.0 == 0),
        },
        Place::Task => {
            let t = format!(r"\{}", k.1);
            // прежнего текста задания уже нет: выключаем, чтобы человек мог поправить его сам
            let a: &[&str] = if was.is_some() { &["/change", "/disable", "/tn", &t] } else { &["/delete", "/f", "/tn", &t] };
            run_capture("schtasks.exe", a).is_some_and(|r| r.0 == 0)
        }
        Place::Value => {
            let Some(i) = (0..values().len()).find(|i| value_id(*i) == k.1) else { return false };
            let v = values()[i];
            match was.map(|w| w.as_str()).or(v.3) { Some(c) => reg_set_text(v.0, v.1, v.2, c, c.contains('%')), None => reg_delete_value(v.0, v.1, v.2) }
        }
        Place::Extension => {
            let Some((path, name)) = k.1.rsplit_once('\\') else { return false };
            let (root, path) = match path.strip_prefix(r"HKLM\") { Some(p) => (HKLM, p), None => (HKCU, path.trim_start_matches(r"HKCU\")) };
            match was { Some(c) => reg_set_str(root, path, name, c), None => reg_delete_value(root, path, name) }
        }
        p => { let (root, path) = p.key().unwrap(); match was { Some(c) => reg_set_text(root, path, &k.1, c, c.contains('%')), /* записи уже нет — тоже готово */ None => reg_delete_value(root, path, &k.1) || !reg_values(root, path).iter().any(|v| v.0 == k.1) } }
    }
}

// ------------------------------------------------------------------ карантин

fn vault() -> PathBuf { PathBuf::from(system_dir(&FOLDERID_ProgramData, "ProgramData")).join(if cfg!(test) { r"MimiOS\QuarantineTest" } else { r"MimiOS\Quarantine" }) }

/// в карантине: имя файла, откуда взят
pub fn jailed() -> Vec<(String, String)> {
    reg_multi(HKLM, REG, "Quarantine").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}
fn save_jailed(v: &[(String, String)]) { reg_set_multi(HKLM, REG, "Quarantine", &v.iter().map(|(a, b)| format!("{a}|{b}")).collect::<Vec<_>>()); }

fn carry(a: &Path, b: &Path) -> std::io::Result<()> {
    if std::fs::rename(a, b).is_ok() { return Ok(()); }
    std::fs::copy(a, b)?;
    std::fs::remove_file(a).inspect_err(|_| { let _ = std::fs::remove_file(b); })
}

/// где файл или папка лежат на самом деле, если по дороге есть ссылки
fn real(p: &Path) -> Option<String> { std::fs::canonicalize(p).ok().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()) }

/// у Guard высшие права, у вируса — нет: по подставленной ссылке он не должен дотянуться до чужих папок
fn straight(p: &Path) -> bool {
    let Some(r) = real(p) else { return false };
    let (r, a) = (r.to_lowercase(), p.to_string_lossy().to_lowercase());
    [windir().to_string_lossy().into_owned(), system_dir(&FOLDERID_ProgramFiles, "ProgramFiles"), system_dir(&FOLDERID_ProgramFilesX86, "ProgramFiles(x86)"), system_dir(&FOLDERID_ProgramData, "ProgramData")].iter().filter(|d| !d.is_empty()).all(|d| { let d = format!(r"{}\", d.to_lowercase()); !format!(r"{r}\").starts_with(&d) || a.starts_with(&d) && r == a })
}

/// папка карантина, куда пишет только администратор
fn open_vault() -> std::io::Result<PathBuf> {
    let d = vault();
    std::fs::create_dir_all(&d)?;
    let bad = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    if !straight(&d) { return Err(bad()); }
    let s = d.to_string_lossy().into_owned();
    for a in [vec![s.as_str(), "/setowner", "*S-1-5-32-544", "/q"], vec![s.as_str(), "/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F", "/q"]] {
        if run_capture("icacls.exe", &a).is_none_or(|r| r.0 != 0) { return Err(bad()); }
    }
    Ok(d)
}

/// убрать файл в карантин: с чужим расширением он не запускается
fn take(file: &str) -> std::io::Result<()> {
    let f = Path::new(file);
    if !std::fs::symlink_metadata(f)?.is_file() || !straight(f) { return Err(std::io::ErrorKind::PermissionDenied.into()); }
    let d = open_vault()?;
    let name = format!("{:08x}{:08x}.locked", rand_u32(), rand_u32());
    carry(Path::new(file), &d.join(&name))?;
    let mut v = jailed();
    v.push((name, file.to_string()));
    save_jailed(&v);
    Ok(())
}

pub fn give_back(name: &str) -> Result<(), String> {
    // без прав файл вернулся бы, а запись о нём осталась
    if !is_admin() && !cfg!(test) { return Err("Не получилось: нужны права администратора".into()); }
    let mut v = jailed();
    let Some(i) = v.iter().position(|a| a.0 == name) else { return Err("Файла уже нет в карантине".into()) };
    let to = PathBuf::from(&v[i].1);
    if to.exists() { return Err("На прежнем месте уже есть другой файл".into()); }
    // папку могли подменить ссылкой, пока файл лежал в карантине
    let near = to.ancestors().skip(1).find(|d| d.exists());
    if !near.is_some_and(straight) { return Err("Прежняя папка изменилась, возвращать туда небезопасно".into()); }
    if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(d); }
    carry(&vault().join(name), &to).map_err(|_| "Не получилось вернуть файл".to_string())?;
    v.remove(i);
    save_jailed(&v);
    Ok(())
}

// ------------------------------------------------------------------ случаи

#[derive(Clone, Debug, PartialEq)]
pub enum Why { Loot(Loot), Swap { safe: bool }, Start { place: Place, name: String, was: Option<String>, now: String } }

#[derive(Clone, Debug)]
pub struct Case { pub id: u64, pub exe: String, pub why: Why, pub frozen: Vec<Pid> }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict { Allow, Undo, Kill, Jail }

impl Case {
    pub fn name(&self) -> String { self.exe.rsplit('\\').next().unwrap_or("").to_string() }
    pub fn text(&self) -> String { match &self.why { Why::Loot(l) => l.what().into(),
        Why::Swap { safe: true } => "подменяет адрес кошелька в буфере обмена. Mimi вернула твой адрес, но сверь его перед переводом".into(),
        Why::Swap { safe: false } => "похоже, подменяет адрес кошелька в буфере обмена. Mimi очистила буфер: деньги пока не переводи".into(),
        Why::Start { place, .. } => place.what().into() } }
    /// powershell.exe и подобные — часть Windows, их файл трогать нельзя
    pub fn can_jail(&self) -> bool {
        !self.shared() && Path::new(&self.exe).is_file() && straight(Path::new(&self.exe))
    }
    pub fn autostart(&self) -> bool { matches!(self.why, Why::Start { .. }) }
    /// общая программа вроде powershell.exe: виновата не она, а тот, кто её запустил
    pub fn shared(&self) -> bool { hands(&self.exe) || genuine(&self.exe) }
    /// файла за вопросом нет: запись в реестре или программа, которую не удалось узнать
    pub fn nameless(&self) -> bool { !self.exe.contains('\\') }
    /// настоящая программа Windows не из тех, что выполняют команды: внутри чужой код
    pub fn hollow(&self) -> bool { !hands(&self.exe) && genuine(&self.exe) }
    /// останавливать нечего: только сама запись
    pub fn only_entry(&self) -> bool { self.autostart() && self.frozen.is_empty() && !self.can_jail() }
}

static CASES: Mutex<Vec<Case>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
/// процессы powershell и подобных, которым разрешили работать до закрытия
static PASS: Mutex<Vec<Pid>> = Mutex::new(Vec::new());
/// останавливаем прямо сейчас, вопроса ещё нет
static HOLD: Mutex<Vec<Pid>> = Mutex::new(Vec::new());

pub fn cases() -> Vec<Case> { CASES.lock().map(|c| c.clone()).unwrap_or_default() }

/// замороженные переживают перезапуск оболочки: новая оболочка их разморозит и начнёт следить заново
fn note_frozen() {
    let mut l: Vec<Pid> = CASES.lock().map(|c| c.iter().flat_map(|c| c.frozen.clone()).collect()).unwrap_or_default();
    if let Ok(h) = HOLD.lock() { l.extend(h.iter()); }
    save_pids(HKLM, "Frozen", &l);
}

fn journal(s: &str) {
    let t = local_time();
    let mut v = reg_multi(HKLM, REG, "Journal");
    v.insert(0, format!("{:02}.{:02} {:02}:{:02}|{s}", t.wDay, t.wMonth, t.wHour, t.wMinute));
    v.truncate(40);
    reg_set_multi(HKLM, REG, "Journal", &v);
}
/// журнал: когда, что
pub fn log_lines() -> Vec<(String, String)> { reg_multi(HKLM, REG, "Journal").iter().filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect() }

/// заморозить и сразу записать это: упадёт оболочка — новая разморозит. Лишняя разморозка безвредна
fn hold(v: Vec<Pid>) -> Vec<Pid> {
    if v.is_empty() { return v; }
    // дольше ждать нельзя: программа в это время работает. У подозрительной берём только текст
    let_go(&v, 150, || set_clipboard(&clipboard_text().unwrap_or_default()));
    if let Ok(mut h) = HOLD.lock() { h.extend(&v); }
    note_frozen();
    v.into_iter().filter(|p| freeze(*p)).collect()
}
/// программа, которую сейчас остановят, последней положила что-то в буфер обмена или держит его открытым: забрать его себе, иначе никто не сможет копировать.
/// Обычно это не так, и проверка ничего не стоит. false — за ms миллисекунд не вышло
fn let_go(v: &[Pid], ms: u64, take: impl FnOnce() -> bool + Send + 'static) -> bool {
    use windows_sys::Win32::System::DataExchange::{GetClipboardOwner, GetOpenClipboardWindow};
    let theirs = |h: HWND| { let mut id = 0; unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(h, &mut id); } v.iter().any(|p| p.id == id) };
    if !unsafe { theirs(GetClipboardOwner()) || theirs(GetOpenClipboardWindow()) } { return true; }
    let (tx, rx) = channel();
    std::thread::spawn(move || { let _ = tx.send(take()); });
    rx.recv_timeout(std::time::Duration::from_millis(ms)).unwrap_or(false)
}

/// Что остановил человек. Записано в HKCU, потому что Монитор бывает и без прав. По самим процессам этого не узнать:
/// программы из Microsoft Store Windows усыпляет сама, а остановленный дважды надо и отпускать дважды
fn paused() -> Vec<Pid> { pids_at(HKCU, "Paused") }

/// номера всего, что сейчас остановлено: человеком или самим Guard
pub fn stopped() -> Vec<u32> { [paused(), pids_at(HKLM, "Frozen"), pids_at(HKLM, "Left")].concat().iter().map(|p| p.id).collect() }

/// процессы программы, запущенные прямо сейчас
fn running(exe: &str) -> Vec<Pid> {
    let exe = exe.to_lowercase();
    all().iter().filter(|p| p.0 != std::process::id() && p.2.to_lowercase() == exe).filter_map(|p| pid(p.0)).collect()
}

/// остановленное самим Guard Монитор не трогает: иначе это обход защиты
fn held(v: &[Pid]) -> Result<(), &'static str> {
    let by = |name| pids_at(HKLM, name).iter().any(|p| v.contains(p));
    if by("Frozen") { return Err("Программу остановил Mimi Guard. Ответьте на его вопрос."); }
    if by("Left") { return Err("Mimi Guard остановил эту программу, но завершить её нельзя. Перезагрузите компьютер."); }
    Ok(())
}

fn refused(why: &'static str) -> Result<(), &'static str> { Err(if is_admin() { why } else { "Не получилось: нужны права администратора." }) }

/// остановить программу по просьбе человека (Mimi Monitor): либо все её процессы, либо ни одного. Ошибка — текст для него же
pub fn pause(exe: &str) -> Result<(), &'static str> {
    const NO: &str = "Не получилось: программа не даёт себя остановить.";
    let (old, mut v) = (paused(), running(exe));
    if v.is_empty() { return Err("Программа уже закрылась."); }
    held(&v)?;
    v.retain(|p| !old.contains(p));
    if v.iter().any(|p| with_proc(*p, |_| ()).is_none() && alive(*p)) { return refused(NO); }
    if !let_go(&v, 2000, clipboard_adopt) { return Err("Эта программа держит буфер обмена. Скопируйте что-нибудь в другой и попробуйте снова."); }
    // запись раньше остановки: оборвётся посередине — разморозить всё равно будет можно
    if !save_pids(HKCU, "Paused", &[&old[..], &v].concat()) { return Err("Не получилось: Windows не даёт сохранить, что заморожено."); }
    let done: Vec<Pid> = v.iter().copied().take_while(|p| freeze(*p) || !alive(*p)).collect();
    if done.len() == v.len() { return Ok(()); }
    done.iter().for_each(|p| thaw(*p));
    save_pids(HKCU, "Paused", &old);
    refused(NO)
}

/// вернуть к работе то, что остановил человек. Новые копии программы не заморожены, их не трогаем
pub fn resume(exe: &str) -> Result<(), &'static str> {
    let (mut left, v) = (paused(), running(exe));
    held(&v)?;
    left.retain(|p| !v.contains(p) || with_proc(*p, |h| unsafe { NtResumeProcess(h) } >= 0) != Some(true));
    save_pids(HKCU, "Paused", &left);
    if left.iter().any(|p| v.contains(p) && alive(*p)) { refused("Не получилось разморозить программу.") } else { Ok(()) }
}

fn unhold() { if let Ok(mut h) = HOLD.lock() { h.clear(); } note_frozen(); }

/// разморозить всё, что осталось от прошлой оболочки
fn thaw_left() {
    let v = pids_at(HKLM, "Frozen");
    if v.is_empty() { return; }
    for p in v { thaw(p); }
    save_pids(HKLM, "Frozen", &[]);
}

/// номер включения: выключили — начатая работа не должна ничего заморозить
static GEN: AtomicU64 = AtomicU64::new(0);
fn live(gen: u64) -> bool { GEN.load(Ordering::SeqCst) == gen }

fn open_case(gen: u64, exe: String, why: Why, frozen: Vec<Pid>) {
    let c = Case { id: NEXT.fetch_add(1, Ordering::SeqCst), exe, why, frozen };
    let s = format!("{} {}", c.name(), c.text());
    {
        let Ok(mut v) = CASES.lock() else { return };
        // Guard выключили, пока мы разбирались
        if !live(gen) { drop(v); c.frozen.iter().for_each(|p| thaw(*p)); unhold(); return; }
        // запись поменяли ещё раз, пока вопрос висит: помним самое первое значение
        let key = |w: &Why| match w { Why::Start { place, name, .. } => Some((*place, name.clone())), _ => None };
        if let Some(o) = v.iter_mut().find(|o| key(&o.why).is_some() && key(&o.why) == key(&c.why)) {
            o.exe = c.exe; o.why = c.why; o.frozen.extend(c.frozen);
        } else { v.push(c); }
    }
    unhold();
    journal(&s);
    wake();
}

/// решение человека. Ошибка — текст для него же
pub fn decide(id: u64, v: Verdict) -> Result<(), String> {
    let (c, more) = {
        let mut g = CASES.lock().map_err(|_| "Сбой Guard")?;
        let Some(i) = g.iter().position(|c| c.id == id) else { return Ok(()) };
        let c = g.remove(i);
        // решение о самой программе закрывает и остальные вопросы о ней
        let same = |o: &Case| v != Verdict::Undo && !c.shared() && !c.nameless() && o.exe.eq_ignore_ascii_case(&c.exe);
        let more: Vec<Case> = g.iter().filter(|o| same(o)).cloned().collect();
        g.retain(|o| !same(o));
        (c, more)
    };
    let mut r = Ok(());
    for c in std::iter::once(&c).chain(&more) {
        let Why::Start { place, name, was, now } = &c.why else { continue };
        let ok = v != Verdict::Allow && undo(&(*place, name.clone()), was.as_ref());
        if v != Verdict::Allow && !ok { r = Err("Не получилось убрать запись из автозапуска".into()); }
        // то, что осталось, считается решённым: иначе один и тот же вопрос вернётся сразу же
        let stays = !ok || *place == Place::Task && was.is_some();
        if stays { if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Settled((*place, name.clone()), now.clone())); } } }
    }
    let mut nobody = false;
    let frozen: Vec<Pid> = std::iter::once(&c).chain(&more).flat_map(|c| c.frozen.clone()).collect();
    match v {
        Verdict::Allow => {
            // powershell и подобным навсегда не разрешаем: завтра та же программа выполнит чужую команду
            if c.nameless() {} else if !c.shared() { allow(&c.exe); } else if let Ok(mut g) = PASS.lock() { g.extend(&frozen); }
            frozen.iter().for_each(|p| thaw(*p));
        }
        Verdict::Undo => frozen.iter().for_each(|p| thaw(*p)),
        Verdict::Kill | Verdict::Jail => {
            // за время вопроса программу могли запустить ещё раз
            let mut all = frozen.clone();
            if !c.shared() && !c.nameless() { all.extend(family(None, &c.exe)); all.extend(twins(&c.exe)); }
            nobody = all.is_empty() && !c.autostart();
            // сначала остановить всех, потом завершать: иначе один сторож перезапустит другого
            all.iter().filter(|p| !frozen.contains(p)).for_each(|p| { freeze(*p); });
            let left: Vec<Pid> = all.iter().copied().filter(|p| !finish(*p)).collect();
            if !left.is_empty() {
                r = Err("Программа объявила себя частью Windows: завершить её нельзя, компьютер упадёт. Она осталась замороженной. Перезагрузи компьютер".into());
                // отдельно от «Frozen»: оттуда новая оболочка всё размораживает
                save_pids(HKLM, "Left", &[pids_at(HKLM, "Left"), left].concat());
            }
            if v == Verdict::Jail && c.can_jail() && take(&c.exe).is_err() { r = Err("Программа остановлена, но её файл занят и остался на месте".into()); }
        }
    }
    journal(&format!("{}: {}{}", c.name(), match v { Verdict::Allow => "разрешено", Verdict::Undo => "автозапуск отменён", Verdict::Kill if nobody => "останавливать уже некого", Verdict::Kill => "остановлено", Verdict::Jail => "в карантине" }, if r.is_err() { " (не полностью)" } else { "" }));
    note_frozen();
    if RUNNING.load(Ordering::SeqCst) { canaries(true); }
    // список автозапуска запоминается уже с этим решением
    if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Starts); } }
    r
}

// ------------------------------------------------------------------ наблюдение

enum Ev { File(u32, u64, String), Spoiled(u32, u64, String), Settled((Place, String), String), Starts, Stop }

static RUNNING: AtomicBool = AtomicBool::new(false);
static SESSION: AtomicU64 = AtomicU64::new(0);
static SINK: Mutex<Option<Sender<Ev>>> = Mutex::new(None);
static WAKE: OnceLock<fn()> = OnceLock::new();

fn wake() { if let Some(f) = WAKE.get() { f(); } }

#[repr(C)]
struct Props { p: EVENT_TRACE_PROPERTIES, name: [u16; 64] }

fn props() -> Box<Props> {
    let mut b: Box<Props> = Box::new(unsafe { std::mem::zeroed() });
    b.p.Wnode.BufferSize = std::mem::size_of::<Props>() as u32;
    b.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    b.p.Wnode.ClientContext = 1;
    b.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    b.p.BufferSize = 64;
    b.p.MinimumBuffers = 8;
    b.p.MaximumBuffers = 64;
    b.p.FlushTimer = 1;
    b.p.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    b
}

/// событие «файл открыт» (12): Irp, FileObject, поток, параметры, атрибуты, доступ, имя
fn opened(b: &[u8]) -> Option<&[u16]> {
    let n = b.get(32..)?;
    if n.as_ptr() as usize % 2 != 0 { return None; }
    let w = unsafe { std::slice::from_raw_parts(n.as_ptr() as *const u16, n.len() / 2) };
    Some(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}

/// дешёвый отсев без выделения памяти: файлов открываются тысячи в секунду
fn maybe(w: &[u16]) -> bool {
    let i = w.iter().rposition(|c| *c == b'\\' as u16).map(|i| i + 1).unwrap_or(0);
    let n = &w[i..];
    let is = |s: &str| n.len() == s.len() && n.iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b);
    let end = |s: &str| n.len() >= s.len() && n[n.len() - s.len()..].iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b);
    match n.len() {
        0 => false,
        7..=23 if ["!mimi guard.docx", "!mimi guard.xlsx", "!mimi guard.jpg", "ya passman data", "ya credit cards", "login data", "login data for account", "cookies", "web data", "local state", "logins.json", "key4.db", "cookies.sqlite", "key_data", "key_datas", "key_data0", "key_data1", "config.vdf"].iter().any(|s| is(s)) => true,
        _ => {
            if end(".ldb") || end(".log") || n.len() > 4 && n[0] | 32 == b's' as u16 && n[1] | 32 == b's' as u16 && n[2] | 32 == b'f' as u16 { return true; }
            if n.len() == 17 && n[16] | 32 == b's' as u16 && n[..16].iter().all(|c| *c < 128 && (*c as u8).is_ascii_hexdigit()) { return true; }
            let find = |s: &str| w.windows(s.len()).any(|x| x.iter().zip(s.bytes()).all(|(a, b)| *a < 128 && (*a as u8).to_ascii_lowercase() == b));
            // почти все файлы не из AppData: дальше первой проверки дело обычно не идёт
            find("\\appdata\\") && PLACES.iter().any(|x| end(x.1) && find(x.0))
        }
    }
}

unsafe extern "system" fn on_event(r: *mut EVENT_RECORD) {
    let r = &*r;
    if r.EventHeader.EventDescriptor.Id != 12 || r.UserData.is_null() { return; }
    let id = r.EventHeader.ProcessId;
    if id <= 4 || id == std::process::id() { return; }
    let b = std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize);
    let Some(w) = opened(b) else { return };
    if !maybe(w) { return; }
    let p = String::from_utf16_lossy(w);
    if loot(&p).is_none() { return; }
    if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::File(id, r.EventHeader.TimeStamp as u64, p)); } }
}

fn trace_on() -> bool {
    let name = wide(NAME);
    unsafe {
        ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
        let mut s = CONTROLTRACE_HANDLE { Value: 0 };
        if StartTraceW(&mut s, name.as_ptr(), &mut props().p) != 0 { return false; }
        // только событие 12, остальные Windows отбрасывает сама
        let f = [1u8, 0, 1, 0, 12, 0];
        let mut d = EVENT_FILTER_DESCRIPTOR { Ptr: f.as_ptr() as u64, Size: f.len() as u32, Type: EVENT_FILTER_TYPE_EVENT_ID };
        let mut p: ENABLE_TRACE_PARAMETERS = std::mem::zeroed();
        p.Version = 2;
        p.EnableFilterDesc = &mut d;
        p.FilterDescCount = 1;
        if EnableTraceEx2(s, &KFILE, EVENT_CONTROL_CODE_ENABLE_PROVIDER, 4, 0x80, 0, 0, &p) != 0 {
            ControlTraceW(s, std::ptr::null(), &mut props().p, EVENT_TRACE_CONTROL_STOP);
            return false;
        }
        SESSION.store(s.Value, Ordering::SeqCst);
    }
    std::thread::spawn(|| unsafe {
        urgent();
        let mut name = wide(NAME);
        let mut l: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        l.LoggerName = name.as_mut_ptr();
        l.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        l.Anonymous2.EventRecordCallback = Some(on_event);
        let h = OpenTraceW(&mut l);
        if h.Value != u64::MAX { ProcessTrace(&h, 1, std::ptr::null(), std::ptr::null()); CloseTrace(h); }
    });
    // сама Windows отдаёт события раз в секунду — для заморозки это поздно
    let me = SESSION.load(Ordering::SeqCst);
    std::thread::spawn(move || {
        urgent();
        while RUNNING.load(Ordering::Relaxed) && SESSION.load(Ordering::Relaxed) == me {
            std::thread::sleep(std::time::Duration::from_millis(15));
            unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: me }, std::ptr::null(), &mut props().p, EVENT_TRACE_CONTROL_FLUSH); }
        }
    });
    true
}

// время события — обычное время Windows (без RAW_TIMESTAMP): по нему видно, тот ли ещё процесс с этим номером

/// ждать изменений автозапуска: реестр и папки сами сообщают о них
fn watch_starts(gen: u64, tx: Sender<Ev>) {
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Registry::*;
    std::thread::spawn(move || unsafe {
        // раздел могут удалить и создать заново, а каких-то ещё нет: пустые открываем снова, как только появятся
        struct Eye { root: HKEY, path: String, sub: i32, what: u32, key: HKEY, ev: HANDLE }
        impl Eye {
            unsafe fn arm(&mut self) -> bool {
                for _ in 0..2 {
                    if self.key.is_null() { match reg_open(self.root, &self.path, false) { Some(k) => self.key = k, None => return false } }
                    if RegNotifyChangeKeyValue(self.key, self.sub, self.what, self.ev, 1) == 0 { return true; }
                    reg_close(self.key);
                    self.key = std::ptr::null_mut();
                }
                false
            }
        }
        let mut keys: Vec<Eye> = Vec::new();
        let mut add = |root: HKEY, path: &str, sub: i32, what: u32| keys.push(Eye { root, path: path.into(), sub, what, key: std::ptr::null_mut(), ev: CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        const ANY: u32 = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        for p in [Place::UserRun, Place::UserOnce, Place::Run, Place::Run32, Place::Once] {
            let (r, k) = p.key().unwrap();
            add(r, k, 0, ANY);
        }
        let mut one: Vec<(HKEY, &str)> = values().iter().map(|v| (v.0, v.1)).collect();
        one.dedup();
        for (r, k) in one { add(r, k, 0, ANY); }
        // самих ключей политик может ещё не быть, поэтому следим за ветками целиком: меняются они редко
        for r in [HKLM, HKCU] { for k in [r"SOFTWARE\Policies", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies"] { add(r, k, 1, ANY); } }
        add(HKLM, r"SYSTEM\CurrentControlSet\Services", 0, REG_NOTIFY_CHANGE_NAME);
        for k in &mut keys { k.arm(); }
        let mut hs: Vec<HANDLE> = keys.iter().map(|k| k.ev).collect();
        let nk = hs.len();
        for (d, sub) in [(folders()[0].clone(), 0), (folders()[1].clone(), 0), (tasks_dir(), 1)] {
            let h = FindFirstChangeNotificationW(wide(&d.to_string_lossy()).as_ptr(), sub, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE);
            if h != INVALID_HANDLE_VALUE { hs.push(h); }
        }
        while live(gen) {
            let r = WaitForMultipleObjects(hs.len() as u32, hs.as_ptr(), 0, 1000);
            if r == WAIT_FAILED { break; }
            let mut news = r != WAIT_TIMEOUT;
            if news { let i = (r - WAIT_OBJECT_0) as usize; if i < nk { keys[i].arm(); } else { FindNextChangeNotification(hs[i]); } }
            for k in keys.iter_mut().filter(|k| k.key.is_null()) { news |= k.arm(); }
            if news && tx.send(Ev::Starts).is_err() { break; }
        }
        for (i, h) in hs.iter().enumerate() { if i < nk { CloseHandle(*h); } else { FindCloseChangeNotification(*h); } }
        for k in keys { if !k.key.is_null() { reg_close(k.key); } }
    });
}

/// приманку открыли. Читать её можно, портить нельзя: секунду смотрим, что с ней станет
fn watch_bait(gen: u64, id: u32, at: u64, path: String) {
    static BUSY: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let Some(exe) = super::procs::exe_path(id) else { return };
    if !may_freeze(id, &exe) || trusted(&exe) { return; }
    { let Ok(mut b) = BUSY.lock() else { return }; if b.contains(&id) { return; } b.push(id); }
    std::thread::spawn(move || {
        urgent();
        for _ in 0..50 {
            if !live(gen) { break; }
            if spoiled() { if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Spoiled(id, at, path)); } } break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if let Ok(mut b) = BUSY.lock() { b.retain(|x| *x != id); }
    });
}

/// кто-то открыл чужие секреты
fn on_file(gen: u64, id: u32, at: u64, path: &str) {
    if !live(gen) { return; }
    let Some(l) = loot(path) else { return };
    let Some(exe) = super::procs::exe_path(id) else { return };
    // в комнате Mimi свой надзор и приманки, а вопрос Guard остался бы на другом столе, которого человек не видит
    if crate::room::inside_room(id, path) { return; }
    let odd = hollow(id, &exe);
    if id == std::process::id() || !odd && !may_freeze(id, &exe) { return; }
    let Some(p) = pid(id) else { return };
    // тот процесс уже закрылся, а номер достался другому
    if p.born > at { return; }
    if CASES.lock().map(|c| c.iter().any(|c| c.frozen.contains(&p))).unwrap_or(false) || PASS.lock().map(|g| g.contains(&p)).unwrap_or(false) { return; }
    // браузер читает свои пароли постоянно: знакомого не трогаем совсем
    if !odd && seen(&exe).is_some() && trusted(&exe) { return; }
    // сначала остановить, потом разбираться: проверка подписи занимает время
    let mut fr = hold(vec![p]);
    if !odd && trusted(&exe) { fr.iter().for_each(|p| thaw(*p)); unhold(); return; }
    // остановить не вышло: программа закрылась или не подпускает к себе. Молчать об этом нельзя, пароли она уже могла прочитать
    if !fr.is_empty() { fr.extend(hold(family(Some(id), &exe).into_iter().filter(|q| *q != p).collect())); }
    let common = odd || hands(&exe);
    // программу уже спрашивали: добавить к тому же вопросу
    if join(&exe, &fr, !common || fr.is_empty()) { return; }
    open_case(gen, exe, Why::Loot(l), fr);
}

/// base — принятые записи: что было до Guard и что одобрено. Записи, о которых спрашиваем, туда не попадают, поэтому прежнее значение не теряется
fn on_starts(gen: u64, base: &mut Starts) {
    if !live(gen) { return; }
    // что прописала себе программа из комнаты, исчезнет вместе с комнатой: посмотрим после неё
    if crate::room::busy() {
        static LATER: AtomicBool = AtomicBool::new(false);
        if !LATER.swap(true, Ordering::SeqCst) {
            std::thread::spawn(|| {
                while crate::room::busy() { std::thread::sleep(std::time::Duration::from_secs(2)); }
                LATER.store(false, Ordering::SeqCst);
                if let Ok(g) = SINK.lock() { if let Some(s) = g.as_ref() { let _ = s.send(Ev::Starts); } }
            });
        }
        return;
    }
    // обход служб и заданий долгий, спешить с ним незачем
    let slow = Prio::set(THREAD_PRIORITY_NORMAL);
    let new = starts(base);
    drop(slow);
    let was_base = base.clone();
    let asked: Vec<(Place, String, String)> = cases().into_iter().filter_map(|c| match c.why { Why::Start { place, name, now, .. } => Some((place, name, now)), _ => None }).collect();
    base.retain(|k, _| new.contains_key(k) || asked.iter().any(|a| a.0 == k.0 && a.1 == k.1));
    for (k, c) in &new {
        if base.get(k) == Some(c) || asked.iter().any(|a| a.0 == k.0 && a.1 == k.1 && a.2 == *c) { continue; }
        let exe = culprit(k, c);
        if if k.0 == Place::Extension { from_store(c) } else { trusted(&exe) } { base.insert(k.clone(), c.clone()); continue; }
        // powershell и подобные запущены у многих: чужих не трогаем
        let fr = if hands(&exe) || k.0 == Place::Extension { Vec::new() } else { hold(family(None, &exe)) };
        open_case(gen, exe, Why::Start { place: k.0, name: k.1.clone(), was: base.get(k).cloned(), now: c.clone() }, fr);
    }
    if *base != was_base || known().is_none() { save_base(gen, base); }
}

/// под тем же замком, под которым stop() стирает список
fn save_base(gen: u64, base: &Starts) { if let Ok(_g) = CASES.lock() { if live(gen) { remember(base); } } }

/// поддельные профили: появляются, только если такого браузера на компьютере нет
fn decoys(on: bool) {
    let root = PathBuf::from(env("LOCALAPPDATA"));
    for d in DECOYS.into_iter().chain([OLD_DECOY]) {
        let (dir, mark) = (root.join(d), root.join(d).join(".mimi guard"));
        if on {
            // своя приманка прежней версии дополняется, чужая папка остаётся как есть
            if d == OLD_DECOY || dir.exists() && !mark.is_file() { continue; }
            if std::fs::create_dir_all(dir.join(BAIT[3]).parent().unwrap()).is_err() { continue; }
            let _ = std::fs::write(&mark, "Приманка Mimi Guard. Удалится сама, если выключить Guard.");
            let mut db = b"SQLite format 3\0".to_vec();
            db.resize(4096, 0);
            for f in &BAIT[..2] { let _ = std::fs::write(dir.join(f), &db); }
            let _ = std::fs::write(dir.join(BAIT[2]), "{}");
            let _ = std::fs::write(dir.join(BAIT[3]), [0u8; 512]);
        }
        if (!on || d == OLD_DECOY) && mark.is_file() {
            // только своё: папку настоящего браузера не трогаем
            for f in BAIT.into_iter().chain([".mimi guard"]) { let _ = std::fs::remove_file(dir.join(f)); }
            // пустые папки до самого корня; непустая не удалится
            for f in dir.join(BAIT[3]).ancestors().skip(1).take_while(|f| *f != root) { let _ = std::fs::remove_dir(f); }
        }
    }
}

// ------------------------------------------------------------------ включение

pub fn enabled() -> bool { reg_dword(HKLM, REG, "On") == Some(1) }
/// нужны права администратора (Mimi Settings получает их от оболочки)
pub fn set_enabled(on: bool) -> bool { reg_set_dword(HKLM, REG, "On", on as u32) }

/// привести работу в соответствие с настройкой. notify вызывается из другого потока, когда появился вопрос
pub fn sync(notify: fn()) {
    let _ = WAKE.set(notify);
    if enabled() { start(); return; }
    if RUNNING.load(Ordering::SeqCst) { stop(); } else if is_admin() { thaw_left(); decoys(false); canaries(false); }
}

fn start() -> bool {
    if !is_admin() || RUNNING.swap(true, Ordering::SeqCst) { return false; }
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    thaw_left();
    debug_right();
    let (tx, rx) = channel();
    if let Ok(mut s) = SINK.lock() { *s = Some(tx.clone()); }
    decoys(true);
    canaries(true);
    if !trace_on() { log("guard: ETW не запустился"); }
    watch_starts(gen, tx);
    std::thread::spawn(move || {
        unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2); }
        urgent();
        // в первый раз всё имеющееся считается своим; потом сравнивается и то, что появилось без Guard
        let mut base = known().unwrap_or_else(|| starts(&Starts::new()));
        on_starts(gen, &mut base);
        while let Ok(e) = rx.recv() {
            let mut again = false;
            let mut next = Some(e);
            // запись появляется в несколько шагов; заодно не читаем всё на каждое изменение
            let mut end = None;
            while let Some(e) = next {
                if !live(gen) { return; }
                match e {
                    Ev::File(id, at, p) if loot(&p) == Some(Loot::Bait) => watch_bait(gen, id, at, p),
                    Ev::File(id, at, p) | Ev::Spoiled(id, at, p) => on_file(gen, id, at, &p),
                    Ev::Settled(k, c) => { base.insert(k, c); save_base(gen, &base); }
                    Ev::Starts => { again = true; end.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_millis(150)); }
                    Ev::Stop => return,
                }
                next = end.and_then(|t: std::time::Instant| rx.recv_timeout(t.saturating_duration_since(std::time::Instant::now())).ok());
            }
            if again { on_starts(gen, &mut base); }
        }
    });
    true
}

pub fn stop() {
    if !RUNNING.swap(false, Ordering::SeqCst) { return; }
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, wide(NAME).as_ptr(), &mut props().p, EVENT_TRACE_CONTROL_STOP); }
    if let Ok(mut s) = SINK.lock() { if let Some(s) = s.take() { let _ = s.send(Ev::Stop); } }
    if let Ok(mut c) = CASES.lock() {
        GEN.fetch_add(1, Ordering::SeqCst);
        for c in c.drain(..) { c.frozen.iter().for_each(|p| thaw(*p)); }
        // включат снова — отсчёт с нового списка
        reg_delete_value(HKLM, REG, "Starts");
    }
    note_frozen();
    decoys(false);
    canaries(false);
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn knows_the_loot() {
        let u = r"\Device\HarddiskVolume3\Users\Я\AppData";
        for (p, l) in [
            (r"\Local\Google\Chrome\User Data\Default\Login Data", Some(Loot::Browser)), (r"\Local\Microsoft\Edge\User Data\Profile 1\Network\Cookies", Some(Loot::Browser)),
            (r"\Roaming\Opera Software\Opera GX Stable\Login Data", Some(Loot::Browser)), (r"\Roaming\Mozilla\Firefox\Profiles\a.default\key4.db", Some(Loot::Browser)),
            (r"\Local\Kometa\User Data\Default\Login Data", Some(Loot::Decoy)), (r"\Local\Orbitum\User Data\Default\Local Extension Settings\nkbihfbeogaeaoehlefnkodbefgpgknn\000003.log", Some(Loot::Decoy)),
            (r"\Local\Google\Chrome\User Data\Default\Local Extension Settings\nkbihfbeogaeaoehlefnkodbefgpgknn\000005.ldb", Some(Loot::Wallet)), (r"\Local\Yandex\YandexBrowser\User Data\Default\Ya Passman Data", Some(Loot::Browser)),
            (r"\Roaming\FileZilla\recentservers.xml", Some(Loot::Server)), (r"\Local\Riot Games\Riot Client\Data\RiotGamesPrivateSettings.yaml", Some(Loot::Game)), (r"\Local\Steam\local.vdf", Some(Loot::Steam)),
            (r"\Roaming\atomic\Local Storage\leveldb\000003.log", Some(Loot::Wallet)), (r"\Roaming\Signal\sql\db.sqlite", Some(Loot::Chat)), (r"\Roaming\Telegram Desktop\tdata\D877F783D5D3EF8Cs", Some(Loot::Telegram)), (r"\Roaming\Bitwarden\data.json", Some(Loot::Vault)),
            (r"\Roaming\discordbot\Local State", None), (r"\Roaming\FileZilla\filezilla.xml", None), (r"\Local\MyGame\Local Extension Settings\a\000003.log", None), (r"\Roaming\Signal\logs\main.txt", None), (r"\Roaming\discord\Local Storage\leveldb\000005.ldb", Some(Loot::Discord)),
            (r"\Roaming\Telegram Desktop\tdata\key_datas", Some(Loot::Telegram)), (r"\Roaming\Exodus\exodus.wallet\seed.seco", Some(Loot::Wallet)),
            (r"\Local\Kometa\User Data", None), (r"\Local\Kometa\User Data\Default", None), (r"\Local\MyGame\Cookies", None), (r"\Local\MyGame\User Data\Default\Login Data", None), (r"\Roaming\game\debug.log", None), (r"\Local\Google\Chrome\User Data\Default\History", None),
        ] {
            let p = format!("{u}{p}");
            assert_eq!(loot(&p), l, "{p}");
            // быстрый отсев не должен терять то, что узнаёт точная проверка
            if l.is_some() { assert!(maybe(&p.encode_utf16().collect::<Vec<_>>()), "{p}"); }
        }
        for c in CANARIES { let p = format!(r"C:\Users\Я\Documents\{c}"); assert!(loot(&p) == Some(Loot::Bait) && maybe(&p.encode_utf16().collect::<Vec<_>>()), "{p}"); }
        assert_eq!(loot(r"C:\Program Files (x86)\Steam\config\config.vdf"), Some(Loot::Steam));
        assert!(!maybe(&r"C:\Windows\System32\kernel32.dll".encode_utf16().collect::<Vec<_>>()));
    }

    #[test]
    fn who_is_trusted() {
        let w = windir().to_string_lossy().into_owned();
        assert!(of_windows(&format!(r"{w}\explorer.exe")) && !of_windows(&format!(r"{w}\Temp\a.exe")) && !of_windows(&format!(r"{w}2\a.exe")) && !of_windows(&format!(r"{w}\..\a.exe")));
        assert!(!trusted(&format!(r"{w}\System32\cmd.exe")), "cmd выполняет чужие команды");
        let a = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"assets\conpty\OpenConsole.exe");
        assert!(signed(&a.to_string_lossy()));
        let me = std::env::current_exe().unwrap();
        assert!(!signed(&me.to_string_lossy()));
        // испорченный подписанный файл доверия не получает
        let bad = std::env::temp_dir().join("mimi_guard_bad.exe");
        let mut b = std::fs::read(&a).unwrap();
        let n = b.len() / 3; b[n] ^= 1;
        std::fs::write(&bad, b).unwrap();
        assert!(!signed(&bad.to_string_lossy()));
        std::fs::write(&bad, "abc").unwrap();
        assert_eq!(sha256(&bad).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(bad);
        assert!(!may_freeze(std::process::id(), r"C:\a.exe") && !may_freeze(4, "x") && !may_freeze(500, &format!(r"{w}\System32\lsass.exe")) && may_freeze(500, r"C:\a.exe"));
    }

    /// номер из записи мог достаться другой программе: такую запись не слушаем
    #[test]
    fn remembers_who_is_stopped() {
        let me = pid(std::process::id()).unwrap();
        assert!(alive(me) && !alive(Pid { id: me.id, born: 1 }));
        assert!(save_pids(HKCU, "Test", &[me, Pid { id: me.id, born: 1 }]));
        assert_eq!(pids_at(HKCU, "Test"), [me]);
        reg_delete_value(HKCU, REG, "Test");
    }

    #[test]
    fn swapped_wallets() {
        let (a, b) = ("0x52908400098527886E0F7030069857D2E4169EE7", "0x8617E340B3D01FA5F11F306F4090FD50E238070D");
        for (t, c) in [(a, Some("ETH")), ("1BoatSLRHtKNngkdXEeobR76b53LETtpyT", Some("BTC")), ("bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq", Some("BTC")), ("привет, как дела, что нового у тебя?", None),
            ("https://example.com/some/long/address", None), ("0x5290840009852788", None), ("C:\\Users\\Mimi\\Documents\\report.docx", None), ("", None)] { assert_eq!(coin(t), c, "{t}"); }
        let t0 = Instant::now();
        let c = |t: &str, ms: u64, owner| Copied { text: t.into(), at: t0 + Duration::from_millis(ms), owner, front: owner };
        let behind = |t: &str, ms: u64, owner| Copied { front: 99, ..c(t, ms, owner) };
        for x in [c(b, 300, 7), c(b, 300, 0), behind(b, 300, 7)] { assert_eq!(swapped(Some(&c(a, 0, 5)), &x), Some(Swap::Quick)); }
        // настоящий адрес прочесть не успели: прежний старый, другой монеты или его нет
        for w in [Some(c(a, 0, 5)), Some(c("1BoatSLRHtKNngkdXEeobR76b53LETtpyT", 59_900, 5)), None] {
            assert_eq!(swapped(w.as_ref(), &behind(b, 60_000, 7)), Some(Swap::Hidden));
            assert_eq!(swapped(w.as_ref(), &Copied { front: 0, ..c(b, 60_000, 7) }), Some(Swap::Hidden));
            assert_eq!(swapped(w.as_ref(), &behind(b, 60_000, 0)), None);
            assert_eq!(swapped(w.as_ref(), &c(b, 60_000, 7)), None);
        }
        // повторная копия, другая монета, та же программа, прошло время
        for x in [c(a, 300, 7), c("1BoatSLRHtKNngkdXEeobR76b53LETtpyT", 300, 7), c(b, 300, 5), c(b, 4000, 7)] { assert_eq!(swapped(Some(&c(a, 0, 5)), &x), None, "{}", x.text); }
        assert_eq!(swapped(Some(&c(b, 0, 7)), &behind(b, 100, 7)), None);
        assert_eq!(swapped(None, &behind("привет", 100, 7)), None);
    }

    #[test]
    fn canaries_come_and_go() {
        let d = std::env::temp_dir().join("mimi_guard_docs");
        std::fs::create_dir_all(&d).unwrap();
        let _g = CANARY.lock().unwrap_or_else(|e| e.into_inner());
        canaries(true);
        assert!(!spoiled());
        std::fs::remove_file(d.join(CANARIES[1])).unwrap();
        assert!(spoiled(), "удаление не замечено");
        canaries(true);
        assert!(!spoiled());
        canaries(false);
        assert!(std::fs::read_dir(&d).unwrap().next().is_none());
        let _ = std::fs::remove_dir(d);
    }
    static CANARY: Mutex<()> = Mutex::new(());

    /// файл в папке Windows ещё не Windows
    #[test]
    fn windows_by_signature() {
        let w = windir().to_string_lossy().into_owned();
        assert!(catalogs(), "каталоги подписей не читаются");
        for f in ["System32\\svchost.exe", "System32\\services.exe", "System32\\userinit.exe", "explorer.exe"] { assert!(genuine(&format!(r"{w}\{f}")), "{f}"); }
        assert!(!in_catalog(&std::env::current_exe().unwrap().to_string_lossy()));
        assert!(genuine(&format!(r"{w}\MimiOS\update\old\1_0\0")) && !genuine(&format!(r"{w}\MimiOS2\a.exe")));
        // журналы лежат прямо в папке Windows, и подписи у них нет
        let logs: Vec<String> = std::fs::read_dir(&w).unwrap().flatten().map(|e| e.path().to_string_lossy().into_owned()).filter(|p| p.to_lowercase().ends_with(".log")).collect();
        println!("журналов: {}", logs.len());
        for l in logs { assert!(of_windows(&l) && !genuine(&l), "поверили из-за папки: {l}"); }
        // ни один настоящий процесс Windows нельзя принять за чужой
        let bad: Vec<String> = all().into_iter().filter(|p| of_windows(&p.2) && !hands(&p.2) && Path::new(&p.2).is_file() && !genuine(&p.2)).map(|p| p.2).collect();
        assert!(bad.is_empty(), "{bad:?}");
        let odd: Vec<String> = all().into_iter().filter(|p| p.2.to_lowercase().ends_with("svchost.exe") && hollow(p.0, &p.2)).map(|p| p.2).collect();
        assert!(odd.is_empty(), "настоящий svchost принят за поддельный");
    }

    #[test]
    fn reads_values() {
        let w = windir().to_string_lossy().into_owned();
        let k = |i: usize| (Place::Value, value_id(i));
        assert!(trusted(&culprit(&k(0), &format!(r"{w}\system32\userinit.exe,"))));
        assert_eq!(culprit(&k(0), &format!(r"{w}\system32\userinit.exe,C:\a\bad.exe")), r"C:\a\bad.exe");
        assert!(trusted(&culprit(&k(1), "explorer.exe")));
        assert_eq!(culprit(&k(4), r"C:\a\bad.dll"), r"C:\a\bad.dll");
        assert!(from_store("abc") && from_store("abc;https://clients2.google.com/service/update2/crx") && !from_store("abc;https://clients2.google.com.bad.ru/x") && !from_store("abc;file:///C:/a.xml"));
        // на чистом компьютере новые места не дают ложных тревог
        for (k, c) in starts(&Starts::new()) { if matches!(k.0, Place::Value) { assert!(trusted(&culprit(&k, &c)), "{k:?} {c}"); } }
    }

    #[test]
    fn reads_commands() {
        let x = "<Task><Actions><Exec><Command>\"C:\\a b\\c.exe\"</Command><Arguments>-x &quot;1&quot;</Arguments></Exec></Actions></Task>";
        let mut b = vec![0xFF, 0xFE];
        b.extend(x.encode_utf16().flat_map(|c| c.to_le_bytes()));
        assert_eq!(task_cmd(&b).unwrap(), r#""C:\a b\c.exe" -x "1""#);
        assert_eq!(target(&task_cmd(&b).unwrap()), r"C:\a b\c.exe");
        assert!(task_cmd(b"<Task><ComHandler/></Task>").is_none());
        assert!(target(r"system32\svchost.exe -k netsvcs").to_lowercase().ends_with(r"windows\system32\svchost.exe"));
        assert!(target("powershell -enc AAA").to_lowercase().ends_with(r"v1.0\powershell.exe"));
        // событие: 32 байта полей, дальше имя
        let mut e = vec![0u8; 32];
        e.extend("ab\0".encode_utf16().flat_map(|c| c.to_le_bytes()));
        assert_eq!(opened(&e).unwrap(), &[97, 98]);
        assert!(opened(&e[..20]).is_none());
    }

    /// учебный «вирус»: ничего не крадёт. Открывает приманку, прописывается в автозагрузку и отмечает, что жив
    #[test]
    #[ignore = "запускается из live"]
    fn victim() {
        let Ok(t) = std::env::var("GUARD_VICTIM") else { return };
        std::thread::sleep(Duration::from_millis(800));
        let me = std::env::current_exe().unwrap();
        if t == "run" { reg_set_str(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Run", "MimiGuardTest", &format!("\"{}\"", me.display())); }
        else if t == "decoy" { let _ = std::fs::read(PathBuf::from(env("LOCALAPPDATA")).join(DECOYS[0]).join(r"Default\Login Data")); }
        else if t == "crypt" { for p in canary_paths() { let _ = std::fs::read(&p); let _ = std::fs::write(p.with_extension("enc"), "x"); let _ = std::fs::remove_file(&p); std::thread::sleep(Duration::from_millis(30)); } }
        else if t == "critical" { debug_right(); unsafe { NtSetInformationProcess(GetCurrentProcess(), 29, &1, 4); } }
        else if t == "read" { for p in canary_paths() { let _ = std::fs::read(&p); } }
        else if t == "clip" {
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end { if clipboard_text().is_some_and(|t| coin(&t) == Some("ETH") && t != EVIL) { set_clipboard(EVIL); } std::thread::sleep(Duration::from_millis(300)); }
        }
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(20) { let _ = std::fs::write(me.with_extension("tick"), t0.elapsed().as_millis().to_string()); std::thread::sleep(Duration::from_millis(2)); }
    }

    const EVIL: &str = "0x8617E340B3D01FA5F11F306F4090FD50E238070D";

    /// программа объявила себя незаменимой: завершить её и не уронить Windows. Ошибка здесь — синий экран, поэтому только в виртуальной машине
    #[test]
    #[ignore = "только в виртуальной машине: GUARD_VM=1"]
    fn live_critical() {
        if std::env::var("GUARD_VM").as_deref() != Ok("1") { return; }
        assert!(is_admin(), "нет прав администратора");
        let exe = std::env::temp_dir().join("guard_victim3.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut ch = std::process::Command::new(&exe).args(["--ignored", "--exact", "sys::guard::tests::victim"]).env("GUARD_VICTIM", "critical").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let p = pid(ch.id()).unwrap();
        let mut v = 0u32;
        with_proc(p, |h| unsafe { NtQueryInformationProcess(h, 29, &mut v, 4, std::ptr::null_mut()) });
        assert_eq!(v, 1, "учебная программа не стала критической");
        assert!(freeze(p) && finish(p));
        assert!(!ch.wait().unwrap().success());
        println!("критический процесс завершён, Windows жива");
        for e in ["exe", "tick"] { let _ = std::fs::remove_file(exe.with_extension(e)); }
    }

    /// заморозка по просьбе человека на своей программе без окна: работает она или стоит, видно по загрузке процессора
    #[test]
    #[ignore = "замораживает собственные дочерние процессы"]
    fn live_pause() {
        use std::os::windows::process::CommandExt;
        struct Child(std::process::Child);
        impl Drop for Child { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }
        let exe = std::env::temp_dir().join("Mimi Пауза.exe");
        std::fs::copy(windir().join(r"System32\cmd.exe"), &exe).unwrap();
        let path = exe.to_string_lossy().into_owned();
        let run = || Child(std::process::Command::new(&exe).args(["/d", "/c", "for /l %i in (0,0,1) do @rem"]).creation_flags(0x0800_0000).spawn().unwrap());
        let mut look = crate::sys::procs::Sampler::new();
        let mut busy = |c: &Child| { look.sample(); std::thread::sleep(Duration::from_millis(400)); look.sample().iter().find(|p| p.pid == c.0.id()).unwrap().cpu > 0.5 };
        let a = run();
        assert!(busy(&a), "учебная программа не работает");
        // двойной щелчок не останавливает дважды
        assert_eq!((pause(&path), pause(&path.to_uppercase())), (Ok(()), Ok(())));
        assert!(!busy(&a) && stopped() == [a.0.id()]);
        // вторая копия работает сама по себе, а первая возвращается с одного раза
        let b = run();
        assert!(busy(&b));
        assert_eq!(resume(&path), Ok(()));
        assert!(busy(&a) && busy(&b) && stopped().is_empty());
        // теперь обе
        assert_eq!(pause(&path), Ok(()));
        assert!(!busy(&a) && !busy(&b) && stopped().len() == 2);
        assert_eq!(resume(&path), Ok(()));
        // остановленное самим Guard Монитор не трогает
        if is_admin() {
            for n in ["Frozen", "Left"] {
                save_pids(HKLM, n, &[pid(a.0.id()).unwrap()]);
                assert!(stopped() == [a.0.id()] && pause(&path).is_err() && resume(&path).is_err() && busy(&b));
                save_pids(HKLM, n, &[]);
            }
            unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKLM, wide(REG).as_ptr()); }
        }
        drop((a, b));
        assert_eq!(pause(&path), Err("Программа уже закрылась."));
        let _ = std::fs::remove_file(&exe);
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKCU, wide(REG).as_ptr()); }
    }

    /// шифровальщик и подмена кошелька на учебной программе. Меняет буфер обмена, поэтому запускать в виртуальной машине
    #[test]
    #[ignore = "нужны права администратора; меняет буфер обмена"]
    fn live_money() {
        assert!(is_admin(), "нет прав администратора");
        let _g = CANARY.lock().unwrap_or_else(|e| e.into_inner());
        let docs = std::env::temp_dir().join("mimi_guard_docs");
        let _ = std::fs::remove_dir_all(&docs);
        std::fs::create_dir_all(&docs).unwrap();
        let exe = std::env::temp_dir().join("guard_victim2.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let run = |t: &str| { use std::os::windows::process::CommandExt; std::process::Command::new(&exe).args(["--ignored", "--exact", "sys::guard::tests::victim"]).env("GUARD_VICTIM", t).creation_flags(0x0800_0000).spawn().unwrap() };
        RUNNING.store(true, Ordering::SeqCst);
        let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = channel();
        *SINK.lock().unwrap() = Some(tx);
        canaries(true);
        assert!(trace_on());
        let wait = |id: u32, secs: u64| { let end = Instant::now() + Duration::from_secs(secs); while cases().is_empty() && Instant::now() < end { match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ev::File(i, at, p)) if i == id && loot(&p) == Some(Loot::Bait) => watch_bait(gen, i, at, p),
            Ok(Ev::Spoiled(i, at, p)) if i == id => on_file(gen, i, at, &p),
            _ => {}
        } } };

        // читать приманку можно
        let mut ch = run("read");
        wait(ch.id(), 4);
        assert!(cases().is_empty(), "чтение принято за шифрование");
        ch.kill().unwrap(); ch.wait().unwrap();

        let mut ch = run("crypt");
        wait(ch.id(), 6);
        assert_eq!(cases().len(), 1, "шифровальщик не замечен");
        assert_eq!(cases()[0].why, Why::Loot(Loot::Bait));
        std::thread::sleep(Duration::from_millis(400));
        let lost = canary_paths().iter().filter(|p| !p.exists()).count();
        println!("испорчено файлов до остановки: {lost} из {}", canary_paths().len());
        assert!(lost < canary_paths().len());
        decide(cases()[0].id, Verdict::Kill).unwrap();
        assert!(!ch.wait().unwrap().success());
        assert!(!spoiled(), "приманки не вернулись");

        // подмена кошелька
        let good = "0x52908400098527886E0F7030069857D2E4169EE7";
        let mut ch = run("clip");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(set_clipboard(good));
        let mut seq = 0;
        let end = Instant::now() + Duration::from_secs(6);
        while cases().is_empty() && Instant::now() < end {
            let s = unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
            if s != seq { seq = s; on_clip(); }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(cases().len(), 1, "подмена не замечена");
        println!("{:?} {}", cases()[0].why, cases()[0].exe);
        std::thread::sleep(Duration::from_millis(1000));
        let t = clipboard_text().unwrap_or_default();
        assert_ne!(t, EVIL, "в буфере остался чужой адрес");
        assert!(matches!(cases()[0].why, Why::Swap { safe } if safe == (t == good)));
        decide(cases()[0].id, Verdict::Kill).unwrap();
        let _ = ch.kill();
        ch.wait().unwrap();
        stop();
        assert!(canary_paths().iter().all(|p| !p.exists()));
        let _ = std::fs::remove_dir_all(docs);
        for e in ["exe", "tick"] { let _ = std::fs::remove_file(exe.with_extension(e)); }
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKLM, wide(REG).as_ptr()); }
    }

    /// весь путь на настоящей Windows; нужны права администратора. Чужие программы не трогает: события других процессов отбрасываются
    #[test]
    #[ignore = "нужны права администратора"]
    fn live() {
        assert!(is_admin(), "нет прав администратора");
        let dir = std::env::temp_dir().join("mimi_guard_live");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("guard_victim.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        // программа переписывает файл каждые 2 мс, и между «очистить» и «записать» он пуст
        let tick = || { for _ in 0..40 { if let Ok(t) = std::fs::read_to_string(exe.with_extension("tick")) { if !t.is_empty() { return t; } } std::thread::sleep(Duration::from_millis(1)); } String::new() };
        let run = |t: &str| { use std::os::windows::process::CommandExt; std::process::Command::new(&exe).args(["--ignored", "--exact", "sys::guard::tests::victim"]).env("GUARD_VICTIM", t).creation_flags(0x0800_0000).spawn().unwrap() };
        let still = || { std::thread::sleep(Duration::from_millis(100)); let a = tick(); std::thread::sleep(Duration::from_millis(400)); a == tick() };

        RUNNING.store(true, Ordering::SeqCst);
        let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = channel();
        *SINK.lock().unwrap() = Some(tx.clone());
        decoys(true);
        assert!(trace_on());
        watch_starts(gen, tx);
        let mut old = starts(&Starts::new());
        println!("записей автозапуска: {}", old.len());

        // 1. приманка
        let mut ch = run("decoy");
        let end = Instant::now() + Duration::from_secs(6);
        while cases().is_empty() && Instant::now() < end { if let Ok(Ev::File(id, at, p)) = rx.recv_timeout(Duration::from_millis(100)) { if id == ch.id() { on_file(gen, id, 1, &p); assert!(cases().is_empty(), "чужое время события"); on_file(gen, id, at, &p); } } }
        assert_eq!(cases().len(), 1, "приманка не сработала");
        println!("заморожен через {} мс после чтения приманки", tick());
        assert!(still(), "программа продолжает работать");
        assert_eq!(cases()[0].why, Why::Loot(Loot::Decoy));
        decide(cases()[0].id, Verdict::Kill).unwrap();
        assert!(!ch.wait().unwrap().success());
        assert!(exe.is_file());

        // 2. автозагрузка: заморозить, отменить запись, программа живёт дальше; потом карантин и возврат
        let _ = std::fs::remove_file(exe.with_extension("tick"));
        let mut ch = run("run");
        let ask = |old: &mut Starts| { let end = Instant::now() + Duration::from_secs(6); while cases().is_empty() && Instant::now() < end { if let Ok(Ev::Starts) = rx.recv_timeout(Duration::from_millis(100)) { on_starts(gen, old); } } };
        ask(&mut old);
        assert_eq!(cases().len(), 1, "автозагрузка не замечена");
        println!("заморожен через {} мс после записи в автозагрузку", tick());
        assert!(still());
        const R: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert!(reg_str(HKCU, R, "MimiGuardTest").is_none());
        assert!(!still(), "не разморозился");
        on_starts(gen, &mut old);
        assert!(cases().is_empty(), "вопрос вернулся после отмены");
        // прежняя запись была: два изменения подряд, отмена возвращает самое первое значение и больше не спрашивает
        let first = r"%windir%\explorer.exe";
        reg_set_text(HKCU, R, "MimiGuardTest", first, true);
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        for tail in ["", " -2"] { reg_set_str(HKCU, R, "MimiGuardTest", &format!("\"{}\"{tail}", exe.display())); on_starts(gen, &mut old); }
        assert_eq!(cases().len(), 1);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert_eq!(reg_text(HKCU, R, "MimiGuardTest").as_deref(), Some(first));
        assert!(!still(), "не разморозился после двух изменений");
        on_starts(gen, &mut old);
        assert!(cases().is_empty(), "вопрос вернулся после восстановления");
        reg_delete_value(HKCU, R, "MimiGuardTest");
        on_starts(gen, &mut old);
        remember(&old);
        assert_eq!(known().unwrap(), old, "список автозапуска читается не так, как записан");
        // то же со службой: изменённая возвращается, новая удаляется
        const S: &str = r"SYSTEM\CurrentControlSet\Services\MimiGuardTest";
        let img = || reg_text(HKLM, S, "ImagePath");
        assert_eq!(run_capture("sc.exe", &["create", "MimiGuardTest", "start=", "disabled", "binPath=", first]).unwrap().0, 0);
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        reg_set_text(HKLM, S, "ImagePath", &exe.to_string_lossy(), true);
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert_eq!(img().as_deref(), Some(first), "служба не восстановлена");
        on_starts(gen, &mut old);
        assert!(cases().is_empty());
        old.remove(&(Place::Service, "MimiGuardTest".into()));
        reg_set_text(HKLM, S, "ImagePath", &exe.to_string_lossy(), true);
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Undo).unwrap();
        assert!(img().is_none(), "новая служба не удалена");
        on_starts(gen, &mut old);

        reg_set_str(HKCU, R, "MimiGuardTest", &exe.to_string_lossy());
        on_starts(gen, &mut old);
        decide(cases()[0].id, Verdict::Jail).unwrap();
        ch.wait().unwrap();
        assert!(!exe.is_file() && reg_str(HKCU, R, "MimiGuardTest").is_none());
        give_back(&jailed()[0].0).unwrap();
        assert!(exe.is_file() && jailed().is_empty());

        // скрытые места: сценарий входа и расширение, навязанное браузеру. Отмена убирает запись
        const BRAVE: &str = r"SOFTWARE\Policies\BraveSoftware";
        let had = reg_open(HKCU, BRAVE, false).map(reg_close).is_some();
        for (root, key, name, val) in [(HKCU, "Environment", "UserInitMprLogonScript", exe.to_string_lossy().into_owned()), (HKCU, FORCED[2], "77", "mimiguardtest;https://example.invalid/a.xml".to_string())] {
            assert!(reg_text(root, key, name).is_none(), "место занято: {key}");
            assert!(reg_set_str(root, key, name, &val));
            on_starts(gen, &mut old);
            assert_eq!(cases().len(), 1, "{key}");
            decide(cases()[0].id, Verdict::Undo).unwrap();
            assert!(reg_text(root, key, name).is_none(), "{key}: запись осталась");
            on_starts(gen, &mut old);
            assert!(cases().is_empty());
        }
        if !had { unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKCU, wide(BRAVE).as_ptr()); } }
        // вторая копия под другим именем закрывается вместе с первой
        let twin = dir.join("other_name.exe");
        std::fs::copy(&exe, &twin).unwrap();
        let mut second = std::process::Command::new(&twin).args(["--ignored", "--exact", "sys::guard::tests::victim"]).env("GUARD_VICTIM", "idle").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(twins(&exe.to_string_lossy()).iter().map(|p| p.id).collect::<Vec<_>>(), vec![second.id()]);
        assert!(finish(pid(second.id()).unwrap()));
        assert!(!second.wait().unwrap().success());

        // 3. разрешённая программа больше вопросов не вызывает
        allow(&exe.to_string_lossy());
        assert!(trusted(&exe.to_string_lossy()));

        // 4. цена наблюдения
        let cpu = || unsafe { let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = std::mem::zeroed(); GetProcessTimes(GetCurrentProcess(), &mut c, &mut x, &mut k, &mut u); (k.dwLowDateTime as u64 + u.dwLowDateTime as u64) / 10_000 };
        while rx.try_recv().is_ok() {}
        let a = cpu();
        std::thread::sleep(Duration::from_secs(5));
        println!("процессорного времени за 5 секунд: {} мс", cpu() - a);
        // выключили — начатая работа ничего не делает; потерянные замороженные размораживаются
        stop();
        on_starts(gen, &mut old);
        assert!(known().is_none() && cases().is_empty());
        let _ = std::fs::remove_file(exe.with_extension("tick"));
        let mut ch = run("idle");
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(hold(vec![pid(ch.id()).unwrap()]).len(), 1);
        assert!(still());
        println!("записано замороженных: {:?}", reg_multi(HKLM, REG, "Frozen"));
        thaw_left();
        assert!(!still(), "потерянный процесс остался замороженным");
        ch.kill().unwrap();
        ch.wait().unwrap();
        assert!(!PathBuf::from(env("LOCALAPPDATA")).join(DECOYS[0]).exists());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(vault());
        unsafe { windows_sys::Win32::System::Registry::RegDeleteTreeW(HKLM, wide(REG).as_ptr()); }
    }
}

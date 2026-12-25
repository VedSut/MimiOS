//! Стены комнаты. Программа внутри работает от временного пользователя, которого до неё не было и после неё не будет:
//! чужие документы и пароли ему не открываются, рабочий стол и буфер обмена у него свои, диски с файлами закрыты, сеть под замком.
//! Это не виртуальная машина: ядро Windows общее, и от вируса, который ломает его само, комната не спасёт.

use crate::util::*;
use std::path::{Path, PathBuf};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::NetManagement::*;
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE as HKLM, HKEY_USERS};
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::Threading::*;

/// временный пользователь
pub const USER: &str = "MimiRoom";
pub const DESK: &str = "MimiRoom";
/// чтобы его не было видно на экране входа
const HIDE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts\UserList";

fn last(what: &str) -> String { format!("{what} (код {})", unsafe { GetLastError() }) }

// ------------------------------------------------------------------ SID и списки доступа

pub fn sid_of(name: &str) -> Option<Vec<u8>> {
    unsafe {
        let (mut s, mut n, mut d, mut dn, mut kind) = (vec![0u8; 128], 128u32, [0u16; 256], 256u32, 0i32);
        (LookupAccountNameW(std::ptr::null(), wide(name).as_ptr(), s.as_mut_ptr() as _, &mut n, d.as_mut_ptr(), &mut dn, &mut kind) != 0 && kind == SidTypeUser).then(|| { s.truncate(GetLengthSid(s.as_ptr() as _) as usize); s })
    }
}
pub fn sid_text(sid: &[u8]) -> String {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(sid.as_ptr() as _, &mut p) == 0 { return String::new(); }
        let n = (0..).take_while(|i| *p.add(*i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        LocalFree(p as _);
        s
    }
}
unsafe fn same_sid(a: PSID, b: &[u8]) -> bool { EqualSid(a, b.as_ptr() as _) != 0 }

/// Список доступа без записей этого пользователя и, если нужно, с одной новой. None — списка нет вовсе
unsafe fn rebuild(old: *const ACL, sid: &[u8], add: Option<(bool, u32)>) -> Option<Vec<u32>> {
    if old.is_null() { return None; }
    let size = (*old).AclSize as usize + sid.len() + 16;
    let mut v = vec![0u32; size.div_ceil(4)];
    let new = v.as_mut_ptr() as *mut ACL;
    let rev = (*old).AclRevision as u32;
    if InitializeAcl(new, (v.len() * 4) as u32, rev) == 0 { return None; }
    // запреты Windows читает первыми
    if let Some((true, mask)) = add { if AddAccessDeniedAceEx(new, rev, 0, mask, sid.as_ptr() as _) == 0 { return None; } }
    for i in 0..(*old).AceCount as u32 {
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        if GetAce(old, i, &mut p) == 0 { return None; }
        let h = &*(p as *const ACE_HEADER);
        // 0 — разрешение, 1 — запрет: у обоих SID лежит после маски
        if h.AceType <= 1 && same_sid((p as *mut u8).add(8) as _, sid) { continue; }
        if AddAce(new, rev, u32::MAX, p, h.AceSize as u32) == 0 { return None; }
    }
    if let Some((false, mask)) = add { if AddAccessAllowedAceEx(new, rev, 0, mask, sid.as_ptr() as _) == 0 { return None; } }
    Some(v)
}

/// Закрыть диск целиком одной записью на его корне: по файлам она не расходится, поэтому мгновенна и так же мгновенно снимается.
/// Работает вместе с отобранным правом «проходить мимо закрытых папок»
fn disk(root: &str, sid: &[u8], shut: bool) -> bool {
    unsafe {
        let (w, mut n) = (wide(root), 0u32);
        GetFileSecurityW(w.as_ptr(), DACL_SECURITY_INFORMATION, std::ptr::null_mut(), 0, &mut n);
        if n == 0 { return false; }
        let mut b = vec![0u32; (n as usize).div_ceil(4)];
        let sd = b.as_mut_ptr() as PSECURITY_DESCRIPTOR;
        if GetFileSecurityW(w.as_ptr(), DACL_SECURITY_INFORMATION, sd, n, &mut n) == 0 { return false; }
        let (mut has, mut acl, mut def) = (0, std::ptr::null_mut(), 0);
        if GetSecurityDescriptorDacl(sd, &mut has, &mut acl, &mut def) == 0 || has == 0 { return false; }
        let Some(new) = rebuild(acl, sid, shut.then_some((true, FILE_ALL))) else { return false };
        let mut s: SECURITY_DESCRIPTOR = std::mem::zeroed();
        let s = &mut s as *mut _ as PSECURITY_DESCRIPTOR;
        InitializeSecurityDescriptor(s, 1) != 0 && SetSecurityDescriptorDacl(s, 1, new.as_ptr() as _, 0) != 0 && SetFileSecurityW(w.as_ptr(), DACL_SECURITY_INFORMATION, s) != 0
    }
}
const FILE_ALL: u32 = 0x1F01FF;

/// (корень, умеет ли закрываться). Диск с Windows не в счёт: без него программа не запустится, а личное на нём закрыто и так
pub fn disks() -> Vec<(String, bool)> {
    use windows_sys::Win32::Storage::FileSystem::*;
    let sys = windir().to_string_lossy().chars().next().unwrap_or('C').to_ascii_uppercase();
    let have = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| have >> i & 1 != 0).map(|i| (b'A' + i) as char).filter(|c| *c != sys).filter_map(|c| {
        let root = format!(r"{c}:\");
        // 2 — съёмный, 3 — обычный; сетевые диски видит только тот, кто их подключил
        if !matches!(unsafe { GetDriveTypeW(wide(&root).as_ptr()) }, 2 | 3) { return None; }
        let mut fl = 0u32;
        let nil = std::ptr::null_mut();
        // пустой картовод
        if unsafe { GetVolumeInformationW(wide(&root).as_ptr(), nil, 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut fl, nil, 0) } == 0 { return None; }
        Some((root, fl & 8 != 0))
    }).collect()
}

/// Пропустить пользователя к объектам сеанса или убрать его запись. Каталог сеанса открыт на проход только тому, кто вошёл,
/// остальных спасает право «проходить мимо закрытых папок», а его у комнаты нет: без записи не создаётся ни одно окно (0xC0000142)
fn session(sid: &[u8], on: bool) -> bool {
    #[repr(C)] struct Name { len: u16, max: u16, buf: *const u16 }
    #[repr(C)] struct Attr { len: u32, root: HANDLE, name: *const Name, flags: u32, sd: *const u8, qos: *const u8 }
    #[link(name = "ntdll")] extern "system" { fn NtOpenDirectoryObject(h: *mut HANDLE, access: u32, a: *const Attr) -> i32; }
    unsafe {
        let mut n = 0u32;
        if windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut n) == 0 { return false; }
        let w: Vec<u16> = format!(r"\Sessions\{n}").encode_utf16().collect();
        let name = Name { len: (w.len() * 2) as u16, max: (w.len() * 2) as u16, buf: w.as_ptr() };
        let a = Attr { len: std::mem::size_of::<Attr>() as u32, root: std::ptr::null_mut(), name: &name, flags: 0x40, sd: std::ptr::null(), qos: std::ptr::null() };
        let mut h: HANDLE = std::ptr::null_mut();
        // читать и менять список доступа
        if NtOpenDirectoryObject(&mut h, 0x0002_0000 | 0x0004_0000, &a) < 0 { return false; }
        // 2 — только проход: ни перечислить, ни создать
        let ok = allow(h, SE_KERNEL_OBJECT, sid, on.then_some((false, 2)));
        CloseHandle(h);
        ok
    }
}

/// поправить список доступа открытого объекта
unsafe fn allow(h: HANDLE, kind: SE_OBJECT_TYPE, sid: &[u8], add: Option<(bool, u32)>) -> bool {
    let (mut acl, mut sd) = (std::ptr::null_mut(), std::ptr::null_mut());
    if GetSecurityInfo(h, kind, DACL_SECURITY_INFORMATION, std::ptr::null_mut(), std::ptr::null_mut(), &mut acl, std::ptr::null_mut(), &mut sd) != 0 { return false; }
    let ok = rebuild(acl, sid, add).is_some_and(|new| SetSecurityInfo(h, kind, DACL_SECURITY_INFORMATION, std::ptr::null_mut(), std::ptr::null_mut(), new.as_ptr() as _, std::ptr::null()) == 0);
    LocalFree(sd as _);
    ok
}

/// пустить пользователя к экрану или убрать его запись
fn station(sid: &[u8], on: bool) -> bool {
    // читать свойства и пользоваться общими словами; без буфера обмена, снимков и чужих столов.
    // 0x40 (завершать сеанс) пришлось оставить: без него первая же программа виснет при запуске. Выключить компьютер она всё равно не может: права на это отобраны
    const MASK: u32 = 0x0002 | 0x0020 | 0x0040 | 0x0002_0000;
    unsafe {
        allow(GetProcessWindowStation() as HANDLE, SE_WINDOW_OBJECT, sid, on.then_some((false, MASK)))
    }
}

fn descriptor(sddl: &str) -> Option<PSECURITY_DESCRIPTOR> {
    let mut sd = std::ptr::null_mut();
    (unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), 1, &mut sd, std::ptr::null_mut()) } != 0).then_some(sd)
}

// ------------------------------------------------------------------ сеть

/// Замок на сеть. Живёт, пока жив этот процесс: Windows сама снимет его даже после сбоя
pub struct Net { engine: HANDLE, sub: GUID, ids: Vec<u64>, sd: Vec<u8> }

impl Net {
    fn new(sid: &str) -> Option<Net> {
        unsafe {
            let mut s: FWPM_SESSION0 = std::mem::zeroed();
            s.flags = FWPM_SESSION_FLAG_DYNAMIC;
            let mut engine = std::ptr::null_mut();
            // 10 — вход Windows
            if FwpmEngineOpen0(std::ptr::null(), 10, std::ptr::null(), &s, &mut engine) != 0 { return None; }
            let name = wide("Mimi: комната");
            let mut l: FWPM_SUBLAYER0 = std::mem::zeroed();
            l.subLayerKey = GUID { data1: rand_u32(), data2: 0x4d69, data3: 0x4d69, data4: [0x80, 1, 2, 3, 4, 5, 6, 7] };
            l.displayData.name = name.as_ptr() as _;
            l.weight = u16::MAX;
            if FwpmSubLayerAdd0(engine, &l, std::ptr::null_mut()) != 0 { FwpmEngineClose0(engine); return None; }
            let sd = descriptor(&format!("O:LSD:(A;;CC;;;{sid})"))?;
            let n = GetSecurityDescriptorLength(sd) as usize;
            let v = std::slice::from_raw_parts(sd as *const u8, n).to_vec();
            LocalFree(sd as _);
            Some(Net { engine, sub: l.subLayerKey, ids: Vec::new(), sd: v })
        }
    }

    /// open — пустить в интернет, но не в домашнюю сеть и не к программам этого компьютера; иначе закрыть всё
    pub fn set(&mut self, open: bool) -> bool {
        unsafe {
            let was = std::mem::take(&mut self.ids);
            let v4 = [(0x0A00_0000u32, 0xFF00_0000u32), (0xAC10_0000, 0xFFF0_0000), (0xC0A8_0000, 0xFFFF_0000), (0xA9FE_0000, 0xFFFF_0000), (0x6440_0000, 0xFFC0_0000), (0x7F00_0000, 0xFF00_0000)];
            let mut m4: Vec<FWP_V4_ADDR_AND_MASK> = v4.iter().map(|a| FWP_V4_ADDR_AND_MASK { addr: a.0, mask: a.1 }).collect();
            let six = |h: u8, l: u8, last: u8, prefix| { let mut a = [0u8; 16]; (a[0], a[1], a[15]) = (h, l, last); FWP_V6_ADDR_AND_MASK { addr: a, prefixLength: prefix } };
            // последний — адреса IPv4 в одежде IPv6
            let mut v4in6 = six(0, 0, 0, 96);
            (v4in6.addr[10], v4in6.addr[11]) = (0xFF, 0xFF);
            let mut m6 = [six(0xFE, 0x80, 0, 10), six(0xFC, 0, 0, 7), six(0, 0, 1, 128), v4in6];
            let mut ok = true;
            for (layer, v6, inbound) in [(FWPM_LAYER_ALE_AUTH_CONNECT_V4, false, false), (FWPM_LAYER_ALE_AUTH_CONNECT_V6, true, false), (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, false, true), (FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6, true, true)] {
                let mut blob = FWP_BYTE_BLOB { size: self.sd.len() as u32, data: self.sd.as_mut_ptr() };
                let mut c: Vec<FWPM_FILTER_CONDITION0> = Vec::new();
                let mut who: FWPM_FILTER_CONDITION0 = std::mem::zeroed();
                who.fieldKey = FWPM_CONDITION_ALE_USER_ID;
                who.matchType = FWP_MATCH_EQUAL;
                who.conditionValue.r#type = FWP_SECURITY_DESCRIPTOR_TYPE;
                who.conditionValue.Anonymous.sd = &mut blob;
                c.push(who);
                // к себе программа гостей не принимает никогда
                if open && !inbound {
                    let n = if v6 { m6.len() } else { m4.len() };
                    for i in 0..n {
                        let mut a: FWPM_FILTER_CONDITION0 = std::mem::zeroed();
                        a.fieldKey = FWPM_CONDITION_IP_REMOTE_ADDRESS;
                        a.matchType = FWP_MATCH_EQUAL;
                        if v6 { a.conditionValue.r#type = FWP_V6_ADDR_MASK; a.conditionValue.Anonymous.v6AddrMask = &mut m6[i]; } else { a.conditionValue.r#type = FWP_V4_ADDR_MASK; a.conditionValue.Anonymous.v4AddrMask = &mut m4[i]; }
                        c.push(a);
                    }
                }
                let name = wide("Mimi: комната");
                let mut f: FWPM_FILTER0 = std::mem::zeroed();
                f.displayData.name = name.as_ptr() as _;
                f.layerKey = layer;
                f.subLayerKey = self.sub;
                f.weight.r#type = FWP_EMPTY;
                f.numFilterConditions = c.len() as u32;
                f.filterCondition = c.as_mut_ptr();
                f.action.r#type = FWP_ACTION_BLOCK;
                let mut id = 0u64;
                if FwpmFilterAdd0(self.engine, &f, std::ptr::null_mut(), &mut id) == 0 { self.ids.push(id); } else { ok = false; }
            }
            // прежний замок снимается, только когда новый уже висит
            if ok { for i in was { FwpmFilterDeleteById0(self.engine, i); } } else { for i in std::mem::replace(&mut self.ids, was) { FwpmFilterDeleteById0(self.engine, i); } }
            ok
        }
    }
}
impl Drop for Net { fn drop(&mut self) { unsafe { FwpmEngineClose0(self.engine); } } }

// ------------------------------------------------------------------ пользователь

fn password() -> String { let set: Vec<char> = "abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789".chars().collect(); format!("{}aZ7!", (0..32).map(|_| set[rand_u32() as usize % set.len()]).collect::<String>()) }

fn add_user(pw: &str) -> Result<Vec<u8>, String> {
    unsafe {
        let (mut n, mut p, mut c) = (wide(USER), wide(pw), wide("Временный пользователь комнаты Mimi. Удаляется сам"));
        let mut u: USER_INFO_1 = std::mem::zeroed();
        (u.usri1_name, u.usri1_password, u.usri1_comment) = (n.as_mut_ptr(), p.as_mut_ptr(), c.as_mut_ptr());
        u.usri1_priv = USER_PRIV_USER;
        u.usri1_flags = UF_SCRIPT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE;
        reg_set_dword(HKLM, HIDE, USER, 0);
        let r = NetUserAdd(std::ptr::null(), 1, &u as *const _ as _, std::ptr::null_mut());
        if r != 0 { return Err(format!("Не получилось завести временного пользователя (код {r})")); }
        let sid = sid_of(USER).ok_or("Временный пользователь не нашёлся")?;
        // обычная группа «Пользователи»: её имя зависит от языка Windows, номер — нет
        let (mut us, mut n1) = ([0u8; 68], 68u32);
        CreateWellKnownSid(WinBuiltinUsersSid, std::ptr::null_mut(), us.as_mut_ptr() as _, &mut n1);
        let (mut name, mut nn, mut dom, mut dn, mut kind) = ([0u16; 256], 256u32, [0u16; 256], 256u32, 0i32);
        LookupAccountSidW(std::ptr::null(), us.as_mut_ptr() as _, name.as_mut_ptr(), &mut nn, dom.as_mut_ptr(), &mut dn, &mut kind);
        let m = LOCALGROUP_MEMBERS_INFO_0 { lgrmi0_sid: sid.as_ptr() as _ };
        let r = NetLocalGroupAddMembers(std::ptr::null(), name.as_ptr(), 0, &m as *const _ as _, 1);
        // 1378 — уже в группе
        if r != 0 && r != 1378 { return Err(format!("Временный пользователь не вошёл в группу (код {r})")); }
        Ok(sid)
    }
}

/// процессы этого пользователя, где бы их ни запустили
pub fn pids(sid: &[u8]) -> Vec<u32> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return v; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok { if owned(e.th32ProcessID, sid) { v.push(e.th32ProcessID); } ok = Process32NextW(snap, &mut e) != 0; }
        CloseHandle(snap);
    }
    v
}
pub fn owned(pid: u32, sid: &[u8]) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return false; }
        let mut t = std::ptr::null_mut();
        let mut r = false;
        if OpenProcessToken(h, TOKEN_QUERY, &mut t) != 0 {
            let (mut b, mut n) = ([0u64; 16], 0u32);
            r = GetTokenInformation(t, TokenUser, b.as_mut_ptr() as _, 128, &mut n) != 0 && same_sid((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, sid);
            CloseHandle(t);
        }
        CloseHandle(h);
        r
    }
}
fn kill_all(sid: &[u8]) {
    for _ in 0..10 {
        let v = pids(sid);
        if v.is_empty() { return; }
        for p in v { unsafe { let h = OpenProcess(PROCESS_TERMINATE, 0, p); if !h.is_null() { TerminateProcess(h, 1); CloseHandle(h); } } }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// стереть всё, что осталось от комнаты: и после обычного выхода, и после сбоя
pub fn wipe() -> bool {
    let Some(sid) = sid_of(USER) else { reg_delete_value(HKLM, HIDE, USER); return true };
    kill_all(&sid);
    for (r, can) in disks() { if can { disk(&r, &sid, false); } }
    session(&sid, false);
    station(&sid, false);
    let text = sid_text(&sid);
    for p in ["SeBackupPrivilege", "SeRestorePrivilege"] { crate::settings::features::enable_privilege(p); }
    let mut why = 0;
    // куст реестра и файлы освобождаются не сразу после закрытия программ
    for i in 0..20 {
        unsafe {
            if windows_sys::Win32::UI::Shell::DeleteProfileW(wide(&text).as_ptr(), std::ptr::null(), std::ptr::null()) != 0 { why = 0; break; }
            why = GetLastError();
            if why == ERROR_FILE_NOT_FOUND { why = 0; break; }
            // комнату оборвали на полуслове: выгрузить куст некому, кроме нас
            if i > 2 { for k in [format!("{text}_Classes"), text.clone()] { windows_sys::Win32::System::Registry::RegUnLoadKeyW(HKEY_USERS, wide(&k).as_ptr()); } }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    // пользователя оставляем вместе с папкой: по нему оболочка вспомнит об уборке после перезагрузки
    if why != 0 { log(&format!("room: profile stays, {why}")); return false; }
    let r = unsafe { NetUserDel(std::ptr::null(), wide(USER).as_ptr()) };
    if r != 0 { log(&format!("room: user stays, {r}")); return false; }
    reg_delete_value(HKLM, HIDE, USER);
    true
}
/// осталось ли что-то после сбоя
pub fn left() -> bool { sid_of(USER).is_some() }

// ------------------------------------------------------------------ комната

pub struct Keep { pub sid: Vec<u8>, token: HANDLE, hive: HANDLE, pub job: HANDLE, pub port: HANDLE, desk: HDESK, pub net: Net, pub home: PathBuf, pub box_: PathBuf, /** закрытые диски */ pub shut: Vec<String> }
unsafe impl Send for Keep {}

impl Keep {
    /// всё, кроме запуска программы. Не вышло хоть что-то из важного — комнаты не будет
    pub fn build() -> Result<Keep, String> {
        if !is_admin() { return Err("Нужны права администратора".into()); }
        for p in ["SeBackupPrivilege", "SeRestorePrivilege", "SeDebugPrivilege", "SeSecurityPrivilege"] { crate::settings::features::enable_privilege(p); }
        if left() && !wipe() { return Err("Прошлая комната ещё не убрана. Перезагрузи компьютер и попробуй снова".into()); }
        let pw = password();
        let sid = add_user(&pw)?;
        let r = Self::fit(&pw, sid);
        if r.is_err() { wipe(); }
        r
    }

    fn fit(pw: &str, sid: Vec<u8>) -> Result<Keep, String> {
        unsafe {
            let mut full = std::ptr::null_mut();
            if LogonUserW(wide(USER).as_ptr(), wide(".").as_ptr(), wide(pw).as_ptr(), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut full) == 0 { return Err(last("Временный пользователь не вошёл")); }
            let mut name = wide(USER);
            let mut pi: windows_sys::Win32::UI::Shell::PROFILEINFOW = std::mem::zeroed();
            pi.dwSize = std::mem::size_of_val(&pi) as u32;
            pi.dwFlags = 1; // без сообщений об ошибках на экране
            pi.lpUserName = name.as_mut_ptr();
            if windows_sys::Win32::UI::Shell::LoadUserProfileW(full, &mut pi) == 0 { return Err(last("Не создалась папка временного пользователя")); }
            let (mut b, mut n) = ([0u16; 512], 512u32);
            if windows_sys::Win32::UI::Shell::GetUserProfileDirectoryW(full, b.as_mut_ptr(), &mut n) == 0 { return Err(last("Не нашлась папка временного пользователя")); }
            let home = PathBuf::from(from_wide(&b));

            // без этого права закрытый корень диска закрывает и всё под ним
            let mut drop: Vec<LUID_AND_ATTRIBUTES> = Vec::new();
            for p in ["SeChangeNotifyPrivilege", "SeShutdownPrivilege", "SeUndockPrivilege", "SeTimeZonePrivilege"] {
                let mut l: LUID_AND_ATTRIBUTES = std::mem::zeroed();
                if LookupPrivilegeValueW(std::ptr::null(), wide(p).as_ptr(), &mut l.Luid) != 0 { drop.push(l); }
            }
            let mut token = std::ptr::null_mut();
            if CreateRestrictedToken(full, 0, 0, std::ptr::null(), drop.len() as u32, drop.as_ptr(), 0, std::ptr::null(), &mut token) == 0 { return Err(last("Не получилось урезать права")); }
            CloseHandle(full);

            let mut shut = Vec::new();
            for (r, can) in disks() { if can { if !disk(&r, &sid, true) { return Err(last(&format!("Не закрылся диск {r}"))); } shut.push(r); } }

            let mut net = Net::new(&sid_text(&sid)).ok_or("Не получилось закрыть сеть")?;
            if !net.set(false) { return Err("Не получилось закрыть сеть".into()); }

            if !session(&sid, true) || !station(&sid, true) { return Err(last("Не получилось пустить к экрану")); }
            // рисовать и создавать окна можно, переключать столы и подслушивать ввод через журнал — нет
            let sd = descriptor(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x200CF;;;{})", sid_text(&sid))).ok_or("Не получилось описать рабочий стол")?;
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
            let desk = CreateDesktopW(wide(DESK).as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, &sa);
            LocalFree(sd as _);
            if desk.is_null() { return Err(last("Не создался рабочий стол комнаты")); }

            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let port = windows_sys::Win32::System::IO::CreateIoCompletionPort(INVALID_HANDLE_VALUE, std::ptr::null_mut(), 0, 1);
            let a = JOBOBJECT_ASSOCIATE_COMPLETION_PORT { CompletionKey: 1 as _, CompletionPort: port };
            SetInformationJobObject(job, JobObjectAssociateCompletionPortInformation, &a as *const _ as _, std::mem::size_of_val(&a) as u32);
            let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            l.BasicLimitInformation.ActiveProcessLimit = 300;
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, &l as *const _ as _, std::mem::size_of_val(&l) as u32) == 0 { return Err(last("Не получилось ограничить программу")); }

            let box_ = home.join("Desktop");
            Ok(Keep { sid, token, hive: pi.hProfile, job, port, desk, net, home, box_, shut })
        }
    }

    /// запустить в комнате; возвращает процесс-пускатель
    pub fn launch(&self, file: &Path) -> Result<HANDLE, String> {
        unsafe {
            let mut env = std::ptr::null_mut();
            if windows_sys::Win32::System::Environment::CreateEnvironmentBlock(&mut env, self.token, 0) == 0 { return Err(last("Не собрались переменные среды")); }
            // программа, которая требует администратора, запустится без него
            let mut e: Vec<u16> = "__COMPAT_LAYER=RunAsInvoker\0".encode_utf16().collect();
            let p = env as *const u16;
            let mut n = 0;
            while *p.add(n) != 0 || *p.add(n + 1) != 0 { n += 1; }
            e.extend_from_slice(std::slice::from_raw_parts(p, n + 2));
            windows_sys::Win32::System::Environment::DestroyEnvironmentBlock(env);
            #[cfg(not(test))] let exe = mimi_exe().to_string_lossy().to_string();
            #[cfg(test)] let exe = windir().join(r"MimiOS\Mimi.exe").to_string_lossy().to_string();
            let mut line = wide(&format!("{} --room-run {}", quote_arg(&exe), quote_arg(&file.to_string_lossy())));
            let mut desk = wide(&format!(r"WinSta0\{DESK}"));
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of_val(&si) as u32;
            si.lpDesktop = desk.as_mut_ptr();
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let dir = wide(&self.box_.to_string_lossy());
            if CreateProcessWithTokenW(self.token, 0, wide(&exe).as_ptr(), line.as_mut_ptr(), CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT, e.as_ptr() as _, dir.as_ptr(), &si, &mut pi) == 0 { return Err(last("Программа не запустилась")); }
            if AssignProcessToJobObject(self.job, pi.hProcess) == 0 { let s = last("Программу не удалось удержать в комнате"); TerminateProcess(pi.hProcess, 1); CloseHandle(pi.hThread); CloseHandle(pi.hProcess); return Err(s); }
            ResumeThread(pi.hThread);
            CloseHandle(pi.hThread);
            Ok(pi.hProcess)
        }
    }

    /// показать стол комнаты
    pub fn show(&self) -> bool { unsafe { SwitchDesktop(self.desk) != 0 } }
    pub fn stop(&self) { unsafe { TerminateJobObject(self.job, 1); } kill_all(&self.sid); }

    /// программы остановлены, отчёт собран: убрать всё
    pub fn close(self) -> bool {
        self.stop();
        unsafe {
            windows_sys::Win32::UI::Shell::UnloadUserProfile(self.token, self.hive);
            CloseDesktop(self.desk);
            for h in [self.job, self.port, self.token] { CloseHandle(h); }
        }
        drop(self.net);
        wipe()
    }

    /// куст реестра временного пользователя
    pub fn reg(&self, path: &str) -> Vec<(String, String)> { let p = format!(r"{}\{path}", sid_text(&self.sid)); reg_values(HKEY_USERS, &p) }
}

/// вернуть обычный рабочий стол. Работает из любого процесса с высшими правами
pub fn home_desk() {
    unsafe {
        let d = OpenDesktopW(wide("Default").as_ptr(), 0, 0, DESKTOP_SWITCHDESKTOP);
        if !d.is_null() { SwitchDesktop(d); CloseDesktop(d); }
    }
}

/// `--room-run файл`: уже внутри, с правами временного пользователя
pub fn run_inside(file: &str) -> i32 {
    use windows_sys::Win32::UI::Shell::*;
    let (f, d) = (wide(file), wide(&Path::new(file).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()));
    unsafe {
        let _ = windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2);
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = std::mem::size_of_val(&i) as u32;
        // ждать, пока запустится; без вопроса «файл из интернета»
        i.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOZONECHECKS | SEE_MASK_FLAG_NO_UI;
        (i.lpFile, i.lpDirectory, i.nShow) = (f.as_ptr(), d.as_ptr(), 1);
        if ShellExecuteExW(&mut i) != 0 { 0 } else { GetLastError() as i32 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// С правами администратора, в виртуалке: программа внутри запускается и доходит до конца, комната убирается без следа
    #[test] #[ignore]
    fn starts_inside() {
        let k = Keep::build().unwrap();
        let h = k.launch(Path::new(r"C:\Windows\System32\whoami.exe")).unwrap();
        let mut c = 0u32;
        unsafe { WaitForSingleObject(h, 8000); GetExitCodeProcess(h, &mut c); CloseHandle(h); }
        assert!(k.close() && !left());
        assert_eq!(c, 0, "{c:#x}");
    }

    #[test]
    fn passwords_differ() { let (a, b) = (password(), password()); assert!(a != b && a.len() == 36); }

    /// одна запись появляется и исчезает, остальные на месте
    #[test]
    fn folder_shuts_and_opens() {
        let d = std::env::temp_dir().join(format!("mimi_room_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.to_string_lossy().to_string();
        // «Гости»: сам тест к ним не относится и папку потом удалит
        let mut sid = vec![0u8; 68];
        let mut n = 68u32;
        assert!(unsafe { CreateWellKnownSid(WinBuiltinGuestsSid, std::ptr::null_mut(), sid.as_mut_ptr() as _, &mut n) } != 0);
        sid.truncate(n as usize);
        let list = || run_capture("icacls.exe", &[&path]).unwrap().1;
        let was = list();
        assert!(disk(&path, &sid, true));
        let mid = list();
        assert!(mid.contains("(DENY)") || mid.contains("(N)"), "{mid}");
        assert!(disk(&path, &sid, true) && list() == mid, "второй раз запись не удваивается");
        assert!(disk(&path, &sid, false));
        assert!(!list().contains("(DENY)") && !list().contains("(N)"), "{was} {}", list());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sids() { let s = sid_of(&env("USERNAME")).unwrap(); assert!(sid_text(&s).starts_with("S-1-5-21-") && owned(std::process::id(), &s) && pids(&s).contains(&std::process::id())); }

    #[test]
    fn system_drive_stays_open() { let s = windir().to_string_lossy()[..3].to_uppercase(); assert!(!disks().iter().any(|d| d.0 == s)); }
}

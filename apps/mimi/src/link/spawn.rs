//! Запуск сервера для телефона с урезанными правами.
//!
//! Оболочка работает с высшими правами, а сервер читает чужие данные из сети, поэтому прав администратора и привилегий у него нет.
//! Уровень целостности при этом остаётся высоким: обычная программа не может ни прочитать его память, где лежат ключи телефонов,
//! ни вмешаться в него. Запускать другие программы ему тоже запрещено. Канал — безымянный, подключиться к нему со стороны нельзя.

use crate::util::*;
use std::fs::File;
use std::os::windows::io::FromRawHandle;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

struct H(HANDLE);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { CloseHandle(self.0); } } } }
// закрыть или подождать можно из любого потока
unsafe impl Send for H {}
unsafe impl Sync for H {}

pub struct Child { pub to: File, pub from: File, proc: H, _job: H }
/// отдельная ручка: завершить процесс из другого потока
pub struct Stop(H);
impl Stop { pub fn now(&self) { unsafe { TerminateProcess(self.0 .0, 1); } } }

impl Child {
    pub fn stopper(&self) -> Option<Stop> {
        let mut h = std::ptr::null_mut();
        unsafe { (DuplicateHandle(GetCurrentProcess(), self.proc.0, GetCurrentProcess(), &mut h, 0, 0, DUPLICATE_SAME_ACCESS) != 0).then(|| Stop(H(h))) }
    }
}

fn info(t: &H, what: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let (mut b, mut n) = (vec![0u64; 128], 0u32);
    (unsafe { GetTokenInformation(t.0, what, b.as_mut_ptr() as _, (b.len() * 8) as u32, &mut n) } != 0).then_some(b)
}
fn own_token(access: TOKEN_ACCESS_MASK) -> Option<H> { let mut t = std::ptr::null_mut(); (unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut t) } != 0).then(|| H(t)) }

fn level_of(t: &H) -> Option<u32> {
    let b = info(t, TokenIntegrityLevel)?;
    unsafe {
        let sid = (*(b.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        (n > 0).then(|| *GetSidSubAuthority(sid, n as u32 - 1))
    }
}
/// уровень целостности этого процесса: 0x2000 — обычный, 0x3000 — высокий
pub fn level() -> u32 { own_token(TOKEN_QUERY).and_then(|t| level_of(&t)).unwrap_or(0) }

/// хозяин процесса и уровень его прав
pub fn who(process: HANDLE) -> Option<(Vec<u8>, u32)> {
    unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut t) == 0 { return None; }
        let t = H(t);
        let b = info(&t, TokenUser)?;
        let sid = (*(b.as_ptr() as *const TOKEN_USER)).User.Sid;
        Some((std::slice::from_raw_parts(sid as *const u8, GetLengthSid(sid) as usize).to_vec(), level_of(&t)?))
    }
}

/// свои права без групп администраторов и без привилегий
fn token() -> Option<H> {
    unsafe {
        let me = own_token(TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT)?;
        let (mut admins, mut n) = ([0u64; 9], 72u32);
        if CreateWellKnownSid(WinBuiltinAdministratorsSid, std::ptr::null_mut(), admins.as_mut_ptr() as _, &mut n) == 0 { return None; }
        let off = SID_AND_ATTRIBUTES { Sid: admins.as_mut_ptr() as _, Attributes: 0 };
        let mut t = std::ptr::null_mut();
        if CreateRestrictedToken(me.0, DISABLE_MAX_PRIVILEGE | LUA_TOKEN, 1, &off, 0, std::ptr::null(), 0, std::ptr::null(), &mut t) == 0 { return None; }
        let t = H(t);
        // владелец новых файлов и событий — человек, а не группа администраторов, которой у процесса больше нет
        let user = info(&t, TokenUser)?;
        let sid = (*(user.as_ptr() as *const TOKEN_USER)).User.Sid;
        let own = TOKEN_OWNER { Owner: sid };
        if SetTokenInformation(t.0, TokenOwner, &own as *const _ as _, std::mem::size_of::<TOKEN_OWNER>() as u32) == 0 { return None; }
        let mut s = std::ptr::null_mut();
        if Authorization::ConvertSidToStringSidW(sid, &mut s) == 0 { return None; }
        let text = from_pwstr(s);
        LocalFree(s as _);
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(&format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{text})")).as_ptr(), 1, &mut sd, std::ptr::null_mut()) == 0 { return None; }
        let (mut has, mut def, mut acl) = (0, 0, std::ptr::null_mut());
        let ok = GetSecurityDescriptorDacl(sd, &mut has, &mut acl, &mut def) != 0 && has != 0 && {
            let d = TOKEN_DEFAULT_DACL { DefaultDacl: acl };
            // размер считается вместе с самим списком
            let size = std::mem::size_of::<TOKEN_DEFAULT_DACL>() as u32 + (*acl).AclSize as u32;
            SetTokenInformation(t.0, TokenDefaultDacl, &d as *const _ as _, size) != 0
        };
        LocalFree(sd as _);
        ok.then_some(t)
    }
}

/// обычный уровень целостности вместо высокого
fn lower(t: &H) -> bool {
    unsafe {
        let (mut sid, mut n) = ([0u64; 9], 72u32);
        if CreateWellKnownSid(WinMediumLabelSid, std::ptr::null_mut(), sid.as_mut_ptr() as _, &mut n) == 0 { return false; }
        let l = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: sid.as_mut_ptr() as _, Attributes: 0x20 } }; // SE_GROUP_INTEGRITY
        SetTokenInformation(t.0, TokenIntegrityLevel, &l as *const _ as _, std::mem::size_of_val(&l) as u32 + n) != 0
    }
}

/// у процесса ровно один ребёнок — ноль: сам себе он программ не запустит; упадёт оболочка — закроется и он
fn job() -> Option<H> {
    unsafe {
        let j = H(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
        if j.0.is_null() { return None; }
        let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        l.BasicLimitInformation.ActiveProcessLimit = 1;
        l.ProcessMemoryLimit = 400 << 20;
        (SetInformationJobObject(j.0, JobObjectExtendedLimitInformation, &l as *const _ as _, std::mem::size_of_val(&l) as u32) != 0).then_some(j)
    }
}

fn pipe() -> Option<(H, H)> { let (mut r, mut w) = (std::ptr::null_mut(), std::ptr::null_mut()); (unsafe { CreatePipe(&mut r, &mut w, std::ptr::null(), 1 << 16) } != 0).then(|| (H(r), H(w))) }
fn file(mut h: H) -> File { let f = unsafe { File::from_raw_handle(h.0 as _) }; h.0 = std::ptr::null_mut(); f }

fn why(s: &str) -> String { format!("{s}, ошибка {}", unsafe { GetLastError() }) }

pub fn start(exe: &std::path::Path) -> Result<Child, String> {
    let t = token().ok_or_else(|| why("права"))?;
    let j = job().ok_or_else(|| why("задание"))?;
    let name = exe.to_string_lossy();
    launch(t, j, &name, &format!("\"{name}\" --phone-link"), &windir().join("System32").to_string_lossy())
}

/// команда с телефона: процесс, его вывод и чем его остановить
pub struct Run { pub from: File, pub kill: Kill }
/// процесс и всё, что он запустил
#[derive(Clone)]
pub struct Kill(std::sync::Arc<(H, H)>);
impl Kill {
    pub fn now(&self) { unsafe { TerminateJobObject(self.0 .1 .0, 1); } }
    /// код выхода; None — за столько миллисекунд процесс не закончился
    pub fn code(&self, ms: u32) -> Option<i32> {
        let mut c = 0;
        unsafe { (WaitForSingleObject(self.0 .0 .0, ms) == WAIT_OBJECT_0 && GetExitCodeProcess(self.0 .0 .0, &mut c) != 0).then_some(c as i32) }
    }
}

/// выполнить команду cmd с обычными правами человека. Ввода у неё нет, ошибки идут вместе с выводом
pub fn command(text: &str) -> Result<(Run, Kill), String> {
    let t = token().filter(lower).ok_or_else(|| why("права"))?;
    // без «закрыть вместе с заданием»: программа с окном, запущенная командой, живёт и после неё
    let j = H(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) });
    if j.0.is_null() { return Err(why("задание")); }
    let exe = windir().join(r"System32\cmd.exe").to_string_lossy().to_string();
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| windir().to_string_lossy().to_string());
    let Child { from, proc, _job, .. } = launch(t, j, &exe, &format!("\"{exe}\" /d /s /c \"chcp 65001>nul&{text}\""), &home)?;
    let kill = Kill(std::sync::Arc::new((proc, _job)));
    Ok((Run { from, kill: kill.clone() }, kill))
}

/// запустить с этими правами в этом задании; ввод и вывод — через каналы
fn launch(t: H, j: H, name: &str, line: &str, dir: &str) -> Result<Child, String> {
    let ((r_in, w_in), (r_out, w_out)) = (pipe().ok_or_else(|| why("канал"))?, pipe().ok_or_else(|| why("канал"))?);
    unsafe {
        let mut size = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
        let mut buf = vec![0usize; size / std::mem::size_of::<usize>() + 1];
        let list = buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 { return Err(why("список")); }
        // процессу достаются только два конца канала и ничего больше из того, что открыто у оболочки
        let give = [r_in.0, w_out.0];
        for h in give { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT); }
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut ok = UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, give.as_ptr() as _, std::mem::size_of_val(&give), std::ptr::null_mut(), std::ptr::null()) != 0;
        if ok {
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = r_in.0;
            si.StartupInfo.hStdOutput = w_out.0;
            si.StartupInfo.hStdError = w_out.0;
            si.lpAttributeList = list;
            let mut cmd = wide(line);
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
            ok = CreateProcessAsUserW(t.0, wide(name).as_ptr(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, flags, std::ptr::null(), wide(dir).as_ptr(), &si.StartupInfo, &mut pi) != 0;
        }
        let e = why("запуск");
        DeleteProcThreadAttributeList(list);
        if !ok { return Err(e); }
        let (proc, thread) = (H(pi.hProcess), H(pi.hThread));
        if AssignProcessToJobObject(j.0, proc.0) == 0 { let e = why("задание"); TerminateProcess(proc.0, 1); return Err(e); }
        ResumeThread(thread.0);
        Ok(Child { to: file(w_in), from: file(r_out), proc, _job: j })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::json::J;
    use std::io::{BufRead, BufReader, Write};

    /// настоящий Mimi.exe: MIMI_EXE=путь. Слушает только 127.0.0.1, окон не открывает
    #[test]
    #[ignore = "нужен собранный Mimi.exe в MIMI_EXE"]
    fn real_process() {
        let exe = std::env::var("MIMI_EXE").expect("MIMI_EXE");
        let mut c = start(std::path::Path::new(&exe)).unwrap();
        writeln!(c.to, "{}", obj! { "bind" => "127.0.0.1", "port" => 47915u32, "pc" => "Проверка", "dir" => std::env::temp_dir().join("mimi_link_real").to_string_lossy().to_string() }).unwrap();
        let mut l = String::new();
        BufReader::new(c.from.try_clone().unwrap()).read_line(&mut l).unwrap();
        println!("{l}");
        let j = J::parse(&l).unwrap();
        assert!(j.u64("up").is_some() && j.flag("find") == Some(true));
        assert_eq!(j.u64("level"), Some(level() as u64));
        assert!(std::net::TcpStream::connect(("127.0.0.1", j.u64("up").unwrap() as u16)).is_ok());
        // канал закрылся — процесс уходит сам
        let Child { to, proc, .. } = c;
        drop(to);
        assert_eq!(unsafe { WaitForSingleObject(proc.0, 3000) }, WAIT_OBJECT_0);
    }
}

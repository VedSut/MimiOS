//! Устройства и их драйверы (SetupAPI): что подключено, какой драйвер, у кого проблема.


use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Properties::DEVPROPKEY;

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub class: String,
    pub group: Group,
    pub hwid: String,
    pub provider: String,
    pub version: String,
    pub date: String,
    /// 0 — работает; иначе код проблемы CM_PROB_* (28 — нет драйвера, 22 — выключено)
    pub problem: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group { Missing, Video, Sound, Network, Bluetooth, Input, Storage, Usb, Camera, Monitor, Cpu, System }

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Missing => "Без драйвера или с ошибкой",
            Group::Video => "Видеокарта",
            Group::Sound => "Звук",
            Group::Network => "Сеть",
            Group::Bluetooth => "Bluetooth",
            Group::Input => "Клавиатура, мышь и HID",
            Group::Storage => "Диски и контроллеры",
            Group::Usb => "USB",
            Group::Camera => "Камеры",
            Group::Monitor => "Мониторы",
            Group::Cpu => "Процессор",
            Group::System => "Системные устройства",
        }
    }
}

fn group_of(class: &str) -> Option<Group> {
    Some(match class.to_ascii_lowercase().as_str() {
        "display" => Group::Video,
        "media" | "audioendpoint" => Group::Sound,
        "net" => Group::Network,
        "bluetooth" => Group::Bluetooth,
        "keyboard" | "mouse" | "hidclass" => Group::Input,
        "diskdrive" | "cdrom" | "scsiadapter" | "hdc" | "scsiraid" => Group::Storage,
        "usb" | "usbdevice" => Group::Usb,
        "camera" | "image" => Group::Camera,
        "monitor" => Group::Monitor,
        "processor" => Group::Cpu,
        // служебное, которое пользователю ничего не говорит
        "volume" | "volumesnapshot" | "softwaredevice" | "softwarecomponent" | "legacydriver" | "printqueue" | "wpd" => return None,
        _ => Group::System,
    })
}

const DRV: GUID = GUID { data1: 0xa8b865dd, data2: 0x2e3d, data3: 0x4094, data4: [0xad, 0x97, 0xe5, 0x93, 0xa7, 0x0c, 0x75, 0xd6] };

fn reg_prop(set: HDEVINFO, di: &mut SP_DEVINFO_DATA, prop: u32) -> String {
    let mut buf = [0u16; 512];
    let mut need = 0u32;
    let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set, di, prop, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, (buf.len() * 2) as u32, &mut need) };
    if ok == 0 { return String::new(); }
    // для MULTI_SZ (HARDWAREID) — первая строка
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn dev_prop(set: HDEVINFO, di: &mut SP_DEVINFO_DATA, pid: u32) -> Option<Vec<u8>> {
    let key = DEVPROPKEY { fmtid: DRV, pid };
    let mut ty = 0u32;
    let mut buf = vec![0u8; 512];
    let mut need = 0u32;
    let ok = unsafe { SetupDiGetDevicePropertyW(set, di, &key, &mut ty, buf.as_mut_ptr(), buf.len() as u32, &mut need, 0) };
    if ok == 0 { return None; }
    buf.truncate(need as usize);
    Some(buf)
}

fn utf16(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&w)
}

/// все подключённые устройства; сначала проблемные
pub fn list() -> Vec<Device> {
    let mut out = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if set == -1 || set == 0 { return out; }
        let mut i = 0;
        loop {
            let mut di: SP_DEVINFO_DATA = std::mem::zeroed();
            di.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut di) == 0 { break; }
            i += 1;
            let class = reg_prop(set, &mut di, SPDRP_CLASS);
            let hwid = reg_prop(set, &mut di, SPDRP_HARDWAREID);
            let mut name = reg_prop(set, &mut di, SPDRP_FRIENDLYNAME);
            if name.is_empty() { name = reg_prop(set, &mut di, SPDRP_DEVICEDESC); }
            let (mut st, mut prob) = (0u32, 0u32);
            let cr = CM_Get_DevNode_Status(&mut st, &mut prob, di.DevInst, 0);
            let problem = if cr == CR_SUCCESS && st & DN_HAS_PROBLEM != 0 { prob.max(1) } else { 0 };
            // виртуальные сетевые адаптеры Windows (WAN Miniport и т. п.)
            if hwid.to_ascii_lowercase().starts_with("ms_") || hwid.to_ascii_lowercase().starts_with("swd\\") && problem == 0 { continue; }
            let group = if problem != 0 { Group::Missing } else {
                match group_of(&class) { Some(g) => g, None => continue }
            };
            if name.is_empty() { name = if hwid.is_empty() { "Неизвестное устройство".into() } else { hwid.clone() }; }
            let provider = dev_prop(set, &mut di, 9).map(|b| utf16(&b)).unwrap_or_default();
            let version = dev_prop(set, &mut di, 3).map(|b| utf16(&b)).unwrap_or_default();
            let date = dev_prop(set, &mut di, 2).filter(|b| b.len() >= 8).map(|b| {
                let ft = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
                // FILETIME → год
                let secs = ft / 10_000_000;
                let year = 1601 + (secs as f64 / 31_556_952.0) as u64;
                year.to_string()
            }).unwrap_or_default();
            out.push(Device { name, class, group, hwid, provider, version, date, problem });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out.sort_by(|a, b| a.group.cmp(&b.group).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// коды всех подключённых устройств без драйвера: точные и совместимые
pub fn lacking() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES);
        if set == -1 || set == 0 { return out; }
        for i in 0.. {
            let mut di: SP_DEVINFO_DATA = std::mem::zeroed();
            di.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut di) == 0 { break; }
            let (mut st, mut prob) = (0u32, 0u32);
            if CM_Get_DevNode_Status(&mut st, &mut prob, di.DevInst, 0) != CR_SUCCESS || st & DN_HAS_PROBLEM == 0 || !matches!(prob, 1 | 18 | 28) { continue; }
            for prop in [SPDRP_HARDWAREID, SPDRP_COMPATIBLEIDS] {
                let (mut buf, mut need) = ([0u16; 4096], 0u32);
                if SetupDiGetDeviceRegistryPropertyW(set, &di, prop, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, (buf.len() * 2) as u32, &mut need) == 0 { continue; }
                out.extend(String::from_utf16_lossy(&buf[..need as usize / 2]).split('\0').filter(|s| !s.is_empty()).map(str::to_string));
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// понятное описание проблемы
pub fn problem_text(code: u32) -> String {
    match code {
        28 | 1 | 18 => "Драйвер не установлен".into(),
        22 => "Устройство выключено".into(),
        10 => "Не запускается (код 10)".into(),
        31 | 39 => "Драйвер не загрузился".into(),
        43 => "Устройство сообщило об ошибке (код 43)".into(),
        45 => "Сейчас не подключено".into(),
        52 => "Драйвер без цифровой подписи".into(),
        n => format!("Проблема, код {n}"),
    }
}

/// строка для поиска драйвера в интернете: VEN/DEV без лишних хвостов
pub fn search_id(hwid: &str) -> String {
    let parts: Vec<&str> = hwid.split('&').collect();
    let keep: Vec<&str> = parts.iter().copied().filter(|p| {
        let u = p.to_ascii_uppercase();
        u.contains("VEN_") || u.contains("DEV_") || u.contains("VID_") || u.contains("PID_") || !u.contains('_')
    }).take(2).collect();
    if keep.is_empty() { hwid.to_string() } else { keep.join("&") }
}

pub fn summary(v: &[Device]) -> (usize, usize) {
    (v.iter().filter(|d| d.problem != 0).count(), v.len())
}


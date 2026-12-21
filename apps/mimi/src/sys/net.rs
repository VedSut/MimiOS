//! Сеть: состояние, Wi-Fi (список, подключение с паролем), адаптеры, счётчики трафика.

use crate::util::{from_pwstr, from_wide, wide};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::WiFi::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link { None, Ethernet, Wifi(u8) }

#[derive(Clone, Debug)]
pub struct Status { pub link: Link, pub name: String }

#[derive(Clone, Debug)]
pub struct Adapter { pub name: String, pub desc: String, pub wifi: bool, pub up: bool, pub ipv4: String, pub mac: String, pub speed: u64, pub gateway: bool }

pub fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    unsafe {
        let mut size: u32 = 32 * 1024;
        let mut buf: Vec<u8> = vec![0; size as usize];
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut r = GetAdaptersAddresses(0, flags, std::ptr::null(), buf.as_mut_ptr() as _, &mut size);
        if r == ERROR_BUFFER_OVERFLOW {
            buf = vec![0; size as usize];
            r = GetAdaptersAddresses(0, flags, std::ptr::null(), buf.as_mut_ptr() as _, &mut size);
        }
        if r != 0 { return out; }
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            p = a.Next;
            if a.IfType == 24 || a.IfType == 131 { continue; } // петля и туннели
            let mut ipv4 = String::new();
            let mut u = a.FirstUnicastAddress;
            while !u.is_null() {
                let sa = (*u).Address.lpSockaddr;
                if !sa.is_null() && (*sa).sa_family == 2 {
                    let d = &(*sa).sa_data;
                    ipv4 = format!("{}.{}.{}.{}", d[2] as u8, d[3] as u8, d[4] as u8, d[5] as u8);
                    break;
                }
                u = (*u).Next;
            }
            let mac = a.PhysicalAddress[..a.PhysicalAddressLength.min(8) as usize].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
            out.push(Adapter {
                name: from_pwstr(a.FriendlyName),
                desc: from_pwstr(a.Description),
                wifi: a.IfType == 71,
                up: a.OperStatus == 1,
                ipv4,
                mac,
                speed: a.TransmitLinkSpeed,
                gateway: !a.FirstGatewayAddress.is_null(),
            });
        }
    }
    out
}

/// суммарные байты (приём, передача) по физическим адаптерам
pub fn counters() -> (u64, u64) {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t) != 0 || t.is_null() { return (0, 0); }
        let n = (*t).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), n);
        let (mut i, mut o) = (0u64, 0u64);
        for r in rows {
            if r.InterfaceAndOperStatusFlags._bitfield & 1 == 0 { continue; } // только «железные» интерфейсы
            if r.Type == 24 { continue; }
            i += r.InOctets;
            o += r.OutOctets;
        }
        FreeMibTable(t as _);
        (i, o)
    }
}

struct Wlan { h: HANDLE, ifs: Vec<windows_sys::core::GUID> }

impl Wlan {
    fn open() -> Option<Wlan> {
        unsafe {
            let mut ver = 0u32;
            let mut h: HANDLE = std::ptr::null_mut();
            if WlanOpenHandle(2, std::ptr::null(), &mut ver, &mut h) != 0 { return None; }
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            let mut ifs = Vec::new();
            if WlanEnumInterfaces(h, std::ptr::null(), &mut list) == 0 && !list.is_null() {
                let n = (*list).dwNumberOfItems as usize;
                let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), n);
                for it in items { ifs.push(it.InterfaceGuid); }
                WlanFreeMemory(list as _);
            }
            Some(Wlan { h, ifs })
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) { unsafe { WlanCloseHandle(self.h, std::ptr::null()); } }
}

pub fn has_wifi() -> bool { Wlan::open().map(|w| !w.ifs.is_empty()).unwrap_or(false) }

/// текущее Wi-Fi подключение: (SSID, качество 0..100)
fn wifi_current(w: &Wlan) -> Option<(String, u32)> {
    unsafe {
        for g in &w.ifs {
            let mut size = 0u32;
            let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
            if WlanQueryInterface(w.h, g, wlan_intf_opcode_current_connection, std::ptr::null(), &mut size, &mut data, std::ptr::null_mut()) == 0 && !data.is_null() {
                let a = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                let ok = a.isState == wlan_interface_state_connected;
                let s = &a.wlanAssociationAttributes.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..s.uSSIDLength.min(32) as usize]).to_string();
                let q = a.wlanAssociationAttributes.wlanSignalQuality;
                WlanFreeMemory(data);
                if ok { return Some((ssid, q)); }
            }
        }
    }
    None
}

pub fn status() -> Status {
    let ads = adapters();
    if let Some(w) = Wlan::open() {
        if let Some((ssid, q)) = wifi_current(&w) {
            let bars = match q { 0..=20 => 1, 21..=45 => 2, 46..=70 => 3, _ => 4 };
            return Status { link: Link::Wifi(bars), name: ssid };
        }
    }
    if let Some(a) = ads.iter().find(|a| a.up && a.gateway && !a.wifi) {
        return Status { link: Link::Ethernet, name: a.name.clone() };
    }
    Status { link: Link::None, name: String::new() }
}

#[derive(Clone, Debug)]
pub struct WifiNet { pub ssid: String, pub signal: u32, pub secured: bool, pub connected: bool, pub profile: String }

pub fn wifi_scan() {
    if let Some(w) = Wlan::open() {
        unsafe { for g in &w.ifs { WlanScan(w.h, g, std::ptr::null(), std::ptr::null(), std::ptr::null()); } }
    }
}

pub fn wifi_list() -> Vec<WifiNet> {
    let mut out: Vec<WifiNet> = Vec::new();
    let Some(w) = Wlan::open() else { return out };
    unsafe {
        for g in &w.ifs {
            let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            if WlanGetAvailableNetworkList(w.h, g, 0, std::ptr::null(), &mut list) != 0 || list.is_null() { continue; }
            let n = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((*list).Network.as_ptr(), n);
            for it in items {
                let s = &it.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..s.uSSIDLength.min(32) as usize]).to_string();
                if ssid.is_empty() { continue; }
                let connected = it.dwFlags & 1 != 0;
                let profile = from_wide(&it.strProfileName);
                if let Some(e) = out.iter_mut().find(|e| e.ssid == ssid) {
                    e.signal = e.signal.max(it.wlanSignalQuality);
                    e.connected |= connected;
                    if e.profile.is_empty() { e.profile = profile; }
                } else {
                    out.push(WifiNet { ssid, signal: it.wlanSignalQuality, secured: it.bSecurityEnabled != 0, connected, profile });
                }
            }
            WlanFreeMemory(list as _);
        }
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
    out
}

fn xml_esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;") }

/// подключиться; если профиля нет — создать (WPA2-Personal с паролем или открытая сеть)
pub fn wifi_connect(net: &WifiNet, password: Option<&str>) -> Result<(), String> {
    let w = Wlan::open().ok_or("Служба Wi-Fi недоступна")?;
    let g = *w.ifs.first().ok_or("Нет Wi-Fi адаптера")?;
    unsafe {
        let mut profile = net.profile.clone();
        if profile.is_empty() || password.is_some() {
            let hex: String = net.ssid.bytes().map(|b| format!("{b:02X}")).collect();
            let sec = match (net.secured, password) {
                (true, Some(pw)) => format!("<security><authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey></security>", xml_esc(pw)),
                (true, None) => return Err("Нужен пароль".into()),
                (false, _) => "<security><authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption></security>".into(),
            };
            let xml = format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{n}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{n}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM>{sec}</MSM></WLANProfile>", n = xml_esc(&net.ssid));
            let xw = wide(&xml);
            let mut reason = 0u32;
            let r = WlanSetProfile(w.h, &g, 0, xw.as_ptr(), std::ptr::null(), 1, std::ptr::null(), &mut reason);
            if r != 0 { return Err(format!("Не удалось сохранить сеть (код {r}, причина {reason})")); }
            profile = net.ssid.clone();
        }
        let pw = wide(&profile);
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: pw.as_ptr(),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_any,
            dwFlags: 0,
        };
        let r = WlanConnect(w.h, &g, &params, std::ptr::null());
        if r != 0 { return Err(format!("Не удалось подключиться (код {r})")); }
    }
    Ok(())
}

pub fn wifi_disconnect() {
    if let Some(w) = Wlan::open() {
        unsafe { for g in &w.ifs { WlanDisconnect(w.h, g, std::ptr::null()); } }
    }
}

pub fn wifi_forget(profile: &str) {
    if let Some(w) = Wlan::open() {
        let p = wide(profile);
        unsafe { for g in &w.ifs { WlanDeleteProfile(w.h, g, p.as_ptr(), std::ptr::null()); } }
    }
}

//! Виджеты и векторные значки, общие для всех приложений MimiOS.

use crate::gfx::{caret_positions, Canvas, Rgba, F};
use crate::host::{Cursor, Ui};
use tiny_skia::PathBuilder;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub fn id(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    h | 1
}
pub fn idn(base: &str, n: usize) -> u64 { id(base) ^ ((n as u64 + 1).wrapping_mul(0x9E3779B97F4A7C15)) | 1 }

// ------------------------------------------------------------------ значки

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ic {
    Back, Forward, Up, Close, Min, Max, Restore, Search, Gear, Power, Restart, Sleep, Logout, Lock,
    Grid, List, Plus, Trash, Copy, Cut, Paste, Pencil, Refresh, Wifi(u8), Ethernet, NoNet, Speaker(u8), Mute,
    Battery(u8, bool), ChevDown, ChevUp, ChevRight, ChevLeft, Check, Dots, Home, Folder, Star, Pin, User,
    Moon, Sun, Cpu, Ram, Disk, Net, Apps, Sort, External, Info, Warn, Download, Calendar, Bluetooth,
    Display, Palette, Shield, Terminal, Puzzle, Rocket, Paw, Bell, Keyboard, Undo, Image, Music, Video, Doc,
    Desktop, Drive, Usb, Eye, Hide, Task, Globe, Calc, Clock, Heart, Sliders, Tray,
    Cloud, Rain, Snow, Fog, Storm, PartSun,
    Play, Pause, PrevTrack, NextTrack, Gamepad, Columns, Camera, VirusTotal,
    Mouse, Headset, Bolt,
    Pointer, Arrow, Line, Marker, Letter, One, Crop, Redo,
}

struct P { pb: PathBuilder, x: f32, y: f32, k: f32 }
impl P {
    fn new(x: f32, y: f32, size: f32) -> Self { P { pb: PathBuilder::new(), x, y, k: size / 24.0 } }
    fn m(&mut self, a: f32, b: f32) -> &mut Self { self.pb.move_to(self.x + a * self.k, self.y + b * self.k); self }
    fn l(&mut self, a: f32, b: f32) -> &mut Self { self.pb.line_to(self.x + a * self.k, self.y + b * self.k); self }
    fn q(&mut self, a: f32, b: f32, c: f32, d: f32) -> &mut Self {
        self.pb.quad_to(self.x + a * self.k, self.y + b * self.k, self.x + c * self.k, self.y + d * self.k); self
    }
    fn z(&mut self) -> &mut Self { self.pb.close(); self }
    fn rr(&mut self, a: f32, b: f32, w: f32, h: f32, r: f32) -> &mut Self {
        let (x, y, w, h, r) = (self.x + a * self.k, self.y + b * self.k, w * self.k, h * self.k, r * self.k);
        if let Some(p) = crate::gfx::rrect_path(x, y, w, h, r) { self.pb.push_path(&p); }
        self
    }
    fn circ(&mut self, cx: f32, cy: f32, r: f32) -> &mut Self {
        if let Some(p) = PathBuilder::from_circle(self.x + cx * self.k, self.y + cy * self.k, r * self.k) { self.pb.push_path(&p); }
        self
    }
    fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> &mut Self {
        let n = 16;
        for i in 0..=n {
            let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            let (px, py) = (cx + r * a.sin(), cy - r * a.cos());
            if i == 0 { self.m(px, py); } else { self.l(px, py); }
        }
        self
    }
    fn finish(self) -> Option<tiny_skia::Path> { self.pb.finish() }
}

/// нарисовать значок в квадрате size (dp)
pub fn icon(c: &mut Canvas, ic: Ic, x: f32, y: f32, size: f32, col: Rgba) {
    let sw = (size / 24.0 * 1.9).max(1.2);
    let mut p = P::new(x, y, size);
    let mut fill: Option<tiny_skia::Path> = None;
    match ic {
        Ic::Back => { p.m(15.0, 5.0).l(8.0, 12.0).l(15.0, 19.0); }
        Ic::Forward => { p.m(9.0, 5.0).l(16.0, 12.0).l(9.0, 19.0); }
        Ic::ChevLeft => { p.m(14.0, 7.0).l(9.0, 12.0).l(14.0, 17.0); }
        Ic::ChevRight => { p.m(10.0, 7.0).l(15.0, 12.0).l(10.0, 17.0); }
        Ic::ChevDown => { p.m(7.0, 10.0).l(12.0, 15.0).l(17.0, 10.0); }
        Ic::ChevUp => { p.m(7.0, 14.0).l(12.0, 9.0).l(17.0, 14.0); }
        Ic::Up => { p.m(12.0, 19.0).l(12.0, 5.0).m(6.0, 11.0).l(12.0, 5.0).l(18.0, 11.0); }
        Ic::Download => { p.m(12.0, 4.0).l(12.0, 15.0).m(7.0, 10.0).l(12.0, 15.0).l(17.0, 10.0).m(5.0, 19.5).l(19.0, 19.5); }
        Ic::Close => { p.m(6.5, 6.5).l(17.5, 17.5).m(17.5, 6.5).l(6.5, 17.5); }
        Ic::Min => { p.m(6.0, 12.5).l(18.0, 12.5); }
        Ic::Max => { p.rr(6.0, 6.0, 12.0, 12.0, 2.0); }
        Ic::Restore => { p.rr(5.5, 8.5, 10.0, 10.0, 2.0).m(9.0, 5.5).l(16.5, 5.5).q(18.5, 5.5, 18.5, 7.5).l(18.5, 15.0); }
        Ic::Search => { p.circ(10.5, 10.5, 5.5).m(14.8, 14.8).l(19.5, 19.5); }
        Ic::Gear => {
            p.circ(12.0, 12.0, 3.0);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                p.m(12.0 + 6.0 * a.sin(), 12.0 - 6.0 * a.cos()).l(12.0 + 8.6 * a.sin(), 12.0 - 8.6 * a.cos());
            }
            p.circ(12.0, 12.0, 6.0);
        }
        Ic::Power => { p.m(12.0, 4.0).l(12.0, 11.0).arc(12.0, 13.0, 7.0, 40.0, 320.0); }
        Ic::Restart => { p.arc(12.0, 12.0, 7.0, 60.0, 340.0).m(14.5, 3.5).l(18.2, 5.0).l(17.0, 8.8); }
        Ic::Sleep | Ic::Moon => { p.m(15.0, 4.5).q(8.0, 5.5, 7.5, 12.5).q(8.0, 19.5, 15.5, 19.5).q(19.0, 19.0, 20.0, 16.5).q(12.5, 17.0, 12.0, 11.5).q(12.0, 7.0, 15.0, 4.5); }
        Ic::Logout => { p.m(10.0, 5.0).l(6.0, 5.0).l(6.0, 19.0).l(10.0, 19.0).m(11.0, 12.0).l(19.0, 12.0).m(15.5, 8.5).l(19.0, 12.0).l(15.5, 15.5); }
        Ic::Lock => { p.rr(6.0, 10.5, 12.0, 9.0, 2.0).m(8.5, 10.5).l(8.5, 8.0).q(8.5, 4.5, 12.0, 4.5).q(15.5, 4.5, 15.5, 8.0).l(15.5, 10.5); }
        Ic::Grid | Ic::Apps => { p.rr(5.0, 5.0, 5.5, 5.5, 1.5).rr(13.5, 5.0, 5.5, 5.5, 1.5).rr(5.0, 13.5, 5.5, 5.5, 1.5).rr(13.5, 13.5, 5.5, 5.5, 1.5); }
        Ic::List => { p.m(9.0, 7.0).l(19.0, 7.0).m(9.0, 12.0).l(19.0, 12.0).m(9.0, 17.0).l(19.0, 17.0).m(5.0, 7.0).l(5.2, 7.0).m(5.0, 12.0).l(5.2, 12.0).m(5.0, 17.0).l(5.2, 17.0); }
        Ic::Plus => { p.m(12.0, 5.5).l(12.0, 18.5).m(5.5, 12.0).l(18.5, 12.0); }
        Ic::Trash => { p.m(5.0, 7.0).l(19.0, 7.0).m(9.5, 7.0).l(9.5, 4.5).l(14.5, 4.5).l(14.5, 7.0).m(7.0, 7.0).l(8.0, 19.5).l(16.0, 19.5).l(17.0, 7.0).m(10.5, 10.5).l(10.5, 16.0).m(13.5, 10.5).l(13.5, 16.0); }
        Ic::Copy => { p.rr(8.5, 8.5, 10.5, 10.5, 2.0).m(15.5, 8.5).l(15.5, 6.5).q(15.5, 5.0, 14.0, 5.0).l(6.5, 5.0).q(5.0, 5.0, 5.0, 6.5).l(5.0, 14.0).q(5.0, 15.5, 6.5, 15.5).l(8.5, 15.5); }
        Ic::Cut => { p.circ(7.0, 17.0, 2.5).circ(17.0, 17.0, 2.5).m(8.8, 15.2).l(16.0, 5.0).m(15.2, 15.2).l(8.0, 5.0); }
        Ic::Paste => { p.rr(6.0, 5.5, 12.0, 14.0, 2.0).rr(9.0, 3.5, 6.0, 4.0, 1.2).m(9.0, 11.5).l(15.0, 11.5).m(9.0, 15.0).l(13.0, 15.0); }
        Ic::Pencil => { p.m(5.0, 19.0).l(6.0, 15.0).l(15.5, 5.5).l(18.5, 8.5).l(9.0, 18.0).z().m(13.5, 7.5).l(16.5, 10.5); }
        Ic::Refresh => { p.arc(12.0, 12.0, 7.0, 30.0, 300.0).m(17.8, 4.0).l(18.2, 8.3).l(14.0, 8.5); }
        Ic::Undo => { p.m(9.0, 6.0).l(5.0, 10.0).l(9.0, 14.0).m(5.0, 10.0).l(14.0, 10.0).q(19.0, 10.0, 19.0, 14.5).q(19.0, 19.0, 14.0, 19.0).l(10.0, 19.0); }
        Ic::Wifi(level) => {
            let lv = level.min(4);
            let dim = col.a(col.3 / 3);
            let mut bg = P::new(x, y, size);
            for (i, r) in [(1u8, 0.0f32), (2, 4.5), (3, 8.5), (4, 12.5)] {
                let (pp, _cc) = if i <= lv { (&mut p, col) } else { (&mut bg, dim) };
                if i == 1 { pp.circ(12.0, 18.0, 1.3); } else { pp.arc(12.0, 18.0, r, -45.0, 45.0); }
            }
            if let Some(path) = bg.finish() { c.path_stroke(&path, sw, dim); }
        }
        Ic::Ethernet => { p.rr(8.0, 4.0, 8.0, 6.0, 1.5).m(12.0, 10.0).l(12.0, 14.0).m(5.0, 14.0).l(19.0, 14.0).m(5.0, 14.0).l(5.0, 18.0).m(12.0, 14.0).l(12.0, 18.0).m(19.0, 14.0).l(19.0, 18.0).rr(3.5, 18.0, 3.0, 2.5, 0.5).rr(10.5, 18.0, 3.0, 2.5, 0.5).rr(17.5, 18.0, 3.0, 2.5, 0.5); }
        Ic::NoNet => { p.arc(12.0, 18.0, 12.5, -45.0, 45.0).arc(12.0, 18.0, 8.5, -45.0, 45.0).m(4.0, 4.0).l(20.0, 20.0); }
        Ic::Speaker(level) => {
            p.m(4.5, 9.5).l(8.0, 9.5).l(12.5, 5.5).l(12.5, 18.5).l(8.0, 14.5).l(4.5, 14.5).z();
            if level >= 1 { p.arc(13.0, 12.0, 3.5, 40.0, 140.0); }
            if level >= 2 { p.arc(13.0, 12.0, 6.5, 40.0, 140.0); }
        }
        Ic::Mute => { p.m(4.5, 9.5).l(8.0, 9.5).l(12.5, 5.5).l(12.5, 18.5).l(8.0, 14.5).l(4.5, 14.5).z().m(15.5, 9.5).l(20.0, 14.5).m(20.0, 9.5).l(15.5, 14.5); }
        Ic::Battery(pct, charging) => {
            p.rr(3.5, 7.5, 15.0, 9.0, 2.0).m(20.5, 10.5).l(20.5, 13.5);
            let w = 11.0 * pct.min(100) as f32 / 100.0;
            let mut f = P::new(x, y, size);
            f.rr(5.5, 9.5, w.max(0.5), 5.0, 1.0);
            fill = f.finish();
            if charging { p.m(12.0, 5.0).l(9.5, 12.0).l(12.5, 12.0).l(10.0, 19.0); }
        }
        Ic::Check => { p.m(5.5, 12.5).l(10.0, 17.0).l(18.5, 7.5); }
        Ic::Dots => {
            let mut f = P::new(x, y, size);
            f.circ(6.0, 12.0, 1.6).circ(12.0, 12.0, 1.6).circ(18.0, 12.0, 1.6);
            fill = f.finish();
        }
        Ic::Home => { p.m(4.5, 11.0).l(12.0, 4.5).l(19.5, 11.0).m(6.5, 9.5).l(6.5, 19.0).l(17.5, 19.0).l(17.5, 9.5).m(10.0, 19.0).l(10.0, 14.0).l(14.0, 14.0).l(14.0, 19.0); }
        Ic::Folder => { p.m(4.0, 7.0).q(4.0, 5.0, 6.0, 5.0).l(10.0, 5.0).l(12.0, 7.0).l(18.0, 7.0).q(20.0, 7.0, 20.0, 9.0).l(20.0, 17.0).q(20.0, 19.0, 18.0, 19.0).l(6.0, 19.0).q(4.0, 19.0, 4.0, 17.0).z(); }
        Ic::Star => {
            for i in 0..10 {
                let a = (i as f32 * 36.0).to_radians();
                let r = if i % 2 == 0 { 8.0 } else { 3.6 };
                let (px, py) = (12.0 + r * a.sin(), 12.5 - r * a.cos());
                if i == 0 { p.m(px, py); } else { p.l(px, py); }
            }
            p.z();
        }
        Ic::Pin => { p.m(9.0, 4.5).l(15.0, 4.5).m(10.0, 4.5).l(10.0, 10.0).l(7.0, 14.0).l(17.0, 14.0).l(14.0, 10.0).l(14.0, 4.5).m(12.0, 14.0).l(12.0, 20.0); }
        Ic::User => { p.circ(12.0, 8.5, 3.8).m(5.0, 19.5).q(5.5, 14.0, 12.0, 14.0).q(18.5, 14.0, 19.0, 19.5); }
        Ic::Cloud => { p.m(7.0, 18.0).q(3.0, 18.0, 3.0, 14.5).q(3.0, 11.0, 7.0, 11.0).q(8.0, 6.0, 12.5, 6.0).q(17.0, 6.0, 17.5, 10.5).q(21.0, 11.0, 21.0, 14.5).q(21.0, 18.0, 17.0, 18.0).z(); }
        Ic::Rain | Ic::Snow | Ic::Storm => {
            p.m(7.0, 15.0).q(3.0, 15.0, 3.0, 11.5).q(3.0, 8.0, 7.0, 8.0).q(8.0, 3.5, 12.5, 3.5).q(17.0, 3.5, 17.5, 7.5).q(21.0, 8.0, 21.0, 11.5).q(21.0, 15.0, 17.0, 15.0).z();
            match ic {
                Ic::Rain => { p.m(8.0, 17.5).l(7.0, 20.5).m(12.0, 17.5).l(11.0, 20.5).m(16.0, 17.5).l(15.0, 20.5); }
                Ic::Snow => { p.circ(8.0, 19.0, 0.7).circ(12.0, 20.0, 0.7).circ(16.0, 19.0, 0.7); }
                _ => { p.m(12.5, 16.0).l(10.5, 19.0).l(13.5, 19.0).l(11.5, 22.0); }
            }
        }
        Ic::Fog => { p.m(4.0, 9.0).l(20.0, 9.0).m(6.0, 13.0).l(18.0, 13.0).m(4.0, 17.0).l(20.0, 17.0); }
        Ic::PartSun => {
            p.circ(9.0, 9.0, 3.0);
            for i in 0..6 {
                let a = (i as f32 * 60.0 - 30.0).to_radians();
                p.m(9.0 + 5.0 * a.sin(), 9.0 - 5.0 * a.cos()).l(9.0 + 6.5 * a.sin(), 9.0 - 6.5 * a.cos());
            }
            p.m(9.0, 20.0).q(5.5, 20.0, 5.5, 17.0).q(5.5, 14.0, 9.0, 14.0).q(10.0, 10.5, 14.0, 10.5).q(18.0, 10.5, 18.5, 14.0).q(21.0, 14.5, 21.0, 17.0).q(21.0, 20.0, 18.0, 20.0).z();
        }
        Ic::Sun => {
            p.circ(12.0, 12.0, 4.0);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                p.m(12.0 + 6.5 * a.sin(), 12.0 - 6.5 * a.cos()).l(12.0 + 8.5 * a.sin(), 12.0 - 8.5 * a.cos());
            }
        }
        Ic::Cpu => {
            p.rr(7.0, 7.0, 10.0, 10.0, 2.0).rr(10.0, 10.0, 4.0, 4.0, 0.8);
            for v in [9.5f32, 12.0, 14.5] {
                p.m(v, 4.0).l(v, 7.0).m(v, 17.0).l(v, 20.0).m(4.0, v).l(7.0, v).m(17.0, v).l(20.0, v);
            }
        }
        Ic::Ram => { p.rr(3.5, 7.5, 17.0, 8.0, 1.5).m(7.0, 10.5).l(7.0, 12.5).m(10.5, 10.5).l(10.5, 12.5).m(14.0, 10.5).l(14.0, 12.5).m(17.0, 10.5).l(17.0, 12.5).m(6.0, 15.5).l(6.0, 18.0).m(18.0, 15.5).l(18.0, 18.0); }
        Ic::Disk | Ic::Drive => { p.rr(4.0, 6.0, 16.0, 12.0, 2.5).m(4.0, 13.0).l(20.0, 13.0).circ(16.5, 15.5, 0.6); }
        Ic::Usb => { p.rr(8.0, 9.0, 8.0, 11.0, 2.0).rr(9.5, 4.0, 5.0, 5.0, 0.8); }
        Ic::Net => { p.m(8.0, 4.5).l(8.0, 19.0).m(4.5, 8.0).l(8.0, 4.5).l(11.5, 8.0).m(16.0, 19.5).l(16.0, 5.0).m(12.5, 16.0).l(16.0, 19.5).l(19.5, 16.0); }
        Ic::Sort => { p.m(8.0, 5.0).l(8.0, 19.0).m(5.0, 16.0).l(8.0, 19.0).l(11.0, 16.0).m(13.0, 7.0).l(19.0, 7.0).m(13.0, 11.0).l(17.5, 11.0).m(13.0, 15.0).l(16.0, 15.0); }
        Ic::External => { p.m(13.0, 5.0).l(19.0, 5.0).l(19.0, 11.0).m(19.0, 5.0).l(11.0, 13.0).m(17.0, 14.0).l(17.0, 18.0).q(17.0, 19.0, 16.0, 19.0).l(6.0, 19.0).q(5.0, 19.0, 5.0, 18.0).l(5.0, 8.0).q(5.0, 7.0, 6.0, 7.0).l(10.0, 7.0); }
        Ic::Info => { p.circ(12.0, 12.0, 8.0).m(12.0, 11.0).l(12.0, 16.5).m(12.0, 7.8).l(12.0, 8.0); }
        Ic::Warn => { p.m(12.0, 4.5).l(20.0, 18.5).l(4.0, 18.5).z().m(12.0, 10.0).l(12.0, 13.5).m(12.0, 16.0).l(12.0, 16.2); }
        Ic::Calendar => { p.rr(4.5, 6.0, 15.0, 13.5, 2.0).m(4.5, 10.0).l(19.5, 10.0).m(9.0, 4.0).l(9.0, 7.5).m(15.0, 4.0).l(15.0, 7.5); }
        Ic::Clock => { p.circ(12.0, 12.0, 8.0).m(12.0, 7.5).l(12.0, 12.0).l(15.0, 14.0); }
        Ic::Bluetooth => { p.m(7.0, 8.0).l(17.0, 16.0).l(12.0, 20.0).l(12.0, 4.0).l(17.0, 8.0).l(7.0, 16.0); }
        Ic::Display => { p.rr(3.5, 5.0, 17.0, 11.5, 2.0).m(9.0, 20.0).l(15.0, 20.0).m(12.0, 16.5).l(12.0, 20.0); }
        Ic::Desktop => { p.rr(3.5, 5.0, 17.0, 11.5, 2.0).m(9.0, 20.0).l(15.0, 20.0).m(12.0, 16.5).l(12.0, 20.0); }
        Ic::Palette => { p.m(12.0, 4.0).q(4.0, 4.0, 4.0, 12.0).q(4.0, 20.0, 11.0, 20.0).q(13.0, 20.0, 12.5, 18.0).q(12.0, 15.5, 14.5, 15.5).l(16.5, 15.5).q(20.0, 15.5, 20.0, 12.0).q(20.0, 4.0, 12.0, 4.0).circ(8.5, 11.0, 1.2).circ(12.0, 8.0, 1.2).circ(15.5, 10.5, 1.2); }
        Ic::VirusTotal => { p.m(3.5, 4.5).l(20.5, 4.5).l(20.5, 19.5).l(3.5, 19.5).l(11.5, 12.0).z(); }
        Ic::Shield => { p.m(12.0, 4.0).l(19.0, 7.0).l(19.0, 11.5).q(19.0, 17.5, 12.0, 20.0).q(5.0, 17.5, 5.0, 11.5).l(5.0, 7.0).z(); }
        Ic::Terminal => { p.rr(3.5, 5.0, 17.0, 14.0, 2.0).m(7.0, 9.5).l(10.0, 12.0).l(7.0, 14.5).m(12.0, 15.0).l(16.5, 15.0); }
        Ic::Puzzle => { p.m(5.0, 8.0).l(9.0, 8.0).q(9.0, 5.0, 11.5, 5.0).q(14.0, 5.0, 14.0, 8.0).l(18.0, 8.0).l(18.0, 12.0).q(21.0, 12.0, 21.0, 14.5).q(21.0, 17.0, 18.0, 17.0).l(18.0, 20.0).l(5.0, 20.0).z(); }
        Ic::Rocket => { p.m(12.0, 3.5).q(17.0, 7.0, 16.0, 15.0).l(8.0, 15.0).q(7.0, 7.0, 12.0, 3.5).z().m(8.0, 12.0).l(5.0, 16.0).l(8.0, 17.0).m(16.0, 12.0).l(19.0, 16.0).l(16.0, 17.0).m(10.5, 18.0).l(12.0, 20.5).l(13.5, 18.0).circ(12.0, 9.5, 1.6); }
        Ic::Paw => {
            let mut f = P::new(x, y, size);
            f.circ(7.0, 10.0, 2.0).circ(10.5, 6.5, 2.0).circ(13.5, 6.5, 2.0).circ(17.0, 10.0, 2.0);
            f.m(12.0, 11.5).q(17.5, 13.0, 16.5, 17.5).q(15.5, 19.5, 12.0, 18.5).q(8.5, 19.5, 7.5, 17.5).q(6.5, 13.0, 12.0, 11.5).z();
            fill = f.finish();
        }
        Ic::Heart => {
            let mut f = P::new(x, y, size);
            f.m(12.0, 19.5).q(4.0, 14.0, 4.5, 9.5).q(5.0, 5.5, 8.5, 5.5).q(11.0, 5.5, 12.0, 8.0).q(13.0, 5.5, 15.5, 5.5).q(19.0, 5.5, 19.5, 9.5).q(20.0, 14.0, 12.0, 19.5).z();
            fill = f.finish();
        }
        Ic::Bell => { p.m(6.0, 16.5).l(18.0, 16.5).q(16.5, 15.0, 16.5, 11.0).q(16.5, 6.0, 12.0, 6.0).q(7.5, 6.0, 7.5, 11.0).q(7.5, 15.0, 6.0, 16.5).z().m(10.5, 19.0).l(13.5, 19.0); }
        Ic::Play => { let mut f = P::new(x, y, size); f.m(8.0, 5.0).l(19.0, 12.0).l(8.0, 19.0).z(); fill = f.finish(); }
        Ic::Pause => { let mut f = P::new(x, y, size); f.rr(6.5, 5.0, 4.0, 14.0, 1.5).rr(13.5, 5.0, 4.0, 14.0, 1.5); fill = f.finish(); }
        Ic::NextTrack => { let mut f = P::new(x, y, size); f.m(6.0, 6.0).l(15.5, 12.0).l(6.0, 18.0).z().rr(16.0, 6.0, 2.6, 12.0, 1.0); fill = f.finish(); }
        Ic::PrevTrack => { let mut f = P::new(x, y, size); f.m(18.0, 6.0).l(8.5, 12.0).l(18.0, 18.0).z().rr(5.4, 6.0, 2.6, 12.0, 1.0); fill = f.finish(); }
        Ic::Gamepad => { p.rr(3.5, 7.5, 17.0, 10.0, 5.0).m(8.0, 10.5).l(8.0, 14.5).m(6.0, 12.5).l(10.0, 12.5).circ(15.5, 11.5, 0.8).circ(17.0, 13.8, 0.8); }
        Ic::Mouse => { p.rr(6.5, 3.5, 11.0, 17.0, 5.5).m(12.0, 7.5).l(12.0, 10.5); }
        Ic::Headset => { p.arc(12.0, 12.5, 8.0, -90.0, 90.0).rr(3.5, 12.5, 4.0, 7.0, 1.8).rr(16.5, 12.5, 4.0, 7.0, 1.8); }
        Ic::Bolt => { let mut f = P::new(x, y, size); f.m(13.5, 2.5).l(5.5, 13.5).l(11.0, 13.5).l(10.0, 21.5).l(18.5, 10.0).l(12.8, 10.0).z(); fill = f.finish(); }
        Ic::Columns => { p.rr(3.5, 5.0, 17.0, 14.0, 2.5).m(10.0, 5.0).l(10.0, 19.0).m(10.0, 12.0).l(20.5, 12.0); }
        Ic::Camera => { p.rr(3.5, 7.0, 17.0, 12.0, 2.5).circ(12.0, 13.0, 3.3).m(9.0, 7.0).l(10.0, 4.8).l(14.0, 4.8).l(15.0, 7.0); }
        Ic::Keyboard => { p.rr(3.0, 7.0, 18.0, 10.5, 2.0).m(7.0, 14.0).l(17.0, 14.0).m(6.5, 10.5).l(7.0, 10.5).m(10.0, 10.5).l(10.5, 10.5).m(13.5, 10.5).l(14.0, 10.5).m(17.0, 10.5).l(17.5, 10.5); }
        Ic::Image => { p.rr(4.0, 5.0, 16.0, 14.0, 2.5).m(4.5, 16.5).l(9.5, 11.5).l(13.0, 15.0).l(15.5, 12.5).l(19.5, 16.5).circ(15.0, 9.0, 1.5); }
        Ic::Music => { p.circ(8.0, 17.0, 2.5).circ(17.0, 15.0, 2.5).m(10.5, 17.0).l(10.5, 6.5).l(19.5, 4.5).l(19.5, 15.0).m(10.5, 9.5).l(19.5, 7.5); }
        Ic::Video => { p.rr(3.5, 6.5, 12.5, 11.0, 2.0).m(16.0, 10.5).l(20.5, 8.0).l(20.5, 16.0).l(16.0, 13.5); }
        Ic::Doc => { p.m(6.0, 4.5).l(14.0, 4.5).l(18.5, 9.0).l(18.5, 19.5).l(6.0, 19.5).z().m(14.0, 4.5).l(14.0, 9.0).l(18.5, 9.0).m(9.0, 13.0).l(15.5, 13.0).m(9.0, 16.0).l(13.5, 16.0); }
        Ic::Eye => { p.m(3.5, 12.0).q(12.0, 2.0, 20.5, 12.0).q(12.0, 22.0, 3.5, 12.0).z().circ(12.0, 12.0, 2.8); }
        Ic::Hide => { p.m(3.5, 12.0).q(12.0, 2.0, 20.5, 12.0).q(12.0, 22.0, 3.5, 12.0).z().m(5.0, 5.0).l(19.0, 19.0); }
        Ic::Task => { p.rr(4.0, 4.5, 16.0, 15.0, 2.5).m(7.5, 15.0).l(10.0, 11.0).l(12.5, 13.5).l(16.5, 8.5); }
        Ic::Globe => { p.circ(12.0, 12.0, 8.0).m(4.0, 12.0).l(20.0, 12.0).m(12.0, 4.0).q(7.0, 12.0, 12.0, 20.0).m(12.0, 4.0).q(17.0, 12.0, 12.0, 20.0); }
        Ic::Calc => { p.rr(5.5, 3.5, 13.0, 17.0, 2.0).rr(8.0, 6.0, 8.0, 3.5, 0.8).m(8.5, 13.0).l(9.0, 13.0).m(12.0, 13.0).l(12.5, 13.0).m(15.5, 13.0).l(16.0, 13.0).m(8.5, 17.0).l(9.0, 17.0).m(12.0, 17.0).l(12.5, 17.0).m(15.5, 17.0).l(16.0, 17.0); }
        Ic::Sliders => { p.m(5.0, 7.0).l(19.0, 7.0).m(5.0, 12.0).l(19.0, 12.0).m(5.0, 17.0).l(19.0, 17.0).circ(9.0, 7.0, 1.8).circ(15.0, 12.0, 1.8).circ(10.0, 17.0, 1.8); }
        Ic::Pointer => { p.m(6.0, 4.5).l(18.5, 11.5).l(12.8, 13.2).l(9.8, 18.5).z(); }
        Ic::Arrow => { p.m(5.5, 18.5).l(18.5, 5.5).m(10.0, 5.5).l(18.5, 5.5).l(18.5, 14.0); }
        Ic::Line => { p.m(5.5, 18.5).l(18.5, 5.5); }
        Ic::Marker => { p.m(9.0, 13.5).l(15.5, 4.5).l(19.5, 7.5).l(13.0, 16.5).z().m(9.0, 13.5).l(7.5, 17.0).l(10.0, 18.5).l(13.0, 16.5).m(4.5, 20.5).l(19.5, 20.5); }
        Ic::Letter => { p.m(5.5, 8.0).l(5.5, 5.5).l(18.5, 5.5).l(18.5, 8.0).m(12.0, 5.5).l(12.0, 18.5).m(9.5, 18.5).l(14.5, 18.5); }
        Ic::One => { p.circ(12.0, 12.0, 8.0).m(10.0, 9.7).l(12.5, 8.0).l(12.5, 16.0); }
        Ic::Crop => { p.m(7.5, 3.5).l(7.5, 16.5).l(20.5, 16.5).m(3.5, 7.5).l(16.5, 7.5).l(16.5, 20.5); }
        Ic::Redo => { p.m(15.0, 6.0).l(19.0, 10.0).l(15.0, 14.0).m(19.0, 10.0).l(10.0, 10.0).q(5.0, 10.0, 5.0, 14.5).q(5.0, 19.0, 10.0, 19.0).l(14.0, 19.0); }
        Ic::Tray => { p.m(4.0, 13.0).l(8.5, 13.0).l(10.0, 15.5).l(14.0, 15.5).l(15.5, 13.0).l(20.0, 13.0).m(4.0, 13.0).l(6.5, 5.5).l(17.5, 5.5).l(20.0, 13.0).l(20.0, 18.0).q(20.0, 19.5, 18.5, 19.5).l(5.5, 19.5).q(4.0, 19.5, 4.0, 18.0).z(); }
    }
    if let Some(path) = p.finish() { c.path_stroke(&path, sw, col); }
    if let Some(f) = fill { c.path_fill(&f, col); }
}

/// кольцо заряда: тонкая дуга убывает от верхней точки, внутри значок устройства.
/// bolt — на зарядке: молния в вырезе кольца, цвет выреза — цвет подложки
pub fn charge_ring(c: &mut Canvas, cx: f32, cy: f32, r: f32, width: f32, frac: f32, ic: Ic, size: f32, col: Rgba, bolt: Option<Rgba>) {
    use std::f32::consts::TAU;
    let f = frac.clamp(0.0, 1.0);
    c.ring(cx, cy, r, width, col.a((col.3 as f32 * 0.2) as u8));
    if f > 0.995 { c.ring(cx, cy, r, width, col); } else if f > 0.0 { c.arc(cx, cy, r, 0.0, TAU * f, width, col); }
    icon(c, ic, cx - size / 2.0, cy - size / 2.0, size, col);
    if let Some(bg) = bolt {
        let (b, k) = (r * 0.42, r * 0.72);
        c.circle(cx + k, cy + k, b, bg);
        icon(c, Ic::Bolt, cx + k - b * 0.86, cy + k - b * 0.86, b * 1.72, col);
    }
}

// ------------------------------------------------------------------ кнопки

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn { Primary, Soft, Ghost, Danger, Outline }

pub fn button(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, label: &str, kind: Btn) -> bool {
    let hov = ui.hover(x, y, w, h);
    let down = hov && ui.inp.down;
    let p = ui.p;
    let (bg, fg) = match kind {
        Btn::Primary => (if down { p.accent.mix(p.ink, 0.15) } else if hov { p.accent.mix(p.on_accent, 0.1) } else { p.accent }, p.on_accent),
        Btn::Soft => (if down { p.press } else if hov { p.chip.mix(p.accent, 0.12) } else { p.chip }, p.accent),
        Btn::Ghost => (if down { p.press } else if hov { p.hover } else { p.card.a(0) }, p.ink),
        Btn::Danger => (if down { p.danger.mix(p.ink, 0.15) } else if hov { p.danger.mix(p.on_accent, 0.1) } else { p.danger }, p.on_accent),
        Btn::Outline => (if down { p.press } else if hov { p.hover } else { p.card.a(0) }, p.ink),
    };
    let r = if h >= 34.0 { 13.0 } else { h * 0.36 };
    ui.c.rrect(x, y, w, h, r, bg);
    if kind == Btn::Outline { ui.c.rrect_stroke(x + 0.75, y + 0.75, w - 1.5, h - 1.5, r - 0.75, 1.5, p.off); }
    let fs = if h >= 40.0 { 15.0 } else { 13.5 };
    ui.c.text_center(F::Bold, fs, x + w / 2.0, y + h / 2.0 + fs * 0.36, fg, label);
    if hov { ui.cursor(Cursor::Hand); }
    ui.clicked(x, y, w, h)
}

/// кнопка-значок с подложкой при наведении
pub fn icon_button(ui: &mut Ui, x: f32, y: f32, s: f32, ic: Ic, tint: Rgba) -> bool {
    let hov = ui.hover(x, y, s, s);
    let p = ui.p;
    if hov { ui.c.rrect(x, y, s, s, s * 0.28, if ui.inp.down { p.press } else { p.hover }); }
    let is = s * 0.58;
    icon(ui.c, ic, x + (s - is) / 2.0, y + (s - is) / 2.0, is, tint);
    ui.clicked(x, y, s, s)
}

/// кнопка: значок + подпись, выровненная влево (пункты меню, боковые панели)
pub fn row_button(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, ic: Option<Ic>, label: &str, selected: bool) -> bool {
    let hov = ui.hover(x, y, w, h);
    let p = ui.p;
    let bg = if selected { p.sel } else if hov { p.hover } else { p.card.a(0) };
    ui.c.rrect(x, y, w, h, 10.0, bg);
    let mut tx = x + 12.0;
    if let Some(ic) = ic {
        icon(ui.c, ic, x + 10.0, y + (h - 20.0) / 2.0, 20.0, if selected { p.accent } else { p.muted });
        tx = x + 40.0;
    }
    ui.c.text_fit(if selected { F::Bold } else { F::Semi }, 14.0, tx, y + h / 2.0 + 5.0, w - (tx - x) - 8.0, if selected { p.ink } else { p.ink }, label);
    if hov { ui.cursor(Cursor::Hand); }
    ui.clicked(x, y, w, h)
}

/// ключ анимации по месту элемента: у переключателей и сегментов нет своего id,
/// а место на экране не меняется между нажатием и концом анимации
fn key_at(tag: u64, x: f32, y: f32) -> u64 { tag ^ ((x.round() as i64 as u64) << 20) ^ (y.round() as i64 as u64).wrapping_mul(0x9E3779B97F4A7C15) }

pub fn toggle(ui: &mut Ui, x: f32, y: f32, on: bool) -> bool {
    // рисуется 48×28 вокруг прежних 44×24, чтобы строки не переверстывать
    let (x, y, w, h) = (x - 4.0, y - 2.0, 48.0, 28.0);
    let hov = ui.hover(x, y, w, h);
    let p = ui.p;
    // 0 = выкл, 1 = вкл; ползунок и цвет едут вместе (~140 мс)
    let t = ui.anim(key_at(0x7066, x, y), if on { 1.0 } else { 0.0 }, 0.045);
    let off_bg = if hov { p.off.mix(p.ink, 0.10) } else { p.off };
    let on_bg = if hov { p.accent.mix(p.ink, 0.08) } else { p.accent };
    ui.c.rrect(x, y, w, h, h / 2.0, off_bg.mix(on_bg, t));
    let kx = x + h / 2.0 + (w - h) * t;
    let down = hov && ui.inp.down;
    let kr = if down { 11.5 } else { 10.5 };
    ui.c.circle(kx, y + h / 2.0, kr, if p.dark { p.on_accent.mix(p.ink, 1.0 - t) } else { Rgba::rgb(255, 255, 255) });
    if hov { ui.cursor(Cursor::Hand); }
    ui.clicked(x, y, w, h)
}

pub fn checkbox(ui: &mut Ui, x: f32, y: f32, on: bool, label: &str) -> bool {
    let p = ui.p;
    let tw = ui.c.text_width(F::Semi, 14.0, label);
    let w = 26.0 + tw;
    let hov = ui.hover(x, y, w, 20.0);
    if on {
        ui.c.rrect(x, y, 20.0, 20.0, 6.0, p.accent);
        icon(ui.c, Ic::Check, x + 2.0, y + 2.0, 16.0, p.on_accent);
    } else {
        ui.c.rrect_stroke(x + 0.75, y + 0.75, 18.5, 18.5, 6.0, 1.5, if hov { p.accent } else { p.faint });
    }
    ui.c.text(F::Semi, 14.0, x + 28.0, y + 15.0, p.ink, label);
    if hov { ui.cursor(Cursor::Hand); }
    ui.clicked(x, y, w, 20.0)
}

pub fn radio(ui: &mut Ui, x: f32, y: f32, on: bool) -> bool {
    let p = ui.p;
    let hov = ui.hover(x, y, 20.0, 20.0);
    if on {
        ui.c.circle(x + 10.0, y + 10.0, 10.0, p.accent);
        ui.c.circle(x + 10.0, y + 10.0, 4.0, p.on_accent);
    } else {
        ui.c.ring(x + 10.0, y + 10.0, 9.0, 1.5, if hov { p.accent } else { p.faint });
    }
    ui.clicked(x, y, 20.0, 20.0)
}

/// ползунок 0..1; возвращает true, если значение изменилось
pub fn slider(ui: &mut Ui, sid: u64, x: f32, y: f32, w: f32, v: &mut f32) -> bool {
    let h = 24.0;
    let p = ui.p;
    let hov = ui.hover(x - 6.0, y, w + 12.0, h);
    if ui.inp.pressed && hov && !ui.inp.used {
        ui.inp.active = sid;
        ui.inp.used = true;
    }
    let mut changed = false;
    if ui.inp.active == sid && (ui.inp.down || ui.inp.released) {
        let nv = ((ui.inp.mx - x) / w).clamp(0.0, 1.0);
        if (nv - *v).abs() > 0.0001 { *v = nv; changed = true; }
    }
    let cy = y + h / 2.0;
    ui.c.rrect(x, cy - 3.0, w, 6.0, 3.0, p.off);
    ui.c.rrect(x, cy - 3.0, w * *v, 6.0, 3.0, p.accent);
    let kx = x + w * *v;
    let kr = if hov || ui.inp.active == sid { 11.5 } else { 10.5 };
    ui.c.circle(kx, cy, kr, p.accent);
    ui.c.circle(kx, cy, kr - 4.0, p.card);
    if hov { ui.cursor(Cursor::Hand); }
    changed
}

pub fn progress(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, frac: f32, bg: Rgba, fg: Rgba) {
    c.rrect(x, y, w, h, h / 2.0, bg);
    if frac > 0.0 { c.rrect(x, y, (w * frac.clamp(0.0, 1.0)).max(h), h, h / 2.0, fg); }
}

/// сегменты-вкладки; возвращает индекс нажатой. Подложка выбранного едет к новому месту.
pub fn segmented(ui: &mut Ui, x: f32, y: f32, items: &[&str], sel: usize) -> Option<usize> {
    let p = ui.p;
    let h = 36.0;
    let ws: Vec<f32> = items.iter().map(|s| ui.c.text_width(F::Bold, 13.5, s) + 32.0).collect();
    let total: f32 = ws.iter().sum::<f32>() + 8.0;
    ui.c.rrect(x, y, total, h, 13.0, if p.dark { p.bg } else { p.hover });
    let sel = sel.min(items.len().saturating_sub(1));
    let sx: f32 = x + 4.0 + ws[..sel].iter().sum::<f32>();
    let k = key_at(0x5E6, x, y);
    let ax = ui.anim(k, sx, 0.05);
    let aw = ui.anim(k ^ 1, ws[sel], 0.05);
    ui.c.rrect(ax, y + 4.0, aw, h - 8.0, 10.0, p.nav);
    let mut cx = x + 4.0;
    let mut res = None;
    for (i, s) in items.iter().enumerate() {
        let w = ws[i];
        let hov = ui.hover(cx, y + 4.0, w, h - 8.0);
        ui.c.text_center(F::Bold, 13.5, cx + w / 2.0, y + h / 2.0 + 5.0, if i == sel { p.on_nav } else if hov { p.ink } else { p.muted }, s);
        if hov && i != sel { ui.cursor(Cursor::Hand); }
        if ui.clicked(cx, y + 4.0, w, h - 8.0) && i != sel { res = Some(i); }
        cx += w;
    }
    res
}

// ------------------------------------------------------------------ поле ввода

#[derive(Default, Clone)]
pub struct TextEdit {
    pub text: String,
    pub caret: usize,
    pub anchor: Option<usize>,
    pub scroll: f32,
    pub password: bool,
}

#[derive(Default)]
pub struct EditResp { pub changed: bool, pub submit: bool, pub cancel: bool, pub focused: bool, pub up: bool, pub down: bool, pub tab: bool }

impl TextEdit {
    pub fn new(s: &str) -> Self { TextEdit { text: s.to_string(), caret: s.chars().count(), ..Default::default() } }
    pub fn set(&mut self, s: &str) { self.text = s.to_string(); self.caret = s.chars().count(); self.anchor = None; }
    pub fn select_all(&mut self) { self.anchor = Some(0); self.caret = self.text.chars().count(); }
    fn sel(&self) -> Option<(usize, usize)> {
        self.anchor.filter(|&a| a != self.caret).map(|a| (a.min(self.caret), a.max(self.caret)))
    }
    fn byte(&self, ci: usize) -> usize { self.text.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(self.text.len()) }
    fn delete_sel(&mut self) -> bool {
        if let Some((a, b)) = self.sel() {
            let (ba, bb) = (self.byte(a), self.byte(b));
            self.text.replace_range(ba..bb, "");
            self.caret = a;
            self.anchor = None;
            true
        } else {
            // пустое выделение: иначе следующая буква выделила бы предыдущую и стёрла её
            self.anchor = None;
            false
        }
    }
    fn insert(&mut self, s: &str) {
        self.delete_sel();
        let b = self.byte(self.caret);
        self.text.insert_str(b, s);
        self.caret += s.chars().count();
    }
    fn shown(&self) -> String {
        if self.password { "•".repeat(self.text.chars().count()) } else { self.text.clone() }
    }
}

/// однострочное поле. fid — идентификатор фокуса
pub fn edit(ui: &mut Ui, fid: u64, te: &mut TextEdit, x: f32, y: f32, w: f32, h: f32, placeholder: &str, icon_left: Option<Ic>) -> EditResp {
    let p = ui.p;
    let mut r = EditResp::default();
    let hov = ui.hover(x, y, w, h);
    if hov { ui.cursor(Cursor::IBeam); }
    let pad_l = if icon_left.is_some() { 40.0 } else { 14.0 };
    let fs = if h >= 44.0 { 16.0 } else { 14.5 };
    let tx = x + pad_l;
    let tw = w - pad_l - 12.0;
    if ui.inp.pressed && hov && !ui.inp.used {
        ui.inp.focus = fid;
        ui.inp.used = true;
        let pos = caret_positions(F::Semi, fs, &te.shown());
        let rel = ui.inp.mx - tx + te.scroll;
        let ci = pos.iter().enumerate().min_by(|a, b| (a.1 - rel).abs().partial_cmp(&(b.1 - rel).abs()).unwrap()).map(|(i, _)| i).unwrap_or(0);
        if ui.inp.shift { if te.anchor.is_none() { te.anchor = Some(te.caret); } } else { te.anchor = None; }
        te.caret = ci;
        if ui.inp.dbl { te.select_all(); }
    }
    let focused = ui.inp.focus == fid;
    r.focused = focused;
    if focused {
        let chars: Vec<char> = std::mem::take(&mut ui.inp.chars);
        for ch in chars {
            te.insert(&ch.to_string());
            r.changed = true;
        }
        let keys: Vec<crate::host::Key> = std::mem::take(&mut ui.inp.keys);
        let mut rest = Vec::new();
        let n = te.text.chars().count();
        for k in keys {
            let vk = k.vk;
            let sel_move = |te: &mut TextEdit, shift: bool| { if shift { if te.anchor.is_none() { te.anchor = Some(te.caret); } } else { te.anchor = None; } };
            match vk {
                x if x == VK_LEFT => { sel_move(te, k.shift); if k.ctrl { te.caret = word_left(&te.text, te.caret) } else if te.caret > 0 { te.caret -= 1; } }
                x if x == VK_RIGHT => { sel_move(te, k.shift); if k.ctrl { te.caret = word_right(&te.text, te.caret) } else if te.caret < n { te.caret += 1; } }
                x if x == VK_HOME => { sel_move(te, k.shift); te.caret = 0; }
                x if x == VK_END => { sel_move(te, k.shift); te.caret = n; }
                x if x == VK_BACK => {
                    if !te.delete_sel() && te.caret > 0 {
                        let from = if k.ctrl { word_left(&te.text, te.caret) } else { te.caret - 1 };
                        let (a, b) = (te.byte(from), te.byte(te.caret));
                        te.text.replace_range(a..b, "");
                        te.caret = from;
                    }
                    r.changed = true;
                }
                x if x == VK_DELETE => {
                    if !te.delete_sel() && te.caret < n {
                        let (a, b) = (te.byte(te.caret), te.byte(te.caret + 1));
                        te.text.replace_range(a..b, "");
                    }
                    r.changed = true;
                }
                x if x == VK_RETURN => r.submit = true,
                x if x == VK_ESCAPE => r.cancel = true,
                x if x == VK_UP => r.up = true,
                x if x == VK_DOWN => r.down = true,
                x if x == VK_TAB => r.tab = true,
                0x41 if k.ctrl => te.select_all(),
                0x43 if k.ctrl => { if let Some((a, b)) = te.sel() { if !te.password { crate::util::clipboard_set_text(&te.text.chars().skip(a).take(b - a).collect::<String>()); } } }
                0x58 if k.ctrl => { if let Some((a, b)) = te.sel() { if !te.password { crate::util::clipboard_set_text(&te.text.chars().skip(a).take(b - a).collect::<String>()); } te.delete_sel(); r.changed = true; } }
                0x56 if k.ctrl => { if let Some(s) = crate::util::clipboard_text() { let s: String = s.chars().filter(|c| !c.is_control()).collect(); te.insert(&s); r.changed = true; } }
                _ => rest.push(k),
            }
        }
        ui.inp.keys = rest;
        if ui.inp.active == 0 && ui.inp.down && hov && !ui.inp.pressed {
            // выделение мышью
            let pos = caret_positions(F::Semi, fs, &te.shown());
            let rel = ui.inp.mx - tx + te.scroll;
            let ci = pos.iter().enumerate().min_by(|a, b| (a.1 - rel).abs().partial_cmp(&(b.1 - rel).abs()).unwrap()).map(|(i, _)| i).unwrap_or(0);
            if ci != te.caret { if te.anchor.is_none() { te.anchor = Some(te.caret); } te.caret = ci; }
        }
    }
    // рисование
    ui.c.rrect(x, y, w, h, 12.0, if focused { p.card } else { p.hover });
    if focused { ui.c.rrect_stroke(x + 0.75, y + 0.75, w - 1.5, h - 1.5, 12.0, 1.5, p.accent); }
    if let Some(ic) = icon_left { icon(ui.c, ic, x + 12.0, y + (h - 20.0) / 2.0, 20.0, p.muted); }
    let shown = te.shown();
    let pos = caret_positions(F::Semi, fs, &shown);
    let cx = pos[te.caret.min(pos.len() - 1)];
    if cx - te.scroll > tw { te.scroll = cx - tw; }
    if cx - te.scroll < 0.0 { te.scroll = cx; }
    ui.c.push_clip(tx - 2.0, y, tw + 4.0, h);
    let base = y + h / 2.0 + fs * 0.36;
    if let Some((a, b)) = te.sel() {
        let (xa, xb) = (pos[a.min(pos.len() - 1)], pos[b.min(pos.len() - 1)]);
        ui.c.rect(tx + xa - te.scroll, y + h / 2.0 - fs * 0.75, xb - xa, fs * 1.5, p.sel);
    }
    if te.text.is_empty() && !placeholder.is_empty() {
        ui.c.text(F::Medium, fs, tx, base, p.faint, placeholder);
    } else {
        ui.c.text(F::Semi, fs, tx - te.scroll, base, p.ink, &shown);
    }
    if focused && ((ui.now * 1.8) as i64 % 2 == 0 || ui.inp.chars.is_empty() && r.changed) {
        ui.c.rect(tx + cx - te.scroll, y + h / 2.0 - fs * 0.7, 1.6, fs * 1.4, p.accent);
    }
    ui.c.pop_clip();
    if focused { ui.animate_slow(); }
    r
}

fn word_left(s: &str, c: usize) -> usize {
    let ch: Vec<char> = s.chars().collect();
    let mut i = c;
    while i > 0 && ch[i - 1].is_whitespace() { i -= 1; }
    while i > 0 && !ch[i - 1].is_whitespace() { i -= 1; }
    i
}
fn word_right(s: &str, c: usize) -> usize {
    let ch: Vec<char> = s.chars().collect();
    let mut i = c;
    while i < ch.len() && !ch[i].is_whitespace() { i += 1; }
    while i < ch.len() && ch[i].is_whitespace() { i += 1; }
    i
}

impl<'a> Ui<'a> {
    /// мигание курсора: перерисовка раз в ~0,5 с без постоянной анимации
    pub fn animate_slow(&mut self) {
        let h = self.hwnd;
        crate::host::set_timer(h, 0xB11C, 500);
    }
}

// ------------------------------------------------------------------ прокрутка

#[derive(Default, Clone)]
pub struct Scroll { pub y: f32, pub target: f32, pub content: f32, pub view: f32 }

impl Scroll {
    pub fn max(&self) -> f32 { (self.content - self.view).max(0.0) }
    pub fn reset(&mut self) { self.y = 0.0; self.target = 0.0; }
    pub fn reveal(&mut self, top: f32, bottom: f32) {
        if top < self.target { self.target = top; }
        if bottom > self.target + self.view { self.target = bottom - self.view; }
        self.target = self.target.clamp(0.0, self.max());
    }
}

/// начало прокручиваемой области; возвращает смещение (вычитать из y содержимого)
pub fn scroll_begin(ui: &mut Ui, sid: u64, sc: &mut Scroll, x: f32, y: f32, w: f32, h: f32) -> f32 {
    sc.view = h;
    if ui.hover(x, y, w, h) && ui.inp.wheel != 0.0 {
        sc.target = (sc.target - ui.inp.wheel * 96.0).clamp(0.0, sc.max());
        ui.inp.wheel = 0.0;
    }
    // перетаскивание ползунка
    if sc.content > h {
        let bh = (h * h / sc.content).max(36.0);
        let by = y + (h - bh) * (sc.y / sc.max().max(1.0));
        let bx = x + w - 10.0;
        if ui.inp.pressed && ui.hover(bx - 4.0, y, 14.0, h) && !ui.inp.used {
            ui.inp.active = sid;
            ui.inp.used = true;
            ui.inp.drag_start = Some((ui.inp.my, by - y));
        }
        if ui.inp.active == sid && ui.inp.down {
            if let Some((my0, b0)) = ui.inp.drag_start {
                let nb = (b0 + ui.inp.my - my0).clamp(0.0, (h - bh).max(0.0));
                sc.target = nb / (h - bh).max(1.0) * sc.max();
                sc.y = sc.target;
            }
        }
    }
    sc.target = sc.target.clamp(0.0, sc.max());
    if (sc.y - sc.target).abs() > 0.5 {
        // по времени, а не по кадрам: на 60 и 240 Гц прокрутка одинаковая
        sc.y += (sc.target - sc.y) * (1.0 - (-ui.dt / 0.035).exp());
        ui.animate();
    } else {
        sc.y = sc.target;
    }
    ui.c.push_clip(x, y, w, h);
    sc.y
}

pub fn scroll_end(ui: &mut Ui, sid: u64, sc: &mut Scroll, x: f32, y: f32, w: f32, h: f32, content: f32) {
    ui.c.pop_clip();
    sc.content = content;
    if content > h {
        let p = ui.p;
        let bh = (h * h / content).max(36.0);
        let by = y + (h - bh) * (sc.y / sc.max().max(1.0));
        let near = ui.hover(x + w - 16.0, y, 16.0, h) || ui.inp.active == sid;
        let bw = if near { 6.0 } else { 4.0 };
        ui.c.rrect(x + w - bw - 3.0, by, bw, bh, bw / 2.0, if near { p.muted.a(160) } else { p.faint.a(120) });
    }
}

// ------------------------------------------------------------------ меню внутри окна

#[derive(Clone)]
pub struct MenuItem { pub label: String, pub icon: Option<Ic>, pub enabled: bool, pub danger: bool, pub sep_before: bool, pub hint: String }

impl MenuItem {
    pub fn new(label: &str, icon: Option<Ic>) -> Self { MenuItem { label: label.into(), icon, enabled: true, danger: false, sep_before: false, hint: String::new() } }
    pub fn danger(mut self) -> Self { self.danger = true; self }
    pub fn sep(mut self) -> Self { self.sep_before = true; self }
    pub fn off(mut self, off: bool) -> Self { self.enabled = !off; self }
    pub fn hint(mut self, h: &str) -> Self { self.hint = h.into(); self }
}

#[derive(Default)]
pub struct Menu { pub open: bool, pub x: f32, pub y: f32, pub items: Vec<MenuItem>, pub tag: usize, pub hot: Option<usize> }

impl Menu {
    pub fn show(&mut self, x: f32, y: f32, items: Vec<MenuItem>, tag: usize) {
        self.open = true;
        self.x = x;
        self.y = y;
        self.items = items;
        self.tag = tag;
        self.hot = None;
    }
}

/// рисует открытое меню; Some(индекс) при выборе
pub fn menu(ui: &mut Ui, m: &mut Menu) -> Option<usize> {
    if !m.open { return None; }
    let p = ui.p;
    let iw = m.items.iter().map(|it| ui.c.text_width(F::Semi, 14.0, &it.label) + if it.hint.is_empty() { 0.0 } else { ui.c.text_width(F::Medium, 12.5, &it.hint) + 24.0 }).fold(0.0f32, f32::max);
    let w = (iw + 64.0).max(190.0);
    let ih = 36.0;
    let seps = m.items.iter().filter(|i| i.sep_before).count() as f32;
    let h = m.items.len() as f32 * ih + seps * 9.0 + 12.0;
    let x = m.x.min(ui.w - w - 8.0).max(4.0);
    let y = if m.y + h > ui.h - 8.0 { (m.y - h).max(4.0) } else { m.y };
    ui.layer = 1;
    ui.overlay(0.0, 0.0, ui.w, ui.h);
    let t = crate::host::ease_out(ui.appear(key_at(0x3E2 ^ m.tag as u64, m.x, m.y), 0.14));
    let up = m.y + h > ui.h - 8.0;
    let y = y + (1.0 - t) * if up { 6.0 } else { -6.0 };
    ui.c.shadow(x, y, w, h, 16.0, 14.0, p.shadow, ((if p.dark { 120.0 } else { 70.0 }) * t) as u8);
    ui.c.rrect(x, y, w, h, 16.0, p.card);
    if p.dark { ui.c.rrect_stroke(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 16.0, 1.0, p.line); }
    let mut cy = y + 6.0;
    let mut res = None;
    let mut keys_hot = m.hot;
    let n = m.items.len();
    for k in std::mem::take(&mut ui.inp.keys) {
        match k.vk {
            v if v == VK_DOWN => { let mut i = keys_hot.map(|i| (i + 1) % n).unwrap_or(0); while !m.items[i].enabled { i = (i + 1) % n; } keys_hot = Some(i); }
            v if v == VK_UP => { let mut i = keys_hot.map(|i| (i + n - 1) % n).unwrap_or(n - 1); while !m.items[i].enabled { i = (i + n - 1) % n; } keys_hot = Some(i); }
            v if v == VK_RETURN => { if let Some(i) = keys_hot { if m.items[i].enabled { res = Some(i); } } }
            v if v == VK_ESCAPE => m.open = false,
            _ => {}
        }
    }
    m.hot = keys_hot;
    for (i, it) in m.items.iter().enumerate() {
        if it.sep_before {
            ui.c.rect(x + 12.0, cy + 4.0, w - 24.0, 1.0, p.line);
            cy += 9.0;
        }
        let hov = it.enabled && ui.hover(x + 6.0, cy, w - 12.0, ih);
        if hov { m.hot = Some(i); }
        if m.hot == Some(i) && it.enabled { ui.c.rrect(x + 6.0, cy, w - 12.0, ih, 11.0, if it.danger { p.danger.a(36) } else { p.hover }); }
        let col = if !it.enabled { p.faint } else if it.danger { p.danger } else { p.ink };
        if let Some(ic) = it.icon { icon(ui.c, ic, x + 16.0, cy + 8.0, 20.0, if it.danger { p.danger } else if it.enabled { p.muted } else { p.faint }); }
        ui.c.text(F::Semi, 14.0, x + 46.0, cy + 23.0, col, &it.label);
        if !it.hint.is_empty() { ui.c.text_right(F::Medium, 12.5, x + w - 16.0, cy + 23.0, p.faint, &it.hint); }
        if hov { ui.cursor(Cursor::Hand); }
        if it.enabled && ui.clicked(x + 6.0, cy, w - 12.0, ih) { res = Some(i); }
        cy += ih;
    }
    ui.layer = 0;
    // щелчок мимо закрывает
    if (ui.inp.pressed || ui.inp.rpressed) && !ui.inside(x, y, w, h) { m.open = false; ui.inp.used = true; }
    if res.is_some() { m.open = false; }
    // закрытое меню уже нарисовано: без нового кадра оно висело бы на экране
    if !m.open { ui.animate(); }
    res
}

// ------------------------------------------------------------------ рамка окна приложения

#[derive(PartialEq, Eq)]
pub enum ChromeAct { None, Close }

/// заголовок окна высотой 48: перетаскивание и кнопки «свернуть», «развернуть», «закрыть»
pub fn chrome(ui: &mut Ui, x0: f32) -> ChromeAct {
    let p = ui.p;
    let w = ui.w;
    ui.caption(x0, 0.0, w - x0, 48.0);
    let bw = 42.0;
    let mut act = ChromeAct::None;
    let btns = [Ic::Min, if ui.maximized { Ic::Restore } else { Ic::Max }, Ic::Close];
    for (i, ic) in btns.iter().enumerate() {
        let bx = w - bw * (3 - i) as f32;
        ui.nodrag(bx, 0.0, bw, 40.0);
        let hov = ui.hover(bx, 0.0, bw, 40.0);
        if hov {
            ui.c.circle(bx + bw / 2.0 - 4.0, 24.0, 16.0, if i == 2 { p.danger } else { p.press });
        }
        let col = if hov && i == 2 { p.on_accent } else if ui.active { p.ink } else { p.muted };
        icon(ui.c, *ic, bx + (bw - 16.0) / 2.0 - 4.0, 16.0, 16.0, col);
        if ui.clicked(bx, 0.0, bw, 40.0) {
            let h = ui.hwnd;
            match i {
                0 => crate::host::later(move || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE); }),
                1 => {
                    let maxed = ui.maximized;
                    crate::host::later(move || unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, if maxed { windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE } else { windows_sys::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE });
                    })
                }
                _ => act = ChromeAct::Close,
            }
        }
    }
    if act == ChromeAct::Close {
        let h = ui.hwnd;
        crate::host::later(move || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h, windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE, 0, 0); });
    }
    act
}

/// затемнение и карточка по центру (модальный диалог); возвращает (x, y) карточки
pub fn modal(ui: &mut Ui, w: f32, h: f32) -> (f32, f32) {
    let p = ui.p;
    // щелчок или клавиша могут закрыть окошко, а этот кадр его ещё рисует: без следующего оно висело бы на экране до секунды
    if ui.inp.released || !ui.inp.keys.is_empty() { ui.animate(); }
    ui.layer = 1;
    ui.overlay(0.0, 0.0, ui.w, ui.h);
    let t = crate::host::ease_out(ui.appear(0x40DA1 ^ (w as u64) << 8 ^ h as u64, 0.18));
    ui.c.rect(0.0, 0.0, ui.w, ui.h, Rgba(36, 20, 16, ((if p.dark { 160.0 } else { 104.0 }) * t) as u8));
    let x = (ui.w - w) / 2.0;
    let y = (ui.h - h) / 2.0 + (1.0 - t) * 14.0;
    ui.c.shadow(x, y, w, h, 24.0, 24.0, p.shadow, (90.0 * t) as u8);
    ui.c.rrect(x, y, w, h, 24.0, p.card);
    (x, y)
}

pub fn end_modal(ui: &mut Ui) { ui.layer = 0; }

/// маленькая подсказка-«таблетка»
pub fn badge(c: &mut Canvas, x: f32, y: f32, text: &str, bg: Rgba, fg: Rgba) -> f32 {
    let w = c.text_width(F::Bold, 11.5, text) + 16.0;
    c.rrect(x, y, w, 22.0, 11.0, bg);
    c.text(F::Bold, 11.5, x + 8.0, y + 15.5, fg, text);
    w
}

/// подпись над группой (обычный регистр: заглавные буквы кричат)
pub fn label(c: &mut Canvas, x: f32, y: f32, text: &str, col: Rgba) {
    c.text(F::Bold, 12.5, x, y, col, text);
}

// ------------------------------------------------------------------ группы настроек

thread_local! {
    /// группы, нарисованные в этом кадре: (прямоугольник, номер) — для появления по очереди
    static GROUPS: std::cell::RefCell<(Vec<(f32, f32, f32, f32, usize)>, usize)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
    /// строка, к которой привёл поиск: подсвечивается и запоминает, где она
    static FLASH: std::cell::RefCell<Option<(String, f64, Option<f32>)>> = const { std::cell::RefCell::new(None) };
}

/// начало кадра страницы: забыть группы прошлого кадра
pub fn groups_begin() { GROUPS.with(|g| { let mut g = g.borrow_mut(); g.0.clear(); g.1 = 0; }); }
/// группы этого кадра (прямоугольник и порядковый номер)
pub fn groups_drawn() -> Vec<(f32, f32, f32, f32, usize)> { GROUPS.with(|g| g.borrow().0.clone()) }

/// подсветить строку с таким заголовком (после перехода из поиска)
pub fn flash(title: &str) { FLASH.with(|f| *f.borrow_mut() = Some((title.to_string(), crate::host::now(), None))); }
/// где оказалась подсвеченная строка (y в координатах окна), если её уже нарисовали
pub fn flash_y() -> Option<f32> { FLASH.with(|f| f.borrow().as_ref().and_then(|x| x.2)) }

fn flash_row(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, t: &str) {
    let hit = FLASH.with(|f| {
        let mut f = f.borrow_mut();
        match f.as_mut() {
            Some((ft, at, fy)) if ft == t => {
                let age = (crate::host::now() - *at) as f32;
                if age > 2.2 { *f = None; return None; }
                *fy = Some(y);
                Some(age)
            }
            _ => None,
        }
    });
    if let Some(age) = hit {
        // два мягких импульса цветом акцента
        let pulse = ((age * std::f32::consts::PI * 1.8).sin() * 0.5 + 0.5) * (1.0 - age / 2.2);
        ui.c.rrect(x + 6.0, y + 6.0, w - 12.0, h - 12.0, 16.0, ui.p.accent.a((70.0 * pulse) as u8));
        ui.animate();
    }
}

/// заголовок группы; возвращает y, с которого начинается сама группа
pub fn group_title(ui: &mut Ui, x: f32, y: f32, t: &str) -> f32 {
    let p = ui.p;
    GROUPS.with(|g| { let mut g = g.borrow_mut(); let n = g.1; g.0.push((x - 4.0, y, 560.0, 32.0, n)); });
    ui.c.text(F::Extra, 16.0, x + 4.0, y + 20.0, p.ink, t);
    y + 32.0
}

/// подложка группы строк
pub fn group(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32) {
    let p = ui.p;
    GROUPS.with(|g| { let mut g = g.borrow_mut(); let n = g.1; g.0.push((x - 2.0, y - 2.0, w + 4.0, h + 4.0, n)); g.1 += 1; });
    ui.c.rrect(x, y, w, h, 22.0, p.surface);
}

/// линия между строками группы (с отступом слева, как в списках)
pub fn hairline(ui: &mut Ui, x: f32, y: f32, w: f32) {
    let p = ui.p;
    ui.c.rect(x + 20.0, y, w - 40.0, 1.0, p.line);
}

/// текст строки настройки: заголовок и пояснение по вертикальному центру строки высотой h.
/// right — сколько места справа занято элементом управления.
pub fn row_text(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, t: &str, d: &str, right: f32) {
    let p = ui.p;
    flash_row(ui, x, y, w, h, t);
    let tw = w - 40.0 - right;
    if d.is_empty() {
        ui.c.text_fit(F::Semi, 15.0, x + 20.0, y + h / 2.0 + 5.5, tw, p.ink, t);
    } else {
        ui.c.text_fit(F::Semi, 15.0, x + 20.0, y + h / 2.0 - 3.0, tw, p.ink, t);
        ui.c.text_fit(F::Medium, 13.0, x + 20.0, y + h / 2.0 + 16.0, tw, p.muted, d);
    }
}

/// строка-ссылка: вся строка нажимается, справа стрелка
pub fn link_row(ui: &mut Ui, x: f32, y: f32, w: f32, h: f32, t: &str, d: &str, external: bool) -> bool {
    let p = ui.p;
    let hov = ui.hover(x, y, w, h);
    // подсветка под курсором проявляется, стрелка чуть сдвигается
    let k = ui.anim(key_at(0x11E4, x, y), if hov { 1.0 } else { 0.0 }, 0.04);
    if k > 0.01 { ui.c.rrect(x + 6.0, y + 6.0, w - 12.0, h - 12.0, 16.0, p.hover.a((p.hover.3 as f32 * k) as u8)); }
    if hov { ui.cursor(Cursor::Hand); }
    row_text(ui, x, y, w, h, t, d, 40.0);
    icon(ui.c, if external { Ic::External } else { Ic::ChevRight }, x + w - 38.0 + if external { 0.0 } else { 3.0 * k }, y + (h - 18.0) / 2.0, 18.0, p.faint.mix(p.ink, k));
    ui.clicked(x, y, w, h)
}

/// выпадающий список: поле с текущим значением и стрелкой; true — открыть меню
pub fn select(ui: &mut Ui, x: f32, y: f32, w: f32, value: &str) -> bool {
    let p = ui.p;
    let h = 38.0;
    let hov = ui.hover(x, y, w, h);
    ui.c.rrect(x, y, w, h, 13.0, if hov { p.press } else { p.hover });
    ui.c.text_fit(F::Semi, 14.0, x + 14.0, y + 24.0, w - 44.0, p.ink, value);
    icon(ui.c, Ic::ChevDown, x + w - 30.0, y + 11.0, 16.0, p.muted);
    if hov { ui.cursor(Cursor::Hand); }
    ui.clicked(x, y, w, h)
}

/// реплика Mimi: облачко цвета её худи с хвостиком вниз-влево к (tail_x, низ).
/// t 0..1 — появление (подъём и прозрачность). Возвращает высоту облачка.
pub fn bubble(c: &mut Canvas, p: &crate::gfx::Pal, x: f32, bottom: f32, w: f32, tail_x: f32, text: &str, t: f32) -> f32 {
    let lines = c.wrap(F::Semi, 13.0, text, w - 28.0);
    let h = 22.0 + lines.len() as f32 * 18.0;
    let a = (255.0 * t) as u8;
    let y = bottom - h - 8.0 + (1.0 - t) * 6.0;
    c.rrect(x, y, w, h, 14.0, p.voice.a(a));
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(tail_x, y + h - 1.0);
    pb.line_to(tail_x + 14.0, y + h - 1.0);
    pb.line_to(tail_x + 2.0, y + h + 9.0);
    pb.close();
    if let Some(path) = pb.finish() { c.path_fill(&path, p.voice.a(a)); }
    for (i, l) in lines.iter().enumerate() { c.text(F::Semi, 13.0, x + 14.0, y + 26.0 + i as f32 * 18.0, p.on_voice.a(a), l); }
    h
}

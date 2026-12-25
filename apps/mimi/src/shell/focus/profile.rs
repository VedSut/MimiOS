//! Игровые профили: что делать, пока идёт игра, и что после неё. Есть общий профиль и свои у отдельных игр.
//! Режим («Только игра» или жёсткий) и две схемы питания. Чего в профиле игры нет, то берётся из общего.

use super::rules::{key, path_ok};
use crate::sys::schemes::{self, ECO, PERF};
use crate::util::*;
use windows_sys::core::GUID;

const LIST: &str = "GameProfiles";
/// идёт игра: «имя<таб>схема, которая была до неё». Остаётся после сбоя, и тогда всё возвращает новая оболочка
const NOW: &str = "GameNow";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level { #[default] Off, /** закрыть программы из списка */ Soft, /** закрыть всё, кроме исключений */ Hard }

#[derive(Clone, Copy)]
pub enum Plan { /** не менять */ Keep, /** вернуть ту, что была до игры */ Was, Id(GUID) }
impl std::fmt::Debug for Plan { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&plan_to(Some(*self))) } }
impl PartialEq for Plan { fn eq(&self, o: &Plan) -> bool { match (self, o) { (Plan::Keep, Plan::Keep) | (Plan::Was, Plan::Was) => true, (Plan::Id(a), Plan::Id(b)) => schemes::same(a, b), _ => false } } }

/// id пустой — профиль всех игр. None — «как у всех игр»
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Profile { pub id: String, /** путь к игре, которую Mimi не узнала сама */ pub exe: String, pub level: Option<Level>, pub play: Option<Plan>, pub rest: Option<Plan> }

fn plan_to(p: Option<Plan>) -> String { match p { None => String::new(), Some(Plan::Keep) => "keep".into(), Some(Plan::Was) => "was".into(), Some(Plan::Id(g)) => schemes::text(&g) } }
fn plan_from(s: &str) -> Option<Plan> { match s { "keep" => Some(Plan::Keep), "was" => Some(Plan::Was), s => schemes::parse(s).map(Plan::Id) } }

fn to(p: &Profile) -> String {
    let l = match p.level { None => "", Some(Level::Off) => "off", Some(Level::Soft) => "soft", Some(Level::Hard) => "hard" };
    // имя приходит из названия папки, а таб разделяет поля
    [p.id.replace(['\t', '\n', '\r'], " ").as_str(), &p.exe, l, &plan_to(p.play), &plan_to(p.rest)].join("\t")
}
fn from(s: &str) -> Option<Profile> {
    let f: Vec<&str> = s.split('\t').collect();
    let [id, exe, l, a, b] = f[..] else { return None };
    if id.chars().count() > 120 { return None; }
    let level = match l { "off" => Some(Level::Off), "soft" => Some(Level::Soft), "hard" => Some(Level::Hard), _ => None };
    Some(Profile { id: id.into(), exe: if path_ok(exe) { exe.into() } else { String::new() }, level, play: plan_from(a), rest: plan_from(b) })
}

/// профили отдельных игр
pub fn list() -> Vec<Profile> { reg_multi(HKCU, MIMI_KEY, LIST).iter().filter_map(|s| from(s)).filter(|p| !p.id.is_empty()).take(100).collect() }

/// общий профиль: всегда полный
pub fn common() -> Profile {
    let p = reg_multi(HKCU, MIMI_KEY, LIST).iter().filter_map(|s| from(s)).find(|p| p.id.is_empty()).unwrap_or_default();
    Profile { level: Some(general()), play: p.play.or(Some(Plan::Id(PERF))), rest: p.rest.or(Some(Plan::Id(ECO))), ..Default::default() }
}

/// записать один профиль, остальные не трогая
pub fn save(p: &Profile) {
    let mut v: Vec<String> = reg_multi(HKCU, MIMI_KEY, LIST).into_iter().filter(|s| from(s).is_some_and(|q| q.id != p.id)).collect();
    v.push(to(&Profile { level: if p.id.is_empty() { None } else { p.level }, ..p.clone() }));
    reg_set_multi(HKCU, MIMI_KEY, LIST, &v);
    if p.id.is_empty() { if let Some(l) = p.level { set_general(l); } }
}
pub fn remove(id: &str) {
    let v: Vec<String> = reg_multi(HKCU, MIMI_KEY, LIST).into_iter().filter(|s| from(s).is_some_and(|q| q.id != id)).collect();
    reg_set_multi(HKCU, MIMI_KEY, LIST, &v);
}

pub fn general() -> Level { if !flag("Focus", false) { Level::Off } else if flag("FocusHard", false) { Level::Hard } else { Level::Soft } }
pub fn set_general(l: Level) { set_flag("Focus", l != Level::Off); if l != Level::Off { set_flag("FocusHard", l == Level::Hard); } }

/// Профиль, каким он будет в этой игре: своё поверх общего
fn blend(own: Option<Profile>, all: Profile) -> Profile {
    let Some(p) = own else { return all };
    Profile { level: p.level.or(all.level), play: p.play.or(all.play), rest: p.rest.or(all.rest), ..p }
}
pub fn of(game: &str) -> Profile { blend(list().into_iter().find(|p| p.id == game), common()) }

pub fn level(game: Option<&str>) -> Level { match game { Some(g) => of(g).level.unwrap_or_default(), None => general() } }

/// игра, которую человек указал сам
pub fn game(exe: &str) -> Option<String> { let k = key(exe); list().into_iter().find(|p| !p.exe.is_empty() && key(&p.exe) == k).map(|p| p.id) }

/// менять ли схемы питания. На ноутбуке сразу включено: там это и тише, и дольше от батареи
pub fn power() -> bool { flag("GamePower", crate::settings::sysopts::has_battery()) }

/// игра началась
pub fn enter(name: &str) {
    if !power() { return; }
    let Some(was) = schemes::active() else { return };
    // прошлая игра могла не закончиться при нас: помним схему, которая была до неё
    if setting(NOW).is_none_or(|s| s.is_empty()) { set_setting(NOW, &format!("{}\t{}", name.replace('\t', " "), schemes::text(&was))); }
    if let Some(Plan::Id(g)) = of(name).play { schemes::switch(&g, false); }
}

/// игра закончилась
pub fn leave() {
    let Some(now) = setting(NOW).filter(|s| !s.is_empty()) else { return };
    set_setting(NOW, "");
    if !power() { return; }
    let (name, was) = now.split_once('\t').unwrap_or((&now, ""));
    let to = match of(name).rest { Some(Plan::Id(g)) => g, Some(Plan::Was) => match schemes::parse(was) { Some(g) => g, None => return }, _ => return };
    if !schemes::switch(&to, true) || flag("GamePowerTold", false) { return; }
    set_flag("GamePowerTold", true);
    super::say("Игра закончилась, питание переключено", &format!("Включена схема «{}». Что включать в игре и после неё, выбирается здесь.", schemes::name(&to)), "settings:games");
}

/// оболочка упала или компьютер выключили посреди игры
pub fn repair() { schemes::ensure(); leave(); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_the_registry() {
        let p = Profile { id: "Portal 2".into(), exe: r"C:\Games\p2\portal2.exe".into(), level: Some(Level::Hard), play: Some(Plan::Id(PERF)), rest: Some(Plan::Was) };
        assert_eq!(from(&to(&p)), Some(p.clone()));
        let q = Profile { id: "Dota".into(), ..Default::default() };
        assert_eq!(from(&to(&q)), Some(q));
        assert_eq!(from("мусор"), None);
        // подложенный путь с хитростью отбрасывается, профиль остаётся
        assert_eq!(from("A\tC:\\a\\..\\b.exe\thard\t\tkeep"), Some(Profile { id: "A".into(), level: Some(Level::Hard), rest: Some(Plan::Keep), ..Default::default() }));
    }

    #[test]
    fn own_over_common() {
        let all = Profile { level: Some(Level::Soft), play: Some(Plan::Id(PERF)), rest: Some(Plan::Id(ECO)), ..Default::default() };
        let own = Profile { id: "A".into(), level: Some(Level::Off), rest: Some(Plan::Keep), ..Default::default() };
        let r = blend(Some(own), all.clone());
        assert_eq!((r.level, r.play, r.rest), (Some(Level::Off), Some(Plan::Id(PERF)), Some(Plan::Keep)));
        assert_eq!(blend(None, all.clone()), all);
    }
}

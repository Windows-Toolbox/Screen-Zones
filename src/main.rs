//! Screen Zones – puts games and programs borderless into a fixed area of the screen and keeps them there.
//!
//! One wide screen gets back areas that behave like screens of their own: a game is entered once, and from then on
//! it lands in its zone by itself at every start, without a frame, with the desktop next to it still visible and
//! usable. The successor of the Rayman Legends script (`rayman_borderless.ps1`) – "one script per game" becomes
//! "one entry per game".
//!
//! The files:
//!   main.rs      settings, the page, the buttons
//!   watcher.rs   the worker: window events from Windows, holding the games, the keys
//!   win.rs       every Windows call about other programs' windows
//!   zones.rs     where a zone lies on a screen (plain arithmetic)
//!
//! Everything else – the pipe to the Toolbox, loading and saving, the tray menu, single instance – is the kit's job
//! (Toolbox\DESIGN.md 5).
#![windows_subsystem = "windows"]

mod watcher;
mod win;
mod zones;

use kit::app::{self, Program};
use kit::page::{Area, Builder, Item, Look, Picture, Screen, Tile};
use kit::proto::{Health, Status, Tray};
use kit::t;
use serde::{Deserialize, Serialize};

use watcher::{GameState, Report, Taken};
use zones::{Anchor, Custom, Rect, Zone};

/// One game (or program) and where it belongs. A new setting = one field here + one line in `page`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Game {
    pub name: String,
    /// The program's file name ("Rayman Legends.exe") – how its window is recognised. Upper and lower case do
    /// not matter.
    pub exe: String,
    pub zone: Zone,
    /// The entry's own zone, used while `zone` is `Custom`.
    pub custom: Custom,
    /// Off = the entry stays, but the game is left alone.
    pub enabled: bool,
    pub borderless: bool,
    /// Above the taskbar while it is the active window.
    pub on_top: bool,
    /// The mouse cannot leave the window while the game is active – also with the Start menu open over it.
    /// Off by default (optional, Toolbox DESIGN.md 2.7): most games hold the mouse themselves.
    pub mouse: bool,
    /// When its window was last found running (seconds since 1970; 0 = never) – for the sort "Last played".
    pub last: u64,
}

impl Default for Game {
    /// What an entry is when it is added – the program's purpose, so these are on (not "optional", Toolbox
    /// DESIGN.md 2.7).
    fn default() -> Self {
        Game { name: String::new(), exe: String::new(), zone: Zone::Center, custom: Custom::default(), enabled: true, borderless: true, on_top: true, mouse: false, last: 0 }
    }
}

/// Which keys go with the arrows. Chosen on the page: a combination another program (or Windows) has taken
/// already does nothing here, so there is a choice – Win+Alt+arrows, for example, is taken on some PCs.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeySet {
    /// Hardly ever taken.
    #[default]
    WinCtrlAlt,
    /// Turns the screen with some graphics drivers (Intel).
    CtrlAlt,
    WinAlt,
}

impl KeySet {
    pub const ALL: [KeySet; 3] = [KeySet::WinCtrlAlt, KeySet::CtrlAlt, KeySet::WinAlt];

    /// The modifier keys for `RegisterHotKey`.
    pub fn modifiers(self) -> u32 {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_WIN};
        match self {
            KeySet::WinCtrlAlt => MOD_WIN | MOD_CONTROL | MOD_ALT,
            KeySet::CtrlAlt => MOD_CONTROL | MOD_ALT,
            KeySet::WinAlt => MOD_WIN | MOD_ALT,
        }
    }

    /// "Win+Strg+Alt" – Ctrl is written as on the keyboard of the language.
    pub fn name(self) -> String {
        t!(match self {
            KeySet::WinCtrlAlt => "keys.win_ctrl_alt",
            KeySet::CtrlAlt => "keys.ctrl_alt",
            KeySet::WinAlt => "keys.win_alt",
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Settings {
    pub games: Vec<Game>,
    /// The keys to move the active window (opt-in: they are global and could be in use elsewhere).
    pub hotkeys: bool,
    pub keys: KeySet,
    /// "Stay in front": a game stays in front of the taskbar while one works in a window beside it (opt-in).
    pub stay_in_front: bool,
}

/// What a button asks the worker to do – only the worker touches windows while it runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    /// "Give the frame back": the game's window as it was, left alone until "Put it back".
    Release(String),
    Retake(String),
}

pub struct Zones {
    settings: Settings,
    /// The worker is at work.
    running: bool,
    report: Report,
    /// For "Add a game".
    windows: Vec<win::Window>,
    orders: Vec<Order>,
    taken: Taken,
    /// The main screen – for the sizes the page names and its picture …
    screen: Rect,
    /// … and the height of the taskbar on it.
    taskbar: i32,
}

impl Zones {
    fn new() -> Zones {
        Zones { settings: Settings::default(), running: false, report: Report::default(), windows: vec![], orders: vec![], taken: Taken::default(), screen: win::main_screen(), taskbar: win::main_taskbar() }
    }

    fn state(&self, game: &Game) -> GameState {
        self.report.games.get(&game.exe.to_lowercase()).copied().unwrap_or(GameState::NotRunning)
    }
}

fn zone_name(zone: Zone) -> String {
    t!(&format!("zone.{}", zone.key()))
}

impl Game {
    /// Where its zone lies on a screen.
    pub fn rect(&self, screen: Rect) -> Rect {
        self.zone.rect(screen, &self.custom)
    }

    /// Its zone's name – an own zone with its ratio and anchor ("Own: 4:3 middle").
    fn zone_name(&self) -> String {
        match (self.zone, self.custom.parse()) {
            (Zone::Custom, Some(_)) => t!("zone.custom.named", ratio = self.custom.ratio.trim(), at = t!(&format!("anchor.{}", self.custom.at.key()))),
            (Zone::Custom, None) => t!("zone.custom.bad"),
            (z, _) => zone_name(z),
        }
    }
}

/// An entry's name – its file name while it has none.
fn title(g: &Game) -> String {
    if g.name.trim().is_empty() { g.exe.clone() } else { g.name.clone() }
}

/// Seconds since 1970 – `last` counts in them.
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// "2 days ago": how long ago `last` was, at `now` (both seconds since 1970; `last` 0 = never).
fn ago(last: u64, now: u64) -> String {
    if last == 0 {
        return t!("ago.never");
    }
    match now.saturating_sub(last) {
        0..60 => t!("ago.now"),
        d @ 60..3600 => t!("ago.minutes", n = d / 60),
        d @ 3600..86_400 => t!("ago.hours", n = d / 3600),
        86_400..172_800 => t!("ago.yesterday"),
        d => t!("ago.days", n = (d + 43_200) / 86_400),
    }
}

/// The list's groups, in their order – "Active first" sorts by it.
const GROUPS: [(&str, bool); 4] = [("active", true), ("problem", true), ("idle", false), ("off", false)];

/// The list's key – the Toolbox remembers view, filter and sort under it; the screen picture shows the place of
/// its chosen entry.
const LIST: &str = "screen_zones.games";

impl Zones {
    /// The group, the dot and its text of an entry.
    fn row_state(&self, g: &Game) -> (&'static str, Health, String) {
        let size = g.rect(self.screen);
        if !g.enabled {
            return ("off", Health::Unknown, t!("game.off"));
        }
        if !self.running {
            return ("idle", Health::Unknown, t!("game.stopped"));
        }
        match self.state(g) {
            GameState::NotRunning => ("idle", Health::Unknown, t!("game.not_running")),
            GameState::Held => ("active", Health::Ok, t!("game.held", zone = g.zone_name(), w = size.w, h = size.h)),
            GameState::Minimized => ("active", Health::Ok, t!("game.minimized")),
            GameState::Released => ("active", Health::Warn, t!("game.released")),
            GameState::Refused => ("problem", Health::Warn, t!("game.refused", w = size.w, h = size.h)),
            GameState::Denied => ("problem", Health::Bad, t!("game.denied")),
        }
    }

    /// Its window is there right now (held, minimised, given back …).
    fn runs(&self, g: &Game) -> bool {
        self.running && g.enabled && self.state(g) != GameState::NotRunning
    }

    /// Where `zone` lies on the main screen, as a small picture.
    fn picture(&self, r: Rect) -> Picture {
        let s = self.screen;
        Picture { frame: [s.w, s.h], rect: [r.x - s.x, r.y - s.y, r.w, r.h] }
    }

    /// The four tiles at the top: what is held, the entries, the last game played, the keys.
    fn tiles(&self, s: &Settings, now: u64) -> Vec<Tile> {
        let held: Vec<&Game> = s.games.iter().filter(|g| self.running && g.enabled && self.state(g) == GameState::Held).collect();
        let held_tile = match held.first() {
            Some(g) => {
                let r = g.rect(self.screen);
                let text = t!(if g.on_top { "tile.held.on_top" } else { "tile.held.text" }, zone = g.zone_name(), w = r.w, h = r.h);
                Tile { value: held.iter().map(|g| title(g)).collect::<Vec<_>>().join(", "), text, ..Tile::default() }
            }
            None => Tile { value: "–".into(), text: t!(if self.running { "tile.held.none" } else { "tile.held.stopped" }), ..Tile::default() },
        };
        let on = s.games.iter().filter(|g| g.enabled).count();
        let mouse = s.games.iter().filter(|g| g.enabled && g.mouse).count();
        let last = s.games.iter().filter(|g| g.last > 0 && !self.runs(g)).max_by_key(|g| g.last);
        let (keys, keys_text) = if !s.hotkeys {
            (t!("tile.keys.off"), t!("tile.keys.switch_on"))
        } else if !self.report.taken_keys.is_empty() {
            (s.keys.name(), t!("tile.keys.taken", keys = self.report.taken_keys.join(" ")))
        } else {
            (s.keys.name(), t!("tile.keys.text"))
        };
        vec![
            Tile { caption: t!("tile.held"), hint: t!("tile.held.hint"), ..held_tile },
            Tile { caption: t!("tile.entries"), value: s.games.len().to_string(), text: t!("tile.entries.text", on = on, mouse = mouse), hint: t!("tile.entries.hint") },
            Tile {
                caption: t!("tile.last"),
                value: last.map_or_else(|| "–".to_string(), |g| title(g)),
                text: last.map_or_else(|| t!("tile.last.none"), |g| ago(g.last, now)),
                hint: t!("tile.last.hint"),
            },
            Tile { caption: t!("tile.keys"), value: keys, text: keys_text, hint: t!("tile.keys.hint") },
        ]
    }

    /// The main screen to scale: the places the entries use (two zones can be the same place – a wide screen's
    /// left half is its left 16:9), what is held right now, and – dashed – the place of the entry chosen in the list.
    fn screen_block(&self, s: &Settings) -> Screen {
        let sc = self.screen;
        let at = |r: Rect| [r.x - sc.x, r.y - sc.y, r.w, r.h];
        let mut places: Vec<(Rect, Vec<(usize, String)>)> = vec![];
        for g in s.games.iter().filter(|g| g.enabled) {
            let (r, z) = ((g.rect(sc)), (Zone::ALL.iter().position(|z| *z == g.zone).unwrap_or(0), g.zone_name()));
            match places.iter_mut().find(|(p, _)| *p == r) {
                Some((_, zones)) => zones.push(z),
                None => places.push((r, vec![z])),
            }
        }
        // The big places first, so that the smaller ones over them stay visible.
        places.sort_by_key(|(r, _)| std::cmp::Reverse(r.w as i64 * r.h as i64));
        let mut areas: Vec<Area> = places
            .iter()
            .map(|(r, zones)| {
                // Named after the zone most entries there chose; on a tie the one first on the zone buttons.
                let mut names = zones.clone();
                names.sort();
                names.dedup();
                let zone = names.iter().rev().max_by_key(|n| zones.iter().filter(|x| x == n).count()).map(|n| n.1.clone()).unwrap_or_default();
                let label = if zones.len() == 1 { t!("screen.zone.one", zone = zone) } else { t!("screen.zone.many", zone = zone, n = zones.len()) };
                Area { rect: at(*r), label, look: Look::Plain, ..Area::default() }
            })
            .collect();
        for g in s.games.iter().filter(|g| self.running && g.enabled && self.state(g) == GameState::Held) {
            let r = g.rect(sc);
            let text = t!(if g.on_top { "screen.held.on_top" } else { "screen.held" }, w = r.w, h = r.h);
            areas.push(Area { rect: at(r), label: title(g), text, look: Look::Active, ..Area::default() });
        }
        for g in &s.games {
            let label = t!("screen.chosen", game = title(g), zone = g.zone_name());
            areas.push(Area { rect: at(g.rect(sc)), label, look: Look::Chosen, item: g.exe.to_lowercase(), ..Area::default() });
        }
        Screen { caption: t!("screen.caption", w = sc.w, h = sc.h), size: [sc.w, sc.h], taskbar: self.taskbar, areas, list: LIST.into(), hint: t!("screen.hint") }
    }
}

impl Program for Zones {
    type Settings = Settings;
    const META: kit::Meta = kit::meta!();

    fn page(&self, p: &mut Builder, s: &Settings) {
        let now = now();
        p.tiles(self.tiles(s, now));
        // The frame around the page says that it does not run, and has the button; here only what that means.
        if !self.running {
            p.text(t!("page.stopped"));
        }
        p.screen(self.screen_block(s));
        let zones = |g: &Game| -> Vec<(Zone, String, String, Picture)> {
            Zone::ALL
                .iter()
                .map(|z| {
                    let r = z.rect(self.screen, &g.custom);
                    (*z, zone_name(*z), format!("{}×{}", r.w, r.h), self.picture(r))
                })
                .collect()
        };
        let anchors: Vec<(Anchor, String)> = Anchor::ALL.iter().map(|a| (*a, t!(&format!("anchor.{}", a.key())))).collect();
        p.list(LIST, |l| {
            for (id, open) in GROUPS {
                l.group(id, t!(&format!("group.{id}")), open);
            }
            l.sort("last", t!("page.sort.last")).empty(t!("page.empty"));
            l.add(t!("page.add.button"), |p| {
                p.text(t!("page.add.text"));
                if self.windows.is_empty() {
                    // Stopped, no worker has looked which windows are open.
                    p.text(if self.running { t!("page.add.none") } else { t!("page.add.stopped") });
                }
                for w in &self.windows {
                    p.buttons(|b| {
                        b.button(t!("page.add.window", title = w.title.trim(), exe = w.exe), &format!("add:{}", w.exe));
                    });
                }
                p.buttons(|b| {
                    b.button(t!("page.add.refresh"), "refresh");
                });
            });
            for (i, g) in s.games.iter().enumerate() {
                let k = |field: &str| format!("games.{i}.{field}");
                let size = g.rect(self.screen);
                let (group, state, text) = self.row_state(g);
                let item = Item {
                    id: g.exe.to_lowercase(),
                    title: title(g),
                    subtitle: g.exe.clone(),
                    state,
                    text: text.clone(),
                    group: group.into(),
                    tags: vec![g.zone_name()],
                    picture: Some(self.picture(size)),
                    note: if self.runs(g) { t!("game.running_note") } else { ago(g.last, now) },
                    // Most recent first; never played last.
                    order: if g.last > 0 { [("last".to_string(), -(g.last as f64))].into() } else { Default::default() },
                    ..Item::default()
                };
                l.item_renamed(item, &k("name"), t!("game.rename_hint", exe = g.exe), |p| {
                    if g.enabled && self.running {
                        p.status(text, if state == Health::Unknown { Health::Ok } else { state });
                    }
                    p.choice_pictures(t!("game.zone"), &k("zone"), &zones(g));
                    if g.zone == Zone::Custom {
                        p.entry(t!("game.custom.ratio"), &k("custom.ratio"));
                        if g.custom.parse().is_none() {
                            p.status(t!("game.custom.bad"), Health::Warn);
                        }
                        p.choice(t!("game.custom.at"), &k("custom.at"), &anchors);
                    }
                    p.text(t!("game.set_in_game", w = size.w, h = size.h));
                    p.switch(t!("game.enabled"), &k("enabled"));
                    p.switch(t!("game.borderless"), &k("borderless"));
                    p.switch(t!("game.on_top"), &k("on_top"));
                    p.switch(t!("game.mouse"), &k("mouse"));
                    p.buttons(|b| {
                        if self.running && self.state(g) == GameState::Released {
                            b.button(t!("game.retake"), &format!("retake:{}", g.exe));
                        } else if self.running && g.enabled && self.state(g) != GameState::NotRunning {
                            b.button(t!("game.release"), &format!("release:{}", g.exe));
                        }
                        b.danger(t!("game.remove"), &format!("remove:{}", g.exe), t!("game.remove.ask", game = title(g)));
                    });
                });
            }
        });
        p.section(t!("page.beside"), |p| {
            p.switch(t!("page.beside.switch"), "stay_in_front");
            p.text(t!("page.beside.text"));
        });
        p.section_closed(t!("page.keys"), |p| {
            p.switch(t!("page.keys.switch"), "hotkeys");
            // A combination found taken gets a thin red frame – so another one can be chosen at a glance.
            let sets: Vec<(KeySet, String, Option<Health>)> =
                KeySet::ALL.iter().map(|k| (*k, k.name(), self.report.taken_sets.contains(k).then_some(Health::Bad))).collect();
            p.choice_marked(t!("page.keys.set"), "keys", &sets);
            p.text(t!("page.keys.text", keys = s.keys.name()));
            if !self.report.taken_keys.is_empty() {
                let keys: Vec<String> = self.report.taken_keys.iter().map(|arrow| format!("{}+{arrow}", s.keys.name())).collect();
                p.status(t!("page.keys.taken", keys = keys.join(", ")), Health::Warn);
                p.text(t!("page.keys.choose_other"));
            }
            if let Some(m) = &self.report.moved {
                p.status(t!("page.keys.moved", title = m.title.trim(), exe = m.exe, zone = zone_name(m.zone)), Health::Ok);
                p.buttons(|b| {
                    b.button(t!("page.keys.keep"), "keep");
                });
            }
        });
        p.section_closed(t!("page.guide"), |p| {
            let s = self.screen;
            let (c, w) = (Zone::Center.rect(s, &Custom::default()), Zone::Wide.rect(s, &Custom::default()));
            p.text(t!("page.guide.text", sw = s.w, sh = s.h, w169 = c.w, h169 = c.h, w219 = w.w, h219 = w.h));
            p.text(t!("page.guide.pc"));
        });
    }

    fn status(&self, running: bool) -> Status {
        if !running {
            return Status::default();
        }
        let games = &self.settings.games;
        let with = |state: GameState| -> Vec<String> { games.iter().filter(|g| g.enabled && self.state(g) == state).map(title).collect() };
        // What needs a look first: the tray cuts a long line off at its end.
        let parts: Vec<String> = [
            ("status.denied", with(GameState::Denied)),
            ("status.refused", with(GameState::Refused)),
            ("status.held", [with(GameState::Held), with(GameState::Minimized)].concat()),
        ]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(id, names)| t!(id, games = names.join(", ")))
        .collect();
        let text = if !parts.is_empty() {
            parts.join(" · ")
        } else if games.is_empty() {
            t!("status.no_games")
        } else {
            t!("status.ready")
        };
        let state = if !with(GameState::Denied).is_empty() {
            Health::Bad
        } else if !with(GameState::Refused).is_empty() {
            Health::Warn
        } else {
            Health::Ok
        };
        Status { running, state, text }
    }

    fn tray(&self) -> Tray {
        Tray { line: self.status(self.running).text, menu: vec![], live: vec![] }
    }

    fn applied(&mut self, s: &Settings) {
        self.settings = s.clone();
        let mut windows = std::mem::take(&mut self.windows);
        windows.retain(|w| !s.games.iter().any(|g| g.exe.eq_ignore_ascii_case(&w.exe)));
        self.windows = windows;
    }

    fn action(&mut self, name: &str, s: &mut Settings) -> Option<String> {
        let (verb, exe) = name.split_once(':').unwrap_or((name, ""));
        let game = s.games.iter().position(|g| g.exe.eq_ignore_ascii_case(exe));
        match verb {
            "add" if game.is_some() => return Some(t!("toast.already", exe = exe)),
            "add" => {
                let title = self.windows.iter().find(|w| w.exe == exe).map(|w| w.title.trim().to_string()).filter(|t| !t.is_empty());
                let name = title.unwrap_or_else(|| exe.trim_end_matches(".exe").trim_end_matches(".EXE").to_string());
                s.games.push(Game { name: name.clone(), exe: exe.to_string(), ..Game::default() });
                self.windows.retain(|w| w.exe != exe);
                return Some(t!("toast.added", game = name));
            }
            "remove" => {
                if let Some(i) = game {
                    let g = s.games.remove(i);
                    return Some(t!("toast.removed", game = g.name));
                }
            }
            "release" => self.orders.push(Order::Release(exe.to_string())),
            "retake" => self.orders.push(Order::Retake(exe.to_string())),
            "keep" => {
                let m = self.report.moved.take()?;
                if !s.games.iter().any(|g| g.exe.eq_ignore_ascii_case(&m.exe)) {
                    let name = if m.title.trim().is_empty() { m.exe.trim_end_matches(".exe").to_string() } else { m.title.trim().to_string() };
                    // The zone it was moved into is the one it keeps.
                    s.games.push(Game { name: name.clone(), exe: m.exe, zone: m.zone, ..Game::default() });
                    return Some(t!("toast.added", game = name));
                }
            }
            "refresh" => {
                self.windows = watcher::addable(win::windows(), s);
            }
            _ => {}
        }
        None
    }

    /// Quitting gives every window back – also while the worker is busy elsewhere.
    fn shutdown(&mut self) {
        let taken: Vec<_> = self.taken.lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
        win::give_back_all(taken);
    }
}

fn main() {
    kit::texts!();
    app::init(&Zones::META);
    app::run(Zones::new(), watcher::work);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones(running: bool) -> Zones {
        kit::texts!();
        kit::i18n::set_language("en");
        Zones { running, screen: Rect::new(0, 0, 5120, 1440), ..Zones::new() }
    }

    fn rayman() -> Game {
        Game { name: "Rayman Legends".into(), exe: "Rayman Legends.exe".into(), ..Game::default() }
    }

    fn page(z: &Zones, s: &Settings) -> String {
        let v = serde_json::to_value(s).unwrap();
        let mut b = Builder::new(&v);
        z.page(&mut b, s);
        serde_json::to_string(&b.finish()).unwrap()
    }

    /// Every key the page names is a field of the settings (Toolbox\DESIGN.md 13) – with an entry, so that its
    /// keys (`games.0.zone`) are there.
    #[test]
    fn page_keys_are_settings() {
        let z = zones(true);
        let s = Settings { games: vec![rayman(), Game::default()], ..Settings::default() };
        kit::page::check_keys_with(&s, |p| z.page(p, &s)).unwrap();
        kit::page::check_keys::<Settings>(|p| z.page(p, &Settings::default())).unwrap();
    }

    /// Every text id used in the code exists, in every language.
    #[test]
    fn texts_are_complete() {
        kit::i18n::check_ids(env!("CARGO_MANIFEST_DIR")).unwrap();
        zones(false);
        for z in Zone::ALL {
            assert!(kit::i18n::has(&format!("zone.{}", z.key())), "{z:?}");
        }
    }

    #[test]
    fn the_page_tells_the_state_of_each_game() {
        let mut z = zones(false);
        let s = Settings { games: vec![rayman()], ..Settings::default() };
        let text = page(&z, &s);
        assert!(text.contains("No window is being placed right now") && text.contains("2560×1440") && !text.contains("play:"));
        assert!(text.contains(r#""type":"list","key":"screen_zones.games""#) && text.contains(r#""id":"rayman legends.exe""#));
        assert!(text.contains(r#""group":"idle""#) && text.contains(r#""tags":["16:9 middle"]"#));
        assert!(!text.contains("release:"), "nothing to give back while stopped");
        assert!(!text.contains("No suitable window is open"), "stopped, nobody has looked");

        z.running = true;
        z.applied(&s);
        z.report.games.insert("rayman legends.exe".into(), GameState::Held);
        let text = page(&z, &s);
        assert!(!text.contains("No window is being placed"));
        assert!(text.contains("Held: 16:9 middle, 2560×1440") && text.contains("release:Rayman Legends.exe"));
        assert!(text.contains(r#""group":"active""#), "a held game is active");
        assert_eq!(z.status(true).text, "Holding: Rayman Legends");
        z.report.games.insert("rayman legends.exe".into(), GameState::Released);
        assert!(page(&z, &s).contains("retake:Rayman Legends.exe"));
        z.report.games.insert("rayman legends.exe".into(), GameState::Denied);
        assert_eq!(z.status(true).state, Health::Bad);
        assert_eq!(z.status(true).text, "Started as administrator: Rayman Legends", "not \"Holding\"");
        assert!(page(&z, &s).contains(r#""group":"problem""#));
        z.report.games.insert("rayman legends.exe".into(), GameState::Refused);
        assert_eq!(z.status(true).state, Health::Warn);
        assert_eq!(z.status(true).text, "Does not take the size: Rayman Legends");
        let off = Settings { games: vec![Game { enabled: false, last: 50, ..rayman() }], ..Settings::default() };
        let text = page(&z, &off);
        assert!(text.contains(r#""group":"off""#) && text.contains(r#""order":{"last":-50.0}"#));
        assert!(page(&z, &s).contains("2560×1440"));

        z.report.games.clear();
        assert_eq!(z.status(true).text, "Ready – none of your games is running");
        z.applied(&Settings::default());
        assert_eq!(z.status(true).text, "No game entered yet", "the frame puts \"Running\" before it");
        assert_eq!(z.status(false), Status::default());
        // A key taken by another program, a window moved with a key.
        z.report.taken_keys.extend(["←".into(), "↑".into()]);
        z.report.taken_sets.push(KeySet::WinCtrlAlt);
        z.report.moved = Some(watcher::Moved { exe: "game.exe".into(), title: "Game".into(), zone: Zone::Right });
        let text = page(&z, &Settings::default());
        assert!(text.contains("Already used by another program or by Windows: Win+Ctrl+Alt+←, Win+Ctrl+Alt+↑") && text.contains("\"keep\""));
        assert!(text.contains("\"label\":\"Win+Ctrl+Alt\",\"state\":\"bad\"") && text.contains("\"label\":\"Ctrl+Alt\"}"), "the taken set is marked");
        // German keyboards say Strg.
        kit::i18n::set_language("de");
        assert_eq!(KeySet::WinCtrlAlt.name(), "Win+Strg+Alt");
        kit::i18n::set_language("en");
    }

    /// The order of the page: what it is there for first, "Good to know" folded and last. Log, settings file and the
    /// state are the frame's (Toolbox\DESIGN.md 4.4).
    #[test]
    fn good_to_know_comes_last() {
        use kit::page::Block;
        for running in [false, true] {
            let z = zones(running);
            let s = Settings { games: vec![rayman()], ..Settings::default() };
            let v = serde_json::to_value(&s).unwrap();
            let mut b = Builder::new(&v);
            z.page(&mut b, &s);
            let blocks = b.finish().blocks;
            assert!(matches!(blocks[0], Block::Tiles { .. }));
            let sections: Vec<(&str, bool)> = blocks.iter().filter_map(|b| if let Block::Section { title, open, .. } = b { Some((title.as_str(), *open)) } else { None }).collect();
            assert_eq!(sections, [("Working beside the game", true), ("Keys", false), ("Good to know", false)]);
            assert!(matches!(blocks.last(), Some(Block::Section { .. })));
        }
    }

    /// Removing an entry asks, names the game and says what happens to its window.
    #[test]
    fn removing_asks_first() {
        use kit::page::{Block, ButtonLook};
        let z = zones(true);
        let s = Settings { games: vec![rayman()], ..Settings::default() };
        let v = serde_json::to_value(&s).unwrap();
        let mut b = Builder::new(&v);
        z.page(&mut b, &s);
        let blocks = b.finish().blocks;
        let list = blocks.iter().find_map(|b| if let Block::List(l) = b { Some(l) } else { None }).unwrap();
        let buttons = list.items[0].blocks.iter().find_map(|b| if let Block::Buttons { buttons } = b { Some(buttons) } else { None }).unwrap();
        let remove = buttons.iter().find(|b| b.action == "remove:Rayman Legends.exe").unwrap();
        assert_eq!(remove.look, ButtonLook::Danger);
        assert!(remove.confirm.contains("“Rayman Legends”") && remove.confirm.contains("frame"), "{}", remove.confirm);
    }

    #[test]
    fn buttons() {
        let mut z = zones(true);
        let mut s = Settings::default();
        z.windows = vec![win::Window { hwnd: 1, pid: 2, exe: "Game.exe".into(), title: " My Game ".into(), area: 9 }];
        assert_eq!(z.action("add:Game.exe", &mut s).unwrap(), "Added: My Game");
        assert_eq!(s.games, vec![Game { name: "My Game".into(), exe: "Game.exe".into(), ..Game::default() }]);
        assert!(z.windows.is_empty(), "no longer offered");
        assert!(z.action("add:game.EXE", &mut s).unwrap().contains("already"));
        // Without a window in the list the name comes from the file.
        z.action("add:Other.exe", &mut s);
        assert_eq!(s.games[1].name, "Other");
        z.action("release:Game.exe", &mut s);
        z.action("retake:Game.exe", &mut s);
        assert_eq!(z.orders, vec![Order::Release("Game.exe".into()), Order::Retake("Game.exe".into())]);
        assert_eq!(z.action("remove:Game.exe", &mut s).unwrap(), "Removed: My Game");
        assert_eq!(s.games.len(), 1);
        // Keeping a window moved with a key.
        z.report.moved = Some(watcher::Moved { exe: "Moved.exe".into(), title: "Moved".into(), zone: Zone::Left });
        z.action("keep", &mut s);
        assert_eq!((s.games[1].exe.as_str(), s.games[1].zone), ("Moved.exe", Zone::Left));
        assert_eq!(z.action("keep", &mut s), None, "only once");
        // No Play any more: neither on the page nor in the tray.
        assert_eq!(z.action("play:Other.exe", &mut s), None);
        s.games.push(rayman());
        z.applied(&s);
        assert!(z.tray().menu.is_empty());
    }

    #[test]
    fn a_set_reaches_one_game() {
        let s = Settings { games: vec![rayman(), Game::default()], ..Settings::default() };
        let s = kit::page::apply_set(&s, "games.0.zone", serde_json::json!("left")).unwrap();
        assert_eq!((s.games[0].zone, s.games[1].zone), (Zone::Left, Zone::Center));
        let s = kit::page::apply_set(&s, "games.1.name", serde_json::json!("Renamed")).unwrap();
        assert_eq!(s.games[1].name, "Renamed");
        assert!(kit::page::apply_set(&s, "games.0.zone", serde_json::json!("middle")).is_err());
        // An old file with fields missing keeps the defaults.
        let s: Settings = serde_json::from_str(r#"{"games":[{"exe":"a.exe"}]}"#).unwrap();
        assert_eq!(s.games[0], Game { exe: "a.exe".into(), ..Game::default() });
        // An entry from before 1.1 with a waiting time and Play: both are dropped, the rest stays.
        let s: Settings = serde_json::from_str(r#"{"games":[{"exe":"a.exe","delay":3,"launch":"uplay://launch/410/0","zone":"left"}]}"#).unwrap();
        assert_eq!(s.games[0], Game { exe: "a.exe".into(), zone: Zone::Left, ..Game::default() });
    }

    #[test]
    fn how_long_ago() {
        zones(false);
        let now = 1_795_785_795;
        assert_eq!(ago(0, now), "never");
        assert_eq!(ago(now - 20, now), "just now");
        assert_eq!(ago(now - 600, now), "10 min ago");
        assert_eq!(ago(now - 16_349, now), "4 h ago");
        assert_eq!(ago(now - 100_000, now), "yesterday");
        assert_eq!(ago(now - 779_122, now), "9 days ago");
        assert_eq!(ago(now + 50, now), "just now", "a clock that went back");
    }

    /// The dashboard: tiles, the screen with its places, a picture per entry and per zone, the name to change.
    #[test]
    fn the_page_shows_the_screen() {
        let mut z = zones(true);
        let citrix = Game { name: "Citrix".into(), exe: "Citrix.exe".into(), zone: Zone::RightHalf, last: 100, ..Game::default() };
        let ac = Game { name: "AC".into(), exe: "AC.exe".into(), zone: Zone::LeftHalf, mouse: true, last: 50, ..Game::default() };
        let other = Game { name: "Other".into(), exe: "Other.exe".into(), zone: Zone::Left, ..Game::default() };
        let s = Settings { games: vec![citrix, ac, other], hotkeys: true, keys: KeySet::CtrlAlt, ..Settings::default() };
        z.applied(&s);
        z.report.games.insert("citrix.exe".into(), GameState::Held);
        let tiles = z.tiles(&s, 1000);
        assert_eq!((tiles[0].value.as_str(), tiles[0].text.as_str()), ("Citrix", "Right half · 2560×1440 · in front of the taskbar"));
        assert_eq!((tiles[1].value.as_str(), tiles[1].text.as_str()), ("3", "3 switched on · 1 hold the mouse"));
        assert_eq!(tiles[2].value, "AC", "the running one does not count as last played");
        assert_eq!((tiles[3].value.as_str(), tiles[3].text.as_str()), ("Ctrl+Alt", "← ↓ → zone · ↑ frame back"));

        let screen = z.screen_block(&s);
        let plain: Vec<&str> = screen.areas.iter().filter(|a| a.look == Look::Plain).map(|a| a.label.as_str()).collect();
        assert_eq!(plain, ["Right half · 1 entry", "Left half · 2 entries"], "left half and 16:9 left are one place on 32:9");
        let active: Vec<&Area> = screen.areas.iter().filter(|a| a.look == Look::Active).collect();
        assert_eq!((active.len(), active[0].rect), (1, [2560, 0, 2560, 1440]));
        assert!(screen.areas.iter().any(|a| a.look == Look::Chosen && a.item == "ac.exe" && a.label == "AC → Left half"));
        assert_eq!(screen.list, LIST);

        let text = page(&z, &s);
        assert!(text.contains(r#""picture":{"frame":[5120,1440],"rect":[0,0,2560,1440]}"#), "an entry's picture");
        assert!(text.contains(r#""rename":{"key":"games.1.name","hint":"Name in the list – the game is still recognised by AC.exe"}"#));
        assert!(text.contains(r#""note":"running""#), "the held one says so at the end of its row");
        assert!(text.contains(r#""label":"21:9 middle","picture":{"frame":[5120,1440],"rect":[880,0,3360,1440]},"text":"3360×1440""#), "a zone button");
        assert!(!text.contains("delay") && !text.contains("launch"));
    }
}

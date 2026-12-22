//! The worker: it watches windows appear, puts every game that has an entry into its zone and keeps it there.
//!
//! It does not ask Windows again and again: Windows reports what happens to windows (`SetWinEventHook` – a window
//! is shown, becomes active, is moved, disappears), and the worker reacts. Idle, it sleeps in the message loop.
//! Only while it holds a game it also looks once a second whether the game brought its frame back – a game may
//! change its style without moving (Rayman after changing its options).
//!
//! Everything the worker took it gives back – when an entry is removed or switched off, on "Give the frame back",
//! when the program is stopped or quits. No window stays without its frame.
//!
//! The log names a window when it is taken, when it refuses and when it is let go – program, window class, sizes.
//! Never its title: that may be private (a document, a chat).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kit::app::Runtime;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::win::{self, Hwnd, Original};
use crate::zones::{Custom, Rect, Zone};
use crate::{Game, KeySet, Order, Settings, Zones};

/// The windows the worker holds, with how they were before – shared with the program, so that quitting gives
/// them back even while the worker is busy.
pub type Taken = Arc<Mutex<HashMap<Hwnd, Original>>>;

/// What a game's entry is doing right now – for its line on the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GameState {
    NotRunning,
    Held,
    /// The game keeps changing its size back.
    Refused,
    /// The game runs with admin rights.
    Denied,
    /// Minimised – or the game hid its window.
    Minimized,
    /// "Give the frame back" was clicked – left alone until "Put it back" or the next start of the game.
    Released,
}

/// A window moved with a key that has no entry yet – the page offers to keep it as a game.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    pub exe: String,
    pub title: String,
    pub zone: Zone,
}

/// What the worker found out – published to the program for status, page and tray.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    /// Per entry, by its exe in lower case.
    pub games: BTreeMap<String, GameState>,
    /// The arrows of the chosen keys another program had already taken ("←").
    pub taken_keys: Vec<String>,
    /// The key combinations with at least one arrow taken – the chosen one and, looked at when the keys are
    /// switched on or another combination is chosen, the others.
    pub taken_sets: Vec<KeySet>,
    pub moved: Option<Moved>,
}

/// The keys (switched on with "Keys" on the page, with the modifiers chosen there): id, key, zone – `None` = give
/// the frame back – and the arrow's sign.
pub const KEYS: [(i32, u16, Option<Zone>, &str); 4] = [(1, VK_LEFT, Some(Zone::Left), "←"), (2, VK_DOWN, Some(Zone::Center), "↓"), (3, VK_RIGHT, Some(Zone::Right), "→"), (4, VK_UP, None, "↑")];

/// Can another program's keys be told apart from free ones? Only by trying: registered and given back at once.
fn taken(set: KeySet) -> bool {
    KEYS.iter().any(|(id, vk, _, _)| {
        let probe = 100 + id;
        let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), probe, set.modifiers() | MOD_NOREPEAT, *vk as u32) } != 0;
        if ok {
            unsafe { UnregisterHotKey(std::ptr::null_mut(), probe) };
        }
        !ok
    })
}

/// Posted to the worker's thread: settings, an order, Start or Stop – look at it.
pub const WM_WAKE: u32 = WM_APP + 1;

/// How the worker treats a held window.
#[derive(Debug, Clone, PartialEq)]
struct Target {
    zone: Zone,
    custom: Custom,
    borderless: bool,
    on_top: bool,
    /// The mouse stays inside the window while the game is active.
    mouse: bool,
}

impl Target {
    fn of(game: &Game) -> Target {
        Target { zone: game.zone, custom: game.custom.clone(), borderless: game.borderless, on_top: game.on_top, mouse: game.mouse }
    }
}

struct Held {
    pid: u32,
    /// Lower case.
    exe: String,
    target: Target,
    /// Moved with a key, no entry.
    by_key: bool,
    state: GameState,
    /// When it was taken, and how big it was then (its area) – a much bigger window soon after is the real game.
    since: Instant,
    area: i64,
    /// The game hid the window (`IsWindowVisible` alone would not do: a window may be taken before it is shown).
    hidden: bool,
    /// The window it was taken for, because the game had hidden that one – shown again, that one is the game again.
    instead_of: Option<Hwnd>,
    /// When it was put back into its zone lately – a game that undoes it more than `FIXES` times in `FIX_TIME`
    /// is left alone ("refuses the size") instead of fought with.
    fixes: Vec<Instant>,
    /// It refused: when it was given up or tried again last, and how many of the later tries (`RETRY`) are used up.
    /// Kept for a while after it fits: some games take the size for a moment and then undo it.
    refused: Option<(Instant, usize)>,
    on_top_now: bool,
    /// When Screen Zones changed that last (never: `None`) – for `TOP_SETTLE` after it the order of the windows is made
    /// sure of.
    on_top_since: Option<Instant>,
    /// It is the active window.
    active: bool,
    /// It was the active window, and nothing was put over it since – so it may stay in front while one works in a
    /// window beside it ("Stay in front", `front`).
    kept: bool,
    /// A window that is "on top" itself was opened over it. If it is still there when one goes on beside the game, the
    /// game stays behind it.
    above: Option<Hwnd>,
    /// For the log: how often it was put back, took "on top" away by itself, and whether the mouse was held.
    put_back: u32,
    top_lost: u32,
    mouse_held: bool,
}

impl Held {
    /// A new chance for a game that refused: clicked into, restored, or its entry changed.
    fn forgive(&mut self) {
        self.fixes.clear();
        self.refused = None;
        if self.state == GameState::Refused {
            self.state = GameState::Held;
        }
    }
}

/// What the active window is to a held game.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Active {
    /// The game itself, or a window that belongs to it.
    Game,
    /// The taskbar, the Start menu, the window switcher, the desktop, the menu of a tray icon: open for a moment, then
    /// one goes on.
    Shell,
    /// A window over the game's place: this one.
    Over(Hwnd),
    /// A window beside the game – or none (Windows is just switching).
    Beside,
}

/// Is the game in front of the taskbar? While it is active, as ever. With "Stay in front" (`stay`) also while a window
/// beside it is active, once it was active itself – until a window over its place is chosen. The Start menu and the
/// taskbar come before it for as long as they are used; so does the taskbar fetched with the mouse (`fetched`) – even
/// for an active game beside the one the mouse is below, or only a part of the taskbar would show.
fn front(kept: &mut bool, active: Active, stay: bool, fetched: bool) -> bool {
    match active {
        Active::Game => {
            *kept = true;
            !fetched
        }
        Active::Over(_) => {
            *kept = false;
            false
        }
        Active::Shell => false,
        Active::Beside => stay && *kept && !fetched,
    }
}

/// The taskbar fetched with the mouse at the bottom edge of the screen, below a game that stays in front (`hwnd`).
struct Fetched {
    hwnd: Hwnd,
    /// When the mouse was last at the taskbar or something opened from it.
    used: Instant,
}

const FIXES: usize = 3;
const FIX_TIME: Duration = Duration::from_secs(2);
/// While a game is held: the look whether its frame came back.
const LOOK: Duration = Duration::from_secs(1);
/// The list of windows on the page is built again this long after windows came or went – once for a burst.
const LIST_DELAY: Duration = Duration::from_millis(500);
/// A game that refused gets one more try this long after it did, and another this long after that one – many only
/// refuse while they are loading.
const RETRY: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];
/// In its zone for so long, a game that refused counts as one that takes the size.
const SETTLED: Duration = Duration::from_secs(30);
/// So long after its first window a program's much bigger one is taken for the real game (the first was a splash
/// screen or a launcher). Later, a second big window is just that: a second window.
const STARTING: Duration = Duration::from_secs(60);
/// Some games take "on top" away right after they became active (GTA V, Citrix): looked at again this soon, instead of
/// with the next regular look – the taskbar would show until then.
const TOP_LOOKS: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(350)];
/// So long after a change the order of the windows is made sure of, in both directions: Windows may lose a change
/// (`win::set_topmost`). Later a game that puts itself "on top" is left alone.
const TOP_SETTLE: Duration = Duration::from_millis(1500);
/// While a game stays in front of the taskbar: the look whether the mouse is at the bottom edge to fetch it …
const EDGE_LOOK: Duration = Duration::from_millis(100);
/// … and how long the mouse may be off the taskbar before the game comes back – the way to a preview above it.
const EDGE_STAY: Duration = Duration::from_millis(400);
/// While the mouse is held: the look whether Windows (or the game) let it go – it is held again at once.
const CLIP_LOOK: Duration = Duration::from_millis(50);

// ---------- the events from Windows ----------

thread_local! {
    /// What the hooks reported – collected by the callback, worked through by the loop.
    static EVENTS: RefCell<Vec<(u32, Hwnd)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn on_event(_hook: HWINEVENTHOOK, event: u32, hwnd: windows_sys::Win32::Foundation::HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    // Only whole windows – not the caret, the cursor or a part of a window.
    if object == OBJID_WINDOW && child == CHILDID_SELF as i32 && !hwnd.is_null() {
        EVENTS.with(|e| e.borrow_mut().push((event, hwnd as Hwnd)));
    }
}

fn hook(from: u32, to: u32, pid: u32) -> HWINEVENTHOOK {
    unsafe { SetWinEventHook(from, to, std::ptr::null_mut(), Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) }
}

// ---------- the watcher ----------

pub struct Watcher {
    settings: Settings,
    taken: Taken,
    held: HashMap<Hwnd, Held>,
    /// Process → exe (lower case) and when the process was started: "Give the frame back" – left alone until it ends.
    released: HashMap<u32, (String, Option<u64>)>,
    hooks: Vec<HWINEVENTHOOK>,
    /// "Moved" is reported only for the windows of held games, so it is hooked per process.
    moves: HashMap<u32, HWINEVENTHOOK>,
    /// The keys registered right now, and with which modifiers.
    keys_on: Option<KeySet>,
    report: Report,
    /// The windows last shown in "Add a game", and since when that list is out of date.
    listed: Vec<Hwnd>,
    list_due: Option<Instant>,
    last_look: Instant,
    /// The game the mouse is held for, and where – only this rectangle is let go again (a clip set by someone
    /// else stays).
    clip: Option<(Hwnd, Rect)>,
    last_clip: Instant,
    /// When to look again whether the games are still "on top" (`TOP_LOOKS`).
    top_looks: Vec<Instant>,
    fetched: Option<Fetched>,
    last_edge: Instant,
}

fn key(exe: &str) -> String {
    exe.to_lowercase()
}

impl Watcher {
    pub fn new(settings: Settings, taken: Taken) -> Watcher {
        Watcher {
            settings,
            taken,
            held: HashMap::new(),
            released: HashMap::new(),
            hooks: vec![],
            moves: HashMap::new(),
            keys_on: None,
            report: Report::default(),
            listed: vec![],
            list_due: Some(Instant::now()),
            last_look: Instant::now(),
            clip: None,
            last_clip: Instant::now(),
            top_looks: vec![],
            fetched: None,
            last_edge: Instant::now(),
        }
    }

    fn game(&self, exe: &str) -> Option<&Game> {
        self.settings.games.iter().find(|g| g.enabled && key(&g.exe) == exe)
    }

    /// Starts watching: the hooks, the keys, and one look at the windows that are open already – so "game first,
    /// then Screen Zones" works as well as the other way round.
    pub fn start(&mut self) {
        self.hooks = [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE)]
            .into_iter()
            .map(|(from, to)| hook(from, to, 0))
            .filter(|h| !h.is_null())
            .collect();
        if self.hooks.len() < 3 {
            kit::app::log("not every window hook could be set");
        }
        self.keys(self.settings.hotkeys.then_some(self.settings.keys));
        self.scan();
    }

    /// Stops watching and gives every window back.
    pub fn stop(&mut self) {
        self.free_mouse();
        let originals: Vec<_> = self.taken.lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
        win::give_back_all(originals);
        for hwnd in self.held.keys().copied().collect::<Vec<_>>() {
            self.forget(hwnd);
        }
        for h in self.hooks.drain(..).chain(self.moves.drain().map(|(_, h)| h)) {
            unsafe { UnhookWinEvent(h) };
        }
        self.keys(None);
        self.released.clear();
    }

    /// Registers the keys with these modifiers (`None`: no keys), and finds out which combinations are taken.
    fn keys(&mut self, want: Option<KeySet>) {
        if want == self.keys_on {
            return;
        }
        if self.keys_on.is_some() {
            for (id, ..) in KEYS {
                unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
            }
        }
        self.keys_on = want;
        self.report.taken_keys.clear();
        self.report.taken_sets.clear();
        let Some(set) = want else {
            self.report.moved = None;
            return;
        };
        for (id, vk, _, arrow) in KEYS {
            if unsafe { RegisterHotKey(std::ptr::null_mut(), id, set.modifiers() | MOD_NOREPEAT, vk as u32) } == 0 {
                self.report.taken_keys.push(arrow.to_string());
            }
        }
        // The chosen combination as just found; the others tried – the own one cannot be, it is registered now.
        self.report.taken_sets = KeySet::ALL.into_iter().filter(|k| if *k == set { !self.report.taken_keys.is_empty() } else { taken(*k) }).collect();
    }

    /// New settings (a change on the page, an entry added or removed): every held window follows its entry at once.
    pub fn settings(&mut self, settings: Settings) {
        let old = std::mem::replace(&mut self.settings, settings);
        for hwnd in self.held.keys().copied().collect::<Vec<_>>() {
            let h = self.held.get_mut(&hwnd).expect("just listed");
            if h.by_key {
                // Moved with a key and entered since ("Keep it as a game"): from now on it follows its entry.
                if !self.settings.games.iter().any(|g| key(&g.exe) == h.exe) {
                    continue;
                }
                h.by_key = false;
            }
            let h = &self.held[&hwnd];
            let Some(target) = self.game(&h.exe).map(Target::of) else {
                self.give_back(hwnd); // removed or switched off
                continue;
            };
            if target != h.target {
                if h.target.borderless && !target.borderless {
                    // The frame comes back: give everything back, then place the framed window.
                    let original = self.taken.lock().unwrap_or_else(|e| e.into_inner()).get(&hwnd).copied();
                    if let Some(o) = original {
                        win::give_back(hwnd, &o);
                    }
                }
                let h = self.held.get_mut(&hwnd).expect("just looked up");
                h.target = target;
                h.forgive();
                self.put(hwnd);
            }
        }
        // A zone chosen anew for a released game: it is wanted back.
        for g in &self.settings.games {
            if old.games.iter().any(|o| key(&o.exe) == key(&g.exe) && (o.zone != g.zone || o.custom != g.custom)) {
                self.released.retain(|_, (exe, _)| *exe != key(&g.exe));
            }
        }
        if old.stay_in_front != self.settings.stay_in_front {
            self.fetched = None;
            self.tops(win::foreground());
        }
        self.keys(self.settings.hotkeys.then_some(self.settings.keys));
        self.scan();
    }

    pub fn orders(&mut self, orders: Vec<Order>) {
        for order in orders {
            match order {
                Order::Release(exe) => {
                    let exe = key(&exe);
                    for hwnd in self.held.iter().filter(|(_, h)| h.exe == exe).map(|(w, _)| *w).collect::<Vec<_>>() {
                        let pid = self.held[&hwnd].pid;
                        self.give_back(hwnd);
                        self.released.insert(pid, (exe.clone(), win::process_start(pid)));
                    }
                }
                Order::Retake(exe) => {
                    let exe = key(&exe);
                    self.released.retain(|_, (e, _)| *e != exe);
                    self.scan();
                }
            }
        }
    }

    /// One look at all windows: every game with an entry that is not held yet is taken – at once, its window is
    /// there already.
    fn scan(&mut self) {
        for w in win::windows() {
            self.seen(&w);
        }
    }

    /// A window that could be a game: taken at once. A game that rebuilds its window right after starting gets
    /// it put back at once as well (the move event) – no waiting time needed (the Rayman script waited 3 s).
    fn seen(&mut self, w: &win::Window) {
        let exe = key(&w.exe);
        if self.game(&exe).is_none() || self.released.contains_key(&w.pid) {
            return;
        }
        if let Some((&hwnd, h)) = self.held.iter().find(|(_, h)| h.pid == w.pid) {
            // The program has a window that is held already. This one is the real game if that one is gone or hidden,
            // or – while the game is starting – was much smaller: a splash screen, a launcher. Or if that one was only
            // taken while the game had hidden this one.
            let first = h.hidden || !win::exists(hwnd) || h.instead_of == Some(w.hwnd) || (h.since.elapsed() < STARTING && w.area > 2 * h.area);
            if hwnd == w.hwnd || !first {
                return;
            }
            let hidden = h.hidden.then_some(hwnd);
            kit::app::log(&format!("{exe}: a new window ({}) instead of the first one ({})", win::class(w.hwnd), win::class(hwnd)));
            self.give_back(hwnd);
            let Some(target) = self.game(&exe).map(Target::of) else { return };
            self.hold(w.hwnd, w.pid, &exe, target, false);
            if let Some(h) = self.held.get_mut(&w.hwnd) {
                h.instead_of = hidden;
            }
            return;
        }
        self.take(w.pid, &exe);
    }

    /// Takes the biggest window of a process – a launcher's small window of the same program is not the game.
    fn take(&mut self, pid: u32, exe: &str) {
        let Some(game) = self.game(exe) else { return };
        let target = Target::of(game);
        let Some(w) = win::windows().into_iter().filter(|w| w.pid == pid).max_by_key(|w| w.area) else { return };
        self.hold(w.hwnd, pid, exe, target, false);
    }

    /// The held window is gone: is another one of the same program there already, the real game after its splash screen?
    fn gone(&mut self, hwnd: Hwnd) {
        let Some((pid, exe)) = self.held.get(&hwnd).map(|h| (h.pid, h.exe.clone())) else { return };
        self.forget(hwnd);
        if !self.released.contains_key(&pid) {
            self.take(pid, &exe);
        }
    }

    fn hold(&mut self, hwnd: Hwnd, pid: u32, exe: &str, target: Target, by_key: bool) {
        self.taken.lock().unwrap_or_else(|e| e.into_inner()).entry(hwnd).or_insert_with(|| win::original(hwnd));
        let (rect, screen) = (win::window_rect(hwnd).unwrap_or_default(), win::screen_of(hwnd));
        let zone = target.zone.rect(screen, &target.custom);
        let by = if by_key { ", by key" } else { "" };
        kit::app::log(&format!("{exe}: taken{by} – {}, {} on a screen {}×{}, into {}", win::class(hwnd), at(rect), screen.w, screen.h, at(zone)));
        let area = rect.w as i64 * rect.h as i64;
        let new = Held {
            pid,
            exe: exe.to_string(),
            target,
            by_key,
            state: GameState::Held,
            since: Instant::now(),
            area,
            hidden: false,
            instead_of: None,
            fixes: vec![],
            refused: None,
            on_top_now: false,
            on_top_since: None,
            active: false,
            kept: false,
            above: None,
            put_back: 0,
            top_lost: 0,
            mouse_held: false,
        };
        self.held.insert(hwnd, new);
        if let std::collections::hash_map::Entry::Vacant(e) = self.moves.entry(pid) {
            let h = hook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, pid);
            if !h.is_null() {
                e.insert(h);
            }
        }
        self.put(hwnd);
    }

    /// Puts a held window into its zone, on the screen it is on.
    fn put(&mut self, hwnd: Hwnd) {
        let Some(h) = self.held.get_mut(&hwnd) else { return };
        if win::minimized(hwnd) {
            h.state = GameState::Minimized;
            return;
        }
        if win::hung(hwnd) {
            return; // the regular look puts it there as soon as it answers
        }
        let zone = h.target.zone.rect(win::screen_of(hwnd), &h.target.custom);
        let before = h.state;
        h.state = match win::place(hwnd, zone, h.target.borderless) {
            Ok(()) => GameState::Held,
            Err(win::Denied) => GameState::Denied,
        };
        if h.state == GameState::Denied && before != GameState::Denied {
            kit::app::log(&format!("{} runs with administrator rights – its window cannot be changed", h.exe));
        }
        self.on_top(hwnd, win::foreground());
        self.top_looks_from_now();
    }

    /// The window moved, or the regular look: back into the zone if the game undid it.
    fn check(&mut self, hwnd: Hwnd) {
        if !win::exists(hwnd) {
            self.gone(hwnd);
            return;
        }
        let Some(h) = self.held.get_mut(&hwnd) else { return };
        if h.state == GameState::Denied {
            return;
        }
        h.hidden &= !win::visible(hwnd);
        if win::minimized(hwnd) || h.hidden {
            h.state = GameState::Minimized;
            return;
        }
        let zone = h.target.zone.rect(win::screen_of(hwnd), &h.target.custom);
        if win::fits(hwnd, zone, h.target.borderless) {
            h.state = GameState::Held;
            if h.refused.is_some_and(|(last, _)| last.elapsed() > SETTLED) {
                h.refused = None;
            }
            return;
        }
        if win::hung(hwnd) {
            return; // it would only use up the tries
        }
        let now = Instant::now();
        if let Some((last, tries)) = h.refused {
            // Left alone, except for the later tries: one placing each, no fight.
            h.state = GameState::Refused;
            if RETRY.get(tries).is_some_and(|t| now.duration_since(last) >= *t) {
                h.refused = Some((now, tries + 1));
                h.put_back += 1;
                self.put(hwnd);
                if let Some(h) = self.held.get_mut(&hwnd)
                    && h.state == GameState::Held
                {
                    h.state = GameState::Refused; // until the next look finds it in its zone
                }
            }
            return;
        }
        h.fixes.retain(|t| now.duration_since(*t) < FIX_TIME);
        if h.fixes.len() >= FIXES {
            h.state = GameState::Refused;
            h.refused = Some((now, 0));
            let (screen, rect, (style, ex)) = (win::screen_of(hwnd), win::window_rect(hwnd).unwrap_or_default(), win::styles(hwnd));
            kit::app::log(&format!(
                "{} does not take the size {}×{}: it stays at {} on a screen {}×{} ({}, style {style:08x}/{ex:08x}), {} s after it was taken",
                h.exe,
                zone.w,
                zone.h,
                at(rect),
                screen.w,
                screen.h,
                win::class(hwnd),
                h.since.elapsed().as_secs()
            ));
            return;
        }
        h.fixes.push(now);
        h.put_back += 1;
        self.put(hwnd);
    }

    /// What the active window is to a held one.
    fn active(&self, hwnd: Hwnd, fg: Hwnd) -> Active {
        if win::is_active(hwnd, fg) {
            return Active::Game;
        }
        if fg == 0 {
            return Active::Beside;
        }
        if win::passing(fg) {
            return Active::Shell;
        }
        match win::window_rect(hwnd).and_then(|r| win::cover(fg, r)) {
            // Something "on top" itself that opens over everything – a screenshot tool, the Game Bar – closes again, too.
            // Another held game does not: it takes the place.
            Some(w) if w == win::root(fg) && win::topmost(w) && !self.held.contains_key(&w) => Active::Shell,
            Some(w) => Active::Over(w),
            None => Active::Beside,
        }
    }

    /// In front of the taskbar or not (`front`), `fg` being the active window. A program that takes "on top" away by
    /// itself (Citrix does) gets it again – at the latest with the regular look a second later.
    fn on_top(&mut self, hwnd: Hwnd, fg: Hwnd) {
        if !self.held.contains_key(&hwnd) {
            return;
        }
        let stay = self.settings.stay_in_front;
        let active = self.active(hwnd, fg);
        // The taskbar is fetched as a whole: every game on that screen makes room – except the one just clicked into.
        let fetched = self.fetched.as_ref().is_some_and(|f| if f.hwnd == hwnd { active != Active::Game } else { win::screen_of(f.hwnd) == win::screen_of(hwnd) });
        let h = self.held.get_mut(&hwnd).expect("just looked up");
        h.active = active == Active::Game;
        match active {
            Active::Shell if !win::passing(fg) => h.above = Some(win::root(fg)),
            // It is still there: a video or a program that stays "on top" – chosen over the game like any other window.
            Active::Beside if fg != 0 => {
                if let Some(w) = h.above.take()
                    && win::topmost(w)
                    && win::window_rect(hwnd).is_some_and(|r| win::cover(w, r) == Some(w))
                {
                    h.kept = false;
                }
            }
            Active::Game => h.above = None,
            _ => {}
        }
        // The window over it was just chosen – also if the window switcher took "on top" away a moment before.
        let covered = matches!(active, Active::Over(_)) && (h.on_top_now || (h.kept && h.target.on_top));
        let want = front(&mut h.kept, active, stay, fetched) && h.target.on_top && h.state != GameState::Denied && !h.hidden && !win::minimized(hwnd);
        let now = Instant::now();
        let top = win::topmost(hwnd);
        let settled = h.on_top_since.is_none_or(|t| now.duration_since(t) >= TOP_SETTLE);
        let changed = covered || want != h.on_top_now;
        if changed {
            h.on_top_since = Some(now);
        } else if want == top && !matches!(active, Active::Over(w) if !settled && win::in_front(hwnd, w)) {
            return; // as it should be
        } else if !want && settled {
            return; // "on top" by itself, or never touched
        }
        if win::hung(hwnd) {
            return; // the next look does it
        }
        h.top_lost += (want && !changed) as u32;
        h.on_top_now = want;
        match active {
            Active::Over(w) => win::put_behind(hwnd, w),
            _ => win::set_topmost(hwnd, want),
        }
        if changed {
            self.top_looks_from_now();
        }
    }

    /// `on_top` for every held window.
    fn tops(&mut self, fg: Hwnd) {
        for hwnd in self.held.keys().copied().collect::<Vec<_>>() {
            self.on_top(hwnd, fg);
        }
    }

    fn top_looks_from_now(&mut self) {
        let now = Instant::now();
        self.top_looks = TOP_LOOKS.iter().map(|t| now + *t).collect();
    }

    /// A game that is in front of the taskbar although it is not active – below it the mouse can fetch the taskbar.
    fn staying(&self) -> bool {
        self.settings.stay_in_front && (self.fetched.is_some() || self.held.values().any(|h| h.kept && h.on_top_now && !h.active))
    }

    /// "Stay in front": the game covers a part of the taskbar while one works beside it. The mouse at the bottom edge of
    /// the screen, below the game, brings the taskbar to the front – as Windows does with a taskbar that hides itself.
    /// Not while the game is active: there the edge belongs to the game.
    fn edge(&mut self) {
        self.last_edge = Instant::now();
        let fg = win::foreground();
        let Some((x, y)) = win::cursor() else { return };
        let was = self.fetched.as_ref().map(|f| f.hwnd);
        if let Some(f) = &mut self.fetched {
            let (screen, bar) = (win::screen_of(f.hwnd), win::taskbar_of(f.hwnd));
            let on_bar = x >= screen.x && x < screen.x + screen.w && y >= screen.y + screen.h - bar.max(2) && y < screen.y + screen.h;
            if on_bar || win::over_taskbar(x, y) || (fg != 0 && win::passing(fg)) {
                f.used = Instant::now();
            }
            if f.used.elapsed() > EDGE_STAY || win::is_active(f.hwnd, fg) || !self.held.contains_key(&f.hwnd) {
                self.fetched = None;
            }
        }
        if self.fetched.is_none() {
            let below = |hwnd: Hwnd, h: &Held| {
                h.kept && h.on_top_now && !win::is_active(hwnd, fg) && win::window_rect(hwnd).is_some_and(|r| at_edge(x, y, r, win::screen_of(hwnd)))
            };
            self.fetched = self.held.iter().find(|(w, h)| below(**w, h)).map(|(w, _)| Fetched { hwnd: *w, used: Instant::now() });
        }
        if was != self.fetched.as_ref().map(|f| f.hwnd) {
            self.tops(fg);
        }
    }

    fn give_back(&mut self, hwnd: Hwnd) {
        // Taken out first: the lock is not kept while the window's program works on it.
        let original = self.taken.lock().unwrap_or_else(|e| e.into_inner()).remove(&hwnd);
        if let Some(o) = original {
            win::give_back(hwnd, &o);
        }
        self.forget(hwnd);
    }

    /// The window is no longer held (gone, or given back).
    fn forget(&mut self, hwnd: Hwnd) {
        self.taken.lock().unwrap_or_else(|e| e.into_inner()).remove(&hwnd);
        let Some(h) = self.held.remove(&hwnd) else { return };
        let mouse = if h.mouse_held { ", mouse held" } else { "" };
        kit::app::log(&format!("{}: let go after {} min – put back {}×, \"on top\" set again {}×{mouse}", h.exe, h.since.elapsed().as_secs() / 60, h.put_back, h.top_lost));
        if !self.held.values().any(|o| o.pid == h.pid)
            && let Some(hook) = self.moves.remove(&h.pid)
        {
            unsafe { UnhookWinEvent(hook) };
        }
    }

    /// One event from Windows.
    pub fn event(&mut self, event: u32, hwnd: Hwnd) {
        match event {
            EVENT_OBJECT_SHOW => {
                if let Some(w) = win::window(hwnd) {
                    self.list_due.get_or_insert(Instant::now() + LIST_DELAY);
                    self.seen(&w);
                }
                if self.held.get(&hwnd).is_some_and(|h| h.hidden) {
                    self.check(hwnd); // hidden for a while, shown again
                }
            }
            EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
                if self.listed.contains(&hwnd) {
                    self.list_due.get_or_insert(Instant::now() + LIST_DELAY);
                }
                if event == EVENT_OBJECT_DESTROY {
                    self.gone(hwnd);
                } else if let Some(h) = self.held.get_mut(&hwnd)
                    && !win::visible(hwnd)
                {
                    h.hidden = true;
                    h.state = GameState::Minimized;
                    let pid = h.pid;
                    // Another window of the game is there already: that one from now on.
                    if let Some(w) = win::windows().into_iter().filter(|w| w.pid == pid).max_by_key(|w| w.area) {
                        self.seen(&w);
                    }
                }
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                if self.held.contains_key(&hwnd) {
                    self.check(hwnd);
                }
            }
            EVENT_SYSTEM_FOREGROUND => {
                self.tops(hwnd);
                self.top_looks_from_now();
                if let Some(h) = self.held.get_mut(&hwnd) {
                    // Switched to: a game that refused gets another try.
                    h.forgive();
                    self.check(hwnd);
                } else if let Some(w) = win::window(hwnd) {
                    self.seen(&w); // in case its showing was missed
                }
            }
            EVENT_SYSTEM_MINIMIZEEND => {
                if let Some(h) = self.held.get_mut(&hwnd) {
                    h.state = GameState::Held;
                    h.forgive();
                    self.check(hwnd);
                }
            }
            _ => {}
        }
    }

    /// A key was pressed (`KEYS`): the active window moves into the key's zone, or gets its frame back.
    /// Returns the zone for its entry, if the window has one – the worker saves it, as if chosen on the page.
    pub fn key_pressed(&mut self, id: i32) -> Option<(String, Zone)> {
        let (_, _, zone, _) = KEYS.into_iter().find(|k| k.0 == id)?;
        let w = win::window(win::root(win::foreground()))?;
        let exe = key(&w.exe);
        let has_entry = self.settings.games.iter().any(|g| key(&g.exe) == exe);
        let held = self.held.iter().find(|(_, h)| h.pid == w.pid).map(|(hwnd, _)| *hwnd);
        let Some(zone) = zone else {
            // Frame back.
            if let Some(hwnd) = held {
                self.give_back(hwnd);
                if has_entry {
                    self.released.insert(w.pid, (exe, win::process_start(w.pid)));
                }
            }
            if self.report.moved.as_ref().is_some_and(|m| key(&m.exe) == key(&w.exe)) {
                self.report.moved = None;
            }
            return None;
        };
        if has_entry {
            self.released.remove(&w.pid);
            return Some((w.exe, zone)); // the new settings put it there
        }
        let target = Target { zone, custom: Custom::default(), borderless: true, on_top: true, mouse: false };
        match held {
            Some(hwnd) => {
                let h = self.held.get_mut(&hwnd).expect("just found");
                h.target = target;
                h.forgive();
                self.put(hwnd);
            }
            None => self.hold(w.hwnd, w.pid, &exe, target, true),
        }
        self.report.moved = Some(Moved { exe: w.exe, title: w.title, zone });
        None
    }

    /// Something to look at regularly: a held game, or whether one given back still runs.
    fn looks(&self) -> bool {
        !self.held.is_empty() || !self.released.is_empty()
    }

    /// The time-driven part: the regular look at held games, the mouse.
    pub fn tick(&mut self) {
        let now = Instant::now();
        if self.looks() && now.duration_since(self.last_look) >= LOOK {
            self.last_look = now;
            for hwnd in self.held.keys().copied().collect::<Vec<_>>() {
                self.check(hwnd);
            }
            self.tops(win::foreground());
            // "Give the frame back" ends with the game – its next start is a new one.
            self.released.retain(|pid, (_, start)| start.is_some() && win::process_start(*pid) == *start);
        }
        if self.top_looks.iter().any(|t| *t <= now) {
            self.top_looks.retain(|t| *t > now);
            self.tops(win::foreground());
        }
        if self.staying() && now.duration_since(self.last_edge) >= EDGE_LOOK {
            self.edge();
        }
        self.mouse();
    }

    /// "Keep the mouse in the window": while the game is the active window the mouse cannot leave the game's window.
    /// Another window active (Alt+Tab, the Windows key, a program that comes to the front), the game minimised,
    /// given back or ended: free again (the Windows key too – the user's choice 2026-12-09). Windows lets go of a
    /// clip at times by itself; it is set again within `CLIP_LOOK`.
    fn mouse(&mut self) {
        self.mouse_with(win::foreground());
    }

    fn mouse_with(&mut self, fg: Hwnd) {
        self.last_clip = Instant::now();
        let holds = |hwnd: Hwnd, h: &Held| h.target.mouse && !win::minimized(hwnd);
        let want = self.held.iter().find(|(w, h)| holds(**w, h) && win::is_active(**w, fg)).map(|(w, _)| *w);
        match want.and_then(|w| win::client_rect(w).map(|r| (w, r))) {
            Some((hwnd, r)) => {
                if win::clip() != Some(r) {
                    win::set_clip(Some(r));
                }
                // A game that lets go of the clip every frame is held by the hook (`win::fence`).
                if self.clip != Some((hwnd, r)) {
                    win::fence(Some((r, hwnd)));
                }
                if let Some(h) = self.held.get_mut(&hwnd) {
                    h.mouse_held = true;
                }
                self.clip = Some((hwnd, r));
            }
            None => self.free_mouse(),
        }
    }

    /// Lets the mouse go – only if it is still held where this program put it.
    fn free_mouse(&mut self) {
        if let Some((_, r)) = self.clip.take() {
            win::fence(None);
            if win::clip() == Some(r) {
                win::set_clip(None);
            }
        }
    }

    /// How long the loop may sleep until `tick` has something to do (`None`: until Windows reports something).
    pub fn sleep_time(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut until: Vec<Instant> = self.list_due.into_iter().collect();
        if self.looks() {
            until.push(self.last_look + LOOK);
        }
        if !self.held.is_empty() {
            until.extend(&self.top_looks);
        }
        if self.staying() {
            until.push(self.last_edge + EDGE_LOOK);
        }
        if self.clip.is_some() {
            until.push(self.last_clip + CLIP_LOOK);
        }
        until.into_iter().min().map(|t| t.saturating_duration_since(now))
    }

    /// The list "Add a game", if it is due: windows of programs without an entry, one per program.
    pub fn list(&mut self) -> Option<Vec<win::Window>> {
        if self.list_due.is_none_or(|t| t > Instant::now()) {
            return None;
        }
        self.list_due = None;
        let all = win::windows();
        self.listed = all.iter().map(|w| w.hwnd).collect();
        Some(addable(all, &self.settings))
    }

    /// The state of every entry.
    pub fn report(&self) -> Report {
        let mut r = self.report.clone();
        for g in &self.settings.games {
            let exe = key(&g.exe);
            let state = if let Some(h) = self.held.values().find(|h| h.exe == exe && !h.by_key) {
                h.state
            } else if self.released.values().any(|(e, _)| *e == exe) {
                GameState::Released
            } else {
                GameState::NotRunning
            };
            r.games.insert(exe, state);
        }
        r
    }
}

/// "2560×1440 at 0,0" – for the log.
fn at(r: Rect) -> String {
    format!("{}×{} at {},{}", r.w, r.h, r.x, r.y)
}

/// Is the mouse at the bottom edge of the screen, below a window that reaches down to it?
fn at_edge(x: i32, y: i32, window: Rect, screen: Rect) -> bool {
    let bottom = screen.y + screen.h;
    window.y + window.h >= bottom && x >= window.x && x < window.x + window.w && y >= bottom - 2 && y < bottom
}

/// Windows of programs that have no entry yet – one per program, its biggest window.
pub fn addable(all: Vec<win::Window>, settings: &Settings) -> Vec<win::Window> {
    let mut out: Vec<win::Window> = vec![];
    for w in all.into_iter().filter(|w| !w.title.trim().is_empty()) {
        if settings.games.iter().any(|g| key(&g.exe) == key(&w.exe)) {
            continue;
        }
        match out.iter_mut().find(|o| key(&o.exe) == key(&w.exe)) {
            Some(o) if o.area < w.area => *o = w,
            Some(_) => {}
            None => out.push(w),
        }
    }
    out
}

/// The worker's thread (kit::app::run). It runs a Windows message loop, because Windows delivers the window
/// events and the keys as messages to the thread that asked for them.
pub fn work(rt: Runtime<Zones>) {
    let tid = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    // The thread's message queue exists from its first look into it – before anybody posts to it.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    // The kit has news on a changed setting, a button, Start and Stop; this thread passes it on to the message
    // loop. `news`, not `rt.sleep`: a second thread in `sleep` would let Quit end the program before `w.stop()`
    // gave the mouse and the windows back.
    {
        let mut news = rt.news();
        std::thread::spawn(move || {
            loop {
                if news.wait(Duration::from_secs(3600)) {
                    unsafe { PostThreadMessageW(tid, WM_WAKE, 0, 0) };
                }
            }
        });
    }
    let taken = rt.with(|p, _| p.taken.clone());
    loop {
        rt.wait_running();
        let settings = rt.with(|p, s| {
            p.running = true;
            p.orders.clear();
            s.clone()
        });
        let mut w = Watcher::new(settings, taken.clone());
        w.start();
        publish(&rt, &mut w, true);
        while rt.running() {
            let (mut woken, keys) = round(&mut w, None);
            for id in keys {
                if let Some((exe, zone)) = w.key_pressed(id) {
                    // Like choosing the zone on the page: saved, and the settings put the window there.
                    rt.update(|s| {
                        if let Some(g) = s.games.iter_mut().find(|g| key(&g.exe) == key(&exe)) {
                            g.zone = zone;
                            g.enabled = true;
                        }
                    });
                    woken = true;
                }
            }
            if woken {
                let (settings, orders) = rt.with(|p, s| (s.clone(), std::mem::take(&mut p.orders)));
                w.orders(orders);
                w.settings(settings);
            }
            w.tick();
            publish(&rt, &mut w, false);
        }
        w.stop();
        rt.with(|p, _| {
            p.running = false;
            p.report = Report::default();
        });
        rt.changed();
    }
}

/// One round of the message loop: waits until Windows reports something, the thread is woken or `tick` has work
/// (at most `limit`), then works through the window events. Returns whether the thread was woken and the keys
/// pressed.
fn round(w: &mut Watcher, limit: Option<Duration>) -> (bool, Vec<i32>) {
    let sleep = match (w.sleep_time(), limit) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let timeout = sleep.map_or(windows_sys::Win32::System::Threading::INFINITE, |d| d.as_millis().min(u32::MAX as u128 - 1) as u32);
    // Windows also delivers events while this thread waits for a game to answer: those are here already.
    let timeout = if EVENTS.with(|e| e.borrow().is_empty()) { timeout } else { 0 };
    unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    let (mut woken, mut keys) = (false, vec![]);
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // The window events are delivered while the queue is looked into: their callback runs inside PeekMessage.
    while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        match msg.message {
            WM_HOTKEY => keys.push(msg.wParam as i32),
            WM_WAKE => woken = true,
            _ => unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
    }
    for (event, hwnd) in EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut())) {
        w.event(event, hwnd);
    }
    (woken, keys)
}

/// Hands what changed to the program – status, page and tray are sent only if they really differ.
fn publish(rt: &Runtime<Zones>, w: &mut Watcher, first: bool) {
    let report = w.report();
    let list = w.list();
    let (screen, taskbar) = (win::main_screen(), win::main_taskbar());
    // Games that were not running a moment ago: "Last played" is now.
    let started: Vec<String> = rt.with(|p, _| {
        report.games.iter().filter(|(exe, state)| **state != GameState::NotRunning && p.report.games.get(*exe).is_none_or(|old| *old == GameState::NotRunning)).map(|(exe, _)| exe.clone()).collect()
    });
    if !started.is_empty() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        rt.update(|s| {
            for g in s.games.iter_mut().filter(|g| started.contains(&key(&g.exe))) {
                g.last = now;
            }
        });
    }
    let changed = rt.with(|p, _| {
        let mut changed = first || p.report != report || p.screen != screen || p.taskbar != taskbar;
        p.report = report;
        p.screen = screen;
        p.taskbar = taskbar;
        if let Some(list) = list {
            changed |= p.windows != list;
            p.windows = list;
        }
        changed
    });
    if changed {
        rt.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tests::soon;

    fn window(exe: &str, title: &str, area: i64) -> win::Window {
        win::Window { hwnd: area as Hwnd, pid: 1, exe: exe.into(), title: title.into(), area }
    }

    #[test]
    fn the_list_offers_each_program_once() {
        let settings = Settings { games: vec![Game { exe: "Rayman Legends.exe".into(), ..Game::default() }], ..Settings::default() };
        let list = addable(
            vec![window("rayman legends.EXE", "Rayman", 9), window("game.exe", "Launcher", 4), window("game.exe", "Game", 8), window("game.exe", "", 99), window("other.exe", "Other", 1)],
            &settings,
        );
        let names: Vec<&str> = list.iter().map(|w| w.title.as_str()).collect();
        assert_eq!(names, ["Game", "Other"], "no entry twice, the biggest window, none without a title");
    }

    /// The whole chain with Windows' real events, against a window of another process (this test binary started
    /// a second time): it appears and is taken at once; the "game" brings its frame back and loses it
    /// again; another zone moves it at once; Stop gives everything back. The window is fully transparent, lets every
    /// click through and is never activated – nothing to see but a taskbar button for a few seconds. Not part of a
    /// normal `cargo test` (it needs the desktop): `cargo test -- --ignored --test-threads=1`.
    #[test]
    #[ignore]
    fn a_game_window_of_another_process() {
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy().to_string();
        let settings = Settings { games: vec![Game { name: "Test".into(), exe: name.clone(), zone: Zone::Right, ..Game::default() }], ..Settings::default() };
        let taken: Taken = Arc::default();
        let mut w = Watcher::new(settings, taken.clone());
        w.start();
        let mut child = win::tests::quiet(&exe).args(["--ignored", "--exact", "watcher::tests::test_window", "--test-threads=1"]).env(CHILD, "1").spawn().unwrap();
        let run = |w: &mut Watcher, time: Duration, until: &dyn Fn(&Watcher) -> bool| {
            let end = Instant::now() + time;
            while Instant::now() < end && !until(w) {
                round(w, Some(Duration::from_millis(50)));
                w.tick();
            }
        };
        let game = name.to_lowercase();
        let state = move |w: &Watcher| w.report().games.get(&game).copied();
        run(&mut w, Duration::from_secs(10), &|w| state(w) == Some(GameState::Held));
        assert_eq!(state(&w), Some(GameState::Held), "taken as soon as it is seen");
        let (&hwnd, held) = w.held.iter().next().unwrap();
        assert_eq!(held.pid, child.id());
        let zone = Zone::Right.rect(win::screen_of(hwnd), &Custom::default());
        assert!(win::fits(hwnd, zone, true), "borderless in the right zone");

        // The game brings its frame back: within the regular look it is gone again.
        let style = unsafe { GetWindowLongPtrW(hwnd as _, GWL_STYLE) };
        unsafe { SetWindowLongPtrW(hwnd as _, GWL_STYLE, style | (WS_CAPTION | WS_THICKFRAME) as isize) };
        assert!(!win::fits(hwnd, zone, true));
        run(&mut w, Duration::from_secs(3), &|_| win::fits(hwnd, zone, true));
        assert!(win::fits(hwnd, zone, true), "the frame was taken again");

        // The game moves itself: back at once (the location event).
        unsafe { SetWindowPos(hwnd as _, std::ptr::null_mut(), 10, 10, 640, 480, SWP_NOZORDER | SWP_NOACTIVATE) };
        run(&mut w, Duration::from_millis(900), &|_| win::fits(hwnd, zone, true));
        assert!(win::fits(hwnd, zone, true), "moved back before the regular look");

        // Another zone on the page: moved at once.
        let mut s = w.settings.clone();
        s.games[0].zone = Zone::Left;
        w.settings(s);
        assert!(win::fits(hwnd, Zone::Left.rect(win::screen_of(hwnd), &Custom::default()), true));

        w.stop();
        let style = unsafe { GetWindowLongPtrW(hwnd as _, GWL_STYLE) };
        assert_ne!(style & WS_CAPTION as isize, 0, "Stop gives the frame back");
        let mut r: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(hwnd as _, &mut r) };
        assert_eq!((r.left, r.top, r.right - r.left, r.bottom - r.top), (200, 200, 900, 600), "and its old place");
        assert!(taken.lock().unwrap().is_empty());
        let _ = child.kill();
        let _ = child.wait();
    }

    const CHILD: &str = "SCREEN_ZONES_TEST_WINDOW";

    /// A "game" of a second process with a bad habit (`test_window`), watched until `until` holds or `time` is over.
    struct Bad {
        w: Watcher,
        child: std::process::Child,
        exe: String,
    }

    impl Bad {
        fn start(habit: &str) -> Bad {
            use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            let exe = std::env::current_exe().unwrap();
            let name = exe.file_name().unwrap().to_string_lossy().to_string();
            let game = Game { name: "Test".into(), exe: name.clone(), zone: Zone::Right, ..Game::default() };
            let mut w = Watcher::new(Settings { games: vec![game], ..Settings::default() }, Taken::default());
            w.start();
            let child = win::tests::quiet(&exe).args(["--ignored", "--exact", "watcher::tests::test_window", "--test-threads=1"]).env(CHILD, habit).spawn().unwrap();
            Bad { w, child, exe: name.to_lowercase() }
        }

        fn run(&mut self, secs: f32, until: impl Fn(&Bad) -> bool) -> bool {
            let end = Instant::now() + Duration::from_secs_f32(secs);
            while Instant::now() < end {
                if until(self) {
                    return true;
                }
                round(&mut self.w, Some(Duration::from_millis(50)));
                self.w.tick();
            }
            until(self)
        }

        fn state(&self) -> GameState {
            self.w.report().games[&self.exe]
        }

        fn title(&self) -> String {
            self.w.held.keys().next().map_or(String::new(), |w| win::title(*w))
        }

        fn in_zone(&self) -> bool {
            self.w.held.iter().any(|(w, h)| win::fits(*w, h.target.zone.rect(win::screen_of(*w), &h.target.custom), true))
        }
    }

    impl Drop for Bad {
        fn drop(&mut self) {
            self.w.stop();
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The splash screen comes first and is still there when the real window opens; it is not the game.
    #[test]
    #[ignore]
    fn the_game_after_its_splash_screen() {
        let mut b = Bad::start("splash");
        assert!(b.run(5.0, |b| b.title() == "splash"), "the first window is taken");
        assert!(b.run(3.0, |b| b.title() == "game" && b.in_zone()), "then the real one, though the first is still open");
        assert_eq!(b.w.held.len(), 1);
    }

    /// The first window is only hidden (not much smaller than the real one, so only that tells).
    #[test]
    #[ignore]
    fn the_game_after_a_hidden_window() {
        let mut b = Bad::start("hide");
        assert!(b.run(5.0, |b| b.title() == "first"));
        assert!(b.run(4.0, |b| b.title() == "game" && b.in_zone()));
        // Closed while the program goes on: "Give the frame back" ends with the program, not with the window.
        let exe = b.exe.clone();
        b.w.orders(vec![Order::Release(exe)]);
        assert_eq!(b.state(), GameState::Released);
        b.run(1.5, |_| false);
        assert_eq!(b.state(), GameState::Released, "it still runs");
        b.child.kill().unwrap();
        b.child.wait().unwrap();
        assert!(b.run(3.0, |b| b.state() == GameState::NotRunning), "ended: nothing to put back any more");
    }

    /// The game hides its window for a while and has another one: that one is taken only until the first is back.
    #[test]
    #[ignore]
    fn the_game_comes_back_after_hiding() {
        let mut b = Bad::start("return");
        assert!(b.run(5.0, |b| b.title() == "first"));
        assert!(b.run(4.0, |b| b.title() == "game"));
        assert!(b.run(4.0, |b| b.title() == "first" && b.in_zone()));
    }

    /// The game does not answer for a while: nothing waits for it, and what it was before is not forgotten.
    #[test]
    #[ignore]
    fn a_game_that_freezes() {
        let mut b = Bad::start("freeze");
        assert!(b.run(5.0, |b| b.in_zone()));
        let hwnd = *b.w.held.keys().next().unwrap();
        assert!(b.run(5.0, |_| win::hung(hwnd)), "frozen – noticed long before Windows says so");
        let exe = b.exe.clone();
        let start = Instant::now();
        b.w.orders(vec![Order::Release(exe.clone())]);
        assert!(start.elapsed() < Duration::from_millis(1600), "{:?}", start.elapsed());
        // Wanted back while it still hangs: it is frameless at this moment, but that is not how it was.
        b.w.orders(vec![Order::Retake(exe)]);
        assert_eq!(b.w.held.len(), 1);
        assert!(b.run(6.0, |b| !win::hung(hwnd) && b.in_zone()), "it answers again");
        b.run(1.2, |_| false);
        assert!(b.in_zone());
        b.w.stop();
        assert_ne!(win::styles(hwnd).0 & WS_CAPTION, 0, "its frame");
        assert_eq!(win::window_rect(hwnd), Some(Rect::new(200, 200, 900, 600)), "and its place");
    }

    /// Refuses the size while it loads: given up after the quick tries, put into its zone by a later one.
    #[test]
    #[ignore]
    fn a_game_that_refuses_while_loading() {
        let mut b = Bad::start("refuse");
        assert!(b.run(5.0, |b| b.state() == GameState::Refused), "given up for now");
        assert!(b.run(9.0, |b| b.state() == GameState::Held && b.in_zone()), "a later try works");
    }

    /// Refuses for good: two more tries, then it is left alone – no fight every few seconds.
    #[test]
    #[ignore]
    fn a_game_that_never_takes_the_size() {
        let mut b = Bad::start("never");
        assert!(b.run(5.0, |b| b.state() == GameState::Refused));
        let quick = b.w.held.values().next().unwrap().put_back;
        assert_eq!(quick, FIXES as u32);
        // As if the waiting time of both later tries were over, again and again.
        for _ in 0..5 {
            for h in b.w.held.values_mut() {
                h.refused = h.refused.map(|(last, tries)| (last - Duration::from_secs(16), tries));
            }
            b.run(1.3, |_| false);
        }
        assert_eq!(b.w.held.values().next().unwrap().put_back, quick + RETRY.len() as u32);
        assert_eq!(b.state(), GameState::Refused);
    }

    /// "Stay in front" with hidden windows of this test: `tops` is told which window is active, nothing is activated.
    #[test]
    fn a_game_stays_in_front_while_one_works_beside_it() {
        let mut w = Watcher::new(Settings { stay_in_front: true, ..Settings::default() }, Taken::default());
        let (game, other) = (win::tests::hidden_window(), win::tests::clear_window(0));
        w.hold(game, 7, "game.exe", Target { zone: Zone::LeftHalf, custom: Custom::default(), borderless: true, on_top: true, mouse: false }, false);
        let g = win::window_rect(game).unwrap();
        let place = |x: i32| win::tests::move_to(other, x, g.y + 100);
        // `active` is the active window: right away or with one of the next looks, `game` is in front or not.
        let looks = |w: &mut Watcher, active: Hwnd, top: bool| soon(|| w.tops(active), || win::topmost(game) == top);
        place(g.x + g.w + 50);
        assert!(looks(&mut w, other, false), "never active so far: it does not jump to the front");
        assert!(looks(&mut w, game, true) && !w.staying(), "active: in front as ever, no look at the mouse");
        assert!(looks(&mut w, other, true) && w.staying(), "a window beside it is active");
        assert!(looks(&mut w, 0, true), "Windows is just switching");
        // The taskbar fetched with the mouse, and let go again.
        w.fetched = Some(Fetched { hwnd: game, used: Instant::now() });
        assert!(looks(&mut w, other, false) && w.staying());
        w.fetched = None;
        assert!(looks(&mut w, other, true));
        // A window over the game: that one is in front, and stays so when one goes on beside the game.
        place(g.x + 100);
        win::tests::raise(other);
        assert!(soon(|| w.tops(other), || !win::topmost(game) && win::in_front(other, game)));
        place(g.x + g.w + 50);
        assert!(looks(&mut w, other, false) && !w.held[&game].kept, "until the game is active again");
        // The switcher took "on top" away first, then a window over the game is chosen: not covered by the game.
        assert!(looks(&mut w, game, true));
        place(g.x + 100);
        win::tests::raise(other);
        win::set_topmost(game, false);
        w.held.get_mut(&game).unwrap().on_top_now = false;
        assert!(soon(|| w.tops(other), || !win::topmost(game) && win::in_front(other, game)));
        // Windows loses the order right after: the next look puts it right.
        win::set_topmost(game, true);
        assert!(soon(|| w.tops(other), || !win::topmost(game) && win::in_front(other, game)));
        // Something "on top" itself opens over it (a screenshot tool): only for a moment.
        assert!(looks(&mut w, game, true));
        assert!(soon(|| win::set_topmost(other, true), || win::topmost(other)));
        assert!(looks(&mut w, other, false) && w.held[&game].kept);
        assert!(soon(|| win::set_topmost(other, false), || !win::topmost(other)));
        place(g.x + g.w + 50);
        assert!(looks(&mut w, other, true));
        // The menu of a tray icon: its program makes a hidden window the active one, wherever that lies.
        let tray = win::tests::hidden_window();
        win::tests::move_to(tray, g.x, g.y);
        assert!(looks(&mut w, tray, false) && w.held[&game].kept);
        assert!(looks(&mut w, other, true), "and in front again after it");
        // A dialog beside the game, its program over the game: chosen over the game all the same.
        let dialog = win::tests::clear_window(other);
        win::tests::move_to(dialog, g.x + g.w + 50, g.y);
        place(g.x + 100);
        assert!(soon(|| w.tops(dialog), || !win::topmost(game) && win::in_front(other, game)));
        // A window that stays "on top" over the game: the game does not cover it when one goes on beside.
        place(g.x + g.w + 50);
        assert!(looks(&mut w, game, true));
        let video = win::tests::clear_window(0);
        win::tests::move_to(video, g.x + 100, g.y);
        assert!(soon(|| win::set_topmost(video, true), || win::topmost(video)));
        assert!(looks(&mut w, video, false) && w.held[&game].kept);
        assert!(looks(&mut w, other, false) && !w.held[&game].kept);
        win::set_topmost(video, false);
        // Two held games beside each other: the taskbar is fetched as a whole.
        let citrix = win::tests::clear_window(0);
        w.hold(citrix, 8, "citrix.exe", Target { zone: Zone::RightHalf, custom: Custom::default(), borderless: true, on_top: true, mouse: false }, false);
        assert!(looks(&mut w, game, true));
        assert!(soon(|| w.tops(citrix), || win::topmost(game) && win::topmost(citrix)), "both in front");
        w.fetched = Some(Fetched { hwnd: game, used: Instant::now() });
        assert!(soon(|| w.tops(citrix), || !win::topmost(game) && !win::topmost(citrix)));
        assert!(looks(&mut w, game, true), "clicked into: back at once");
        w.fetched = None;
        assert!(soon(|| w.tops(citrix), || win::topmost(game) && win::topmost(citrix)));
        // Switched off: as before, only while it is active.
        w.settings.stay_in_front = false;
        assert!(looks(&mut w, other, false) && !w.staying());
        w.stop();
        for w in [game, tray, dialog, video, citrix, other] {
            unsafe { DestroyWindow(w as _) };
        }
    }

    /// What Screen Zones did not change it leaves alone: a program's own "on top" with the switch off, and the order of a
    /// game that opens in front of the active window without becoming active.
    #[test]
    fn the_order_of_others_is_left_alone() {
        let target = |on_top| Target { zone: Zone::LeftHalf, custom: Custom::default(), borderless: true, on_top, mouse: false };
        let (game, launcher) = (win::tests::hidden_window(), win::tests::clear_window(0));
        let mut w = Watcher::new(Settings { stay_in_front: true, ..Settings::default() }, Taken::default());
        assert!(soon(|| win::tests::raise(game), || win::in_front(game, launcher)));
        w.hold(game, 7, "game.exe", target(true), false);
        let g = win::window_rect(game).unwrap();
        win::tests::move_to(launcher, g.x + 100, g.y + 100);
        for _ in 0..5 {
            w.tops(launcher);
        }
        assert!(win::in_front(game, launcher), "not pushed behind the launcher");
        w.stop();
        // Its own "on top", the switch off.
        assert!(soon(|| win::set_topmost(game, true), || win::topmost(game)));
        w.hold(game, 7, "game.exe", target(false), false);
        for active in [launcher, game, launcher, 0] {
            w.tops(active);
            assert!(win::topmost(game));
        }
        w.stop();
        unsafe {
            DestroyWindow(game as _);
            DestroyWindow(launcher as _);
        }
    }

    #[test]
    fn who_is_in_front() {
        let mut kept = false;
        assert!(!front(&mut kept, Active::Beside, true, false), "never active");
        assert!(front(&mut kept, Active::Game, false, false) && kept);
        assert!(front(&mut kept, Active::Beside, true, false) && !front(&mut kept, Active::Beside, false, false));
        assert!(!front(&mut kept, Active::Beside, true, true), "the taskbar is fetched");
        assert!(!front(&mut kept, Active::Shell, true, false) && kept, "the Start menu, for a moment");
        assert!(!front(&mut kept, Active::Over(1), true, false) && !kept);
        assert!(!front(&mut kept, Active::Game, true, true) && kept, "fetched below the game beside it");
    }

    #[test]
    fn the_edge_below_the_game() {
        let (screen, left) = (Rect::new(0, 0, 5120, 1440), Rect::new(0, 0, 2560, 1440));
        assert!(at_edge(100, 1439, left, screen) && at_edge(2559, 1438, left, screen));
        assert!(!at_edge(100, 1437, left, screen), "a little above");
        assert!(!at_edge(2560, 1439, left, screen), "beside the game the taskbar is free anyway");
        assert!(!at_edge(100, 1439, Rect::new(0, 0, 2560, 1300), screen), "does not reach down to it");
        // A second screen left of the main one.
        let (screen, game) = (Rect::new(-1920, 100, 1920, 1080), Rect::new(-1920, 100, 960, 1080));
        assert!(at_edge(-1900, 1179, game, screen) && !at_edge(100, 1179, game, screen));
    }

    /// Moved with a key, then kept as a game: the window follows its new entry.
    #[test]
    fn a_window_moved_by_key_joins_its_entry() {
        let mut w = Watcher::new(Settings::default(), Taken::default());
        let hwnd = win::tests::hidden_window();
        w.hold(hwnd, 7, "game.exe", Target { zone: Zone::Left, custom: Custom::default(), borderless: true, on_top: false, mouse: false }, true);
        w.settings(Settings::default());
        assert_eq!(w.held.len(), 1, "without an entry it stays as it is");
        let game = Game { exe: "Game.exe".into(), zone: Zone::Right, on_top: false, ..Game::default() };
        w.settings(Settings { games: vec![game.clone()], ..Settings::default() });
        assert_eq!(w.report().games.get("game.exe"), Some(&GameState::Held));
        assert!(win::fits(hwnd, Zone::Right.rect(win::screen_of(hwnd), &Custom::default()), true));
        w.settings(Settings { games: vec![Game { enabled: false, ..game }], ..Settings::default() });
        assert!(w.held.is_empty(), "switched off: given back");
        unsafe { DestroyWindow(hwnd as _) };
    }

    /// The "game" of the test above – does nothing unless started by it.
    #[test]
    #[ignore]
    fn test_window() {
        use windows_sys::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, WHITE_BRUSH};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        let Ok(habit) = std::env::var(CHILD) else { return };
        /// "refuse" and "never": every size but its own is undone at once ("refuse" only while loading).
        unsafe extern "system" fn stubborn(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wp: usize, lp: isize) -> isize {
            static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let loading = START.get_or_init(Instant::now).elapsed() < Duration::from_secs(4) || std::env::var(CHILD).is_ok_and(|h| h == "never");
            unsafe {
                if msg == WM_TIMER && loading {
                    let mut r: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
                    GetWindowRect(hwnd, &mut r);
                    if r.right - r.left != 900 {
                        SetWindowPos(hwnd, std::ptr::null_mut(), 200, 200, 900, 600, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let class: Vec<u16> = "ScreenZonesTestGame\0".encode_utf16().collect();
            let wc = WNDCLASSW { lpfnWndProc: Some(stubborn), hInstance: GetModuleHandleW(std::ptr::null()), lpszClassName: class.as_ptr(), hbrBackground: GetStockObject(WHITE_BRUSH) as HBRUSH, ..std::mem::zeroed() };
            RegisterClassW(&wc);
            // Layered and fully transparent: invisible, and every click goes through to what lies below.
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            let open = |title: &str, w: i32, h: i32| {
                let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
                let hwnd = CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, 200, 200, w, h, std::ptr::null_mut(), std::ptr::null_mut(), wc.hInstance, std::ptr::null());
                SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                hwnd
            };
            let first = match habit.as_str() {
                "splash" => open("splash", 400, 300),
                "hide" | "return" => open("first", 900, 600),
                _ => open("Screen Zones test game", 900, 600),
            };
            if matches!(habit.as_str(), "refuse" | "never") {
                SetTimer(first, 1, 20, None);
            }
            let start = Instant::now();
            let end = start + Duration::from_secs(20);
            let (mut second, mut hidden) = (false, false);
            let mut msg: MSG = std::mem::zeroed();
            while Instant::now() < end {
                if !second && matches!(habit.as_str(), "splash" | "hide" | "return") && start.elapsed() > Duration::from_millis(1000) {
                    second = true;
                    open("game", 900, 600);
                }
                if habit == "freeze" && !second && start.elapsed() > Duration::from_millis(2500) {
                    second = true;
                    std::thread::sleep(Duration::from_millis(4500));
                }
                if habit == "return" && hidden && start.elapsed() > Duration::from_millis(3200) && IsWindowVisible(first) == 0 {
                    ShowWindow(first, SW_SHOWNOACTIVATE);
                }
                if !hidden && matches!(habit.as_str(), "hide" | "return") && start.elapsed() > Duration::from_millis(1800) {
                    hidden = true;
                    ShowWindow(first, SW_HIDE);
                }
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// What is taken on this PC: every combination switched on once, its keys registered and given back again.
    /// Global keys, if only for a moment – so not part of a normal `cargo test`: `cargo test -- --ignored
    /// keys_on_this_pc --nocapture`.
    #[test]
    #[ignore]
    fn keys_on_this_pc() {
        kit::texts!();
        kit::i18n::set_language("en");
        let mut w = Watcher::new(Settings::default(), Taken::default());
        for set in KeySet::ALL {
            w.keys(Some(set));
            println!("{}: taken arrows {:?}, taken sets {:?}", set.name(), w.report.taken_keys, w.report.taken_sets);
            assert_eq!(w.report.taken_sets.contains(&set), !w.report.taken_keys.is_empty(), "the own set as registered");
        }
        w.keys(None);
        assert!(w.report.taken_keys.is_empty() && w.report.taken_sets.is_empty());
    }

    /// The mouse held for the active game and let go for another window – with a hidden window of this test that
    /// covers the whole screen, so the real mouse is not stopped anywhere.
    #[test]
    fn the_mouse_is_held_while_the_game_is_active() {
        let mut w = Watcher::new(Settings::default(), Taken::default());
        let (game, other) = (win::tests::hidden_window(), win::tests::hidden_window());
        w.hold(game, 7, "game.exe", Target { zone: Zone::Full, custom: Custom::default(), borderless: true, on_top: false, mouse: true }, false);
        let inside = win::client_rect(game).unwrap();
        assert_eq!(inside, Zone::Full.rect(win::screen_of(game), &Custom::default()));
        w.mouse_with(game);
        assert_eq!(w.clip, Some((game, inside)));
        assert_eq!(win::clip(), Some(inside));
        assert!(w.sleep_time().is_some_and(|d| d <= CLIP_LOOK), "looked at again soon");
        w.mouse_with(other);
        assert_eq!(w.clip, None, "another window active: free");
        // Switched off for the game: not held.
        w.held.get_mut(&game).unwrap().target.mouse = false;
        w.mouse_with(game);
        assert_eq!(w.clip, None);
        w.held.get_mut(&game).unwrap().target.mouse = true;
        w.mouse_with(game);
        w.stop();
        assert_eq!(w.clip, None, "Stop lets it go");
        unsafe {
            DestroyWindow(game as _);
            DestroyWindow(other as _);
        }
    }

    /// The watcher with a real (hidden) window of this test process: a key on a window without entry, then the
    /// window given back – and on `stop` nothing stays taken.
    #[test]
    fn report_and_give_back() {
        let taken: Taken = Arc::default();
        let settings = Settings { games: vec![Game { exe: "Game.exe".into(), ..Game::default() }, Game { exe: "Off.exe".into(), enabled: false, ..Game::default() }], ..Settings::default() };
        let mut w = Watcher::new(settings, taken.clone());
        let r = w.report();
        assert_eq!(r.games.get("game.exe"), Some(&GameState::NotRunning));
        assert_eq!(r.games.get("off.exe"), Some(&GameState::NotRunning));

        let hwnd = win::tests::hidden_window();
        w.hold(hwnd, 7, "game.exe", Target { zone: Zone::Center, custom: Custom::default(), borderless: true, on_top: false, mouse: false }, false);
        assert!(taken.lock().unwrap().contains_key(&hwnd));
        assert_eq!(w.report().games.get("game.exe"), Some(&GameState::Held));
        assert!(w.sleep_time().is_some_and(|d| d <= LOOK), "a held game is looked at regularly");

        // Removing the entry gives the window back.
        w.settings(Settings::default());
        assert!(taken.lock().unwrap().is_empty() && w.held.is_empty());

        // Release, then the zone chosen anew: wanted back.
        let game = Game { exe: "Game.exe".into(), ..Game::default() };
        w.settings(Settings { games: vec![game.clone()], ..Settings::default() });
        w.released.insert(7, ("game.exe".into(), None));
        assert_eq!(w.report().games.get("game.exe"), Some(&GameState::Released));
        w.settings(Settings { games: vec![Game { zone: Zone::Left, ..game }], ..Settings::default() });
        assert!(w.released.is_empty());

        w.hold(hwnd, 7, "game.exe", Target { zone: Zone::Left, custom: Custom::default(), borderless: true, on_top: false, mouse: false }, false);
        w.stop();
        assert!(taken.lock().unwrap().is_empty() && w.held.is_empty());
        let style = unsafe { GetWindowLongPtrW(hwnd as _, GWL_STYLE) } as u32;
        assert_ne!(style & WS_CAPTION, 0, "the frame is back");
        unsafe { DestroyWindow(hwnd as _) };
    }
}

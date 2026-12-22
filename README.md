# Screen Zones

Puts games and programs borderless into a fixed area of the screen and keeps them there – a program of the
[Windows Toolbox](https://github.com/Windows-Toolbox/Toolbox).

> **Downloaded from the releases?** The `.exe` is not signed (signing costs money). Windows SmartScreen may warn
> once at the first start: *More info → Run anyway*.

One wide screen gets back areas that behave like screens of their own. A game is entered once; from then on it
lands in its zone by itself at every start – without a frame, with the desktop next to it visible and usable. On a
5120×1440 screen, for example, a game runs at 2560×1440 on the left, in the middle or on the right.

Why do all this? Because on my ultrawide with one displayPort instead of two I couldnt get all games/programs to 
only use the left half, while borderless, keeping the mouse locked in and staying on top of the taskbar.
So I figured I could just do it properly myself.

## Using it

Add the folder in the Toolbox (**Add program…**), press **Start**, and switch on **Start with Windows** if it should
always run. Everything else is on the program's page there:

- **At the top**: four tiles – what is held right now (and where), how many entries, the game played last ("2 days
  ago"), the keys – and **your main screen to scale**: the places your entries use, the game held right now framed
  in blue, the taskbar, and dashed the place of the entry under the mouse or chosen in the list. The picture only
  shows; the zone is chosen with the zone buttons.
- **The list of games**: built for many entries. One row per game; a click opens its settings under it. Two
  switches above it combine: **Groups** (Running / Needs attention / All others / Switched off, each folding) and
  **Detail** (the games on the left, the chosen one's settings on the right). A filter field (Ctrl+F) searches
  name, program and zone; chips narrow it to one group; the sort is "Active first" (running and troubled games on
  top), "Last played" or A–Z. Rows do not jump while the mouse is over the list. Keys, Good to know and Advanced
  start folded. Each row shows a small picture of its zone and when the game last ran. Needs a Toolbox from
2026-11-18 on – an older one shows "needs a newer Toolbox" for the list; the tiles, the screen picture and the zone
pictures need one from 2026-11-27 on (before that: "needs a newer Toolbox" for the first two, plain zone buttons).
- **Add a game** (the button above the list): start the game in windowed mode, then click it – the list shows every
  open program that has no entry yet.
- **Per game**: the zone, as picture buttons with their size (whole screen, left or right half, 16:9 left / middle
  / right, 21:9 middle) – changing it moves a running game at once; the size to set in the game; switches for the
  frame, for staying in front of the taskbar and for **keeping the mouse in the window** (off until switched on –
  for games that do not hold the mouse themselves outside of exclusive fullscreen, such as Assassin's Creed);
  **Give the frame back**; **Remove**. The name: with Detail click the name itself and type; without Detail
  **Rename** in the open entry. The game is still recognised by its program file.
- **Working beside the game** (off until switched on): the game stays in front of the taskbar while you work in a window
  beside it, as if the two halves were two screens. The taskbar comes back with the mouse at the bottom edge of the
  screen below the game (until the mouse leaves it), with the Windows key, or with a click on its free part or the desktop. A window
  opened over the game lies in front of the game; click the game to bring it back.
- **Keys** (off until switched on): the arrows ← / ↓ / → put the active window into 16:9 left / middle / right,
  ↑ gives its frame back – together with Win+Ctrl+Alt (the default), Ctrl+Alt or Win+Alt, chosen on the page. A
  combination that another program or Windows has taken already gets a thin red frame there, and each of its keys
  that does nothing is named. A window without an entry can be kept as a game with one click.

The program shows a tray icon of its own, with and without the Toolbox (status, Settings, Start with Windows, Check
for updates, Quit) – a double-click on the exe starts it. **Settings** opens its page in the Toolbox if it runs;
otherwise the same page opens in a small window of its own.

### What it does not do

- **Exclusive fullscreen** is not redirected: the game needs a windowed mode.
- **The picture is not scaled**: the game draws at the size of its window – set the zone's size in the game.
- **Nothing is injected into a game**: only the normal window functions of Windows are used, the same technique as
  Borderless Gaming. For games with kernel anti-cheat there is still no guarantee.
- **Games running as administrator** cannot be changed by a normal program; the entry says so.

## How it works

`ScreenZones.exe` runs in the background without a window. Windows reports what happens to windows
(`SetWinEventHook`: shown, activated, moved, minimised, gone); the program reacts and otherwise sleeps.

- **Finding the game**: a shown window whose program (`Rayman Legends.exe`) has an entry. Splash screens, launchers'
  small windows, tool windows and hidden helper windows are not taken: the biggest real window of the process is.
  If a program first opens a splash screen and then a much bigger window, or hides its first window, the
  later one is the game. It is taken at once – a game that rebuilds its window right after starting is put back at once as well (see
  Holding it). Windows that are already open when the program starts – or when an entry is added – are taken too.
- **Taking it**: frame and edges removed, placed exactly on the zone of the screen it is on, not activated.
- **Holding it**: if the game moves or resizes itself, it is put back at once (at most three times in two
  seconds – a game that keeps undoing it is left alone and its entry says “does not take the size”). It is tried twice
  more, 5 and another 15 seconds later – many games only refuse while they load – and again when you switch to the
  game. While a game is held the program also looks once a second whether the frame came back
  (a game may change its style without moving). In front of the taskbar only while the game is the active window
  (or a window that belongs to it, such as the overlay Citrix puts over its session) – and looked at once a second:
  a program that takes “on top” away by itself (Citrix does) gets it back. With “Working beside the game” it stays in
  front while the active window lies beside it. The desktop, the Start menu and the window switcher come before it as
  long as they are open. A program that does not answer (loading, hanging) is left alone until it does.
- **Keeping the mouse in** (if switched on for the game): while the game is the active window the mouse cannot
  leave it (`ClipCursor` on the inside of the window). Another window active – Alt+Tab, the Windows key (Start
  menu, search, taskbar) – or the game minimised, given back or ended lets it go. Some games let go of every clip
  themselves, many times a second (They Are Billions): so a low-level mouse hook holds it too – a move over the
  edge never happens, the mouse is put on the edge instead. Windows lets go of a clip at times by itself; while the mouse is held the
  program looks every 50 ms and sets it again. Only a clip this program set is let go – one a game set itself
  stays.
- **Giving back**: removing or switching off an entry, “Give the frame back”, Stop and Quit give each window its
  styles and its old place back. After “Give the frame back” a game is left alone until it ends. Only a crash of the program –
  or a game that hangs while Screen Zones quits – leaves a window as it is.

- **The log** (Advanced → Open the log): one line when a window is taken, one when it is let go, and one with the size
  it keeps when a game refuses. Program names, window classes and sizes – never window titles.

## Building

`build.ps1` builds the program and installs it into `dist\` – that folder is the installed program. Requirement:
[Rust](https://rustup.rs). `release.ps1` publishes a signed release (needs the Toolbox repo next to this one).

The shared library (`toolbox-kit`) comes from the Toolbox repo; cargo fetches it. With the Toolbox repo next to
this one and the small `.cargo\config.toml` in the folder above both (Toolbox `DESIGN.md`, section 3), the local
kit is used instead. Screen Zones needs a kit that knows keys pointing into a list (`games.0.zone`, Toolbox
`DESIGN.md` 15.2).

| File | What it holds |
|---|---|
| `src\main.rs` | settings, the page, the buttons |
| `src\watcher.rs` | the worker: window events, holding the games, the keys |
| `src\win.rs` | every Windows call about other programs' windows |
| `src\zones.rs` | where a zone lies on a screen (plain arithmetic) |
| `assets\i18n.json` | every text, German and English |
| `assets\icon.ico` | the icon, made from `assets\logo_source.png` |

A new setting of a game is one field in `Game` and one line in `page` (inside `l.item_renamed`); a new zone is one entry in `Zone` with its
rectangle and its texts.

**Tests**: `cargo test` – zones, page, buttons, texts, who is in front, and taking and giving back hidden windows
of the test itself (nothing pops up). `cargo test -- --ignored --test-threads=1` adds the whole chain with Windows'
real events against windows of a second process (fully transparent, never activated, letting clicks through – only a
taskbar button shows for a moment): a well-behaved game, one with a splash screen, one that hides its first window, one
that refuses the size while loading, and one that never takes it. `keys_on_this_pc` (also `--ignored`, with
`--nocapture`) prints which key combinations are taken on this PC.

## What the Rayman script could do – the checklist

Written from `rayman_borderless.ps1` and `program.json` of the Rayman Legends script (now in the Toolbox repo as
`template\script\`; Toolbox `DESIGN.md`, section 14).

✔ in this version, covered by a test · ◐ in this version, **not yet tried** with the real game · ↻ works differently
on purpose (why)

- ✔ removes the frame (`WS_CAPTION`, `WS_THICKFRAME`, `WS_SYSMENU`, min/max) – and also the edge styles
- ✔ 2560×1440 at the left, in the middle or on the right, y = 0, in physical pixels (DPI aware: the exe's manifest)
  ↻ as zones 16:9 left / middle / right, worked out from the screen – the same 2560×1440 on 5120×1440, the right
  size on any other screen, on the screen the window is on instead of always the main screen
- ✔ the position switched on the page moves the running game at once ↻ through the Toolbox's `set` instead of the
  script re-reading its `data\settings.json`
- ✔ 3 seconds for the game to finish its window ↻ no waiting: the window is taken at once, and a game that changes
  it afterwards gets it fixed again at once (a waiting time per entry existed up to 1.0, all at 0 – taken out
  2026-11-27)
- ✔ the frame removed again when the game brings it back ↻ on the game's own move/resize at once, otherwise within a
  second (the script looked every 300 ms whether it was running or not)
- ✔ in front of the taskbar only while active
- ✔ started before or after the game
- ↻ waited at most 5 minutes for the game and ended with it – Screen Zones runs in the background and takes the
  game at every start
- ↻ “Play” opened `uplay://launch/410/0` – a Play per entry existed up to 1.0 and was taken out (2026-11-27): the
  games are started the usual way, Screen Zones takes them wherever they come from
- ✔ the hint “set windowed mode at 2560×1440 once in the game” ↻ per entry, with the size of its zone
- ✔ all of it with the real Rayman Legends (hand test 2026-11-18): three zones, the options menu (frame comes back),
  Alt+Tab, Stop (frame comes back)

## Later

Not built yet:

- **Special cases**: games running as administrator (the program started through a task with admin rights), detecting
  exclusive fullscreen and saying so. (Own zones: built 2026-11-28 – zone “Own” with a typed aspect ratio such as
  32:9 or 4:3 and left/middle/right; fixed pixels were left out on purpose, they only fit one screen.)
- **Which screen** (decided 2026-12-22, instead of a screen per game): one choice for all of Screen Zones – “Automatic”
  (the screen the game opens on, as today) or one screen from a list of all connected ones, with name and size. Screens
  are told apart by something that survives a restart and a changed order; while the chosen one is missing, “Automatic”
  applies and the page says so.
- **Zone for new games** (decided 2026-12-22): chosen once, instead of 16:9 middle for every new entry; better names from
  Steam's own files; the size a refusing game keeps and what to set, in its entry.
- **From Steam Shortcuts** (idea 2026-11-18): read the shortcut Steam Shortcuts made for a game (its path / target),
  so an entry can be filled from there instead of typing the exe.
- **Extensions**: a black background around the game (“cinema mode”, toggled with a key); scaling a smaller picture up to the zone; two games side by side with a key that swaps them; a zone
  editor; profiles; recognising by window title; muting a game that is not active; ready-made entries for known
  games.

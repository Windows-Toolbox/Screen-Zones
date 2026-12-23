# Security

## What this program does to your PC

**Rights.** It needs no administrator rights, installs no driver and no service.

**Other programs' windows.** While it runs, Windows tells it when a window appears, moves, becomes active or goes. It looks at which
program a window belongs to, and it changes the frame, size, place and order of the windows you have entered or moved with its keys.
It gives them back when you stop or quit it. It reads window titles for the list of open programs on its page and to name a window you moved with a key.
It injects nothing into other programs.

**Mouse and keyboard.** Two things, both off until you switch them on:

- *Keep the mouse in the window*: while that game is active, the mouse is held in its window. For that the program sees every mouse
  movement of the PC (a low-level mouse hook). It uses only the position, and stores nothing.
- *Keys*: it registers the key combinations with the arrow keys at Windows. It sees these combinations and no other keys.

**Network.** It connects to `api.github.com` and GitHub's download servers, only when you check for updates or install one.
There is no telemetry and no server of ours.

**What is stored, and where.** Everything lies in `data\` in the program's folder:

| File | Content |
|---|---|
| `settings.json` | your entries – name (at first the title of the window you clicked), program file, zone, when it last ran – and the settings |
| `log.txt`, `log.old.txt` | starts, errors, and which program's window was taken and let go, with sizes – no window titles |
| `installed.json` | after an install or update: the version and the names of the program's files |
| `window.json` | where the settings window was |

Nothing of it is encrypted.

**Outside its folder** it writes one thing, and only if you switch on **Start with Windows**: the entry
`WindowsToolbox.screen_zones` in the startup programs of your Windows account. The same switch removes it.

**Updates** are installed only if their signature fits the key built into the installed version.

## Limits

- If the program crashes or is ended by force, or a game hangs while it quits, a window can stay without its frame until the game
  is started again.
- Anti-cheat software may dislike programs that change a game's window. There is no guarantee for such games.
- The exe is not signed by a certificate authority, so Windows cannot tell you who made it. Download it only from the
  releases page of this repository or through the Windows Toolbox.

## Report a problem privately

Please do not open a public issue for a security problem. On GitHub, open the **Security** tab of this repository and choose
**Report a vulnerability**. Only the maintainers can read it.

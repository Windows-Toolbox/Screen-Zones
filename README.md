# Screen Zones

Puts games and programs without a frame into a fixed area of your screen, and keeps them there.

It is a small program for Windows that runs in the background, on its own or in the
[Windows Toolbox](https://github.com/Windows-Toolbox/Toolbox).

One wide screen gets back areas that behave like screens of their own. You enter a game once; from then on it lands in its zone by
itself at every start, with the desktop next to it visible and usable. On a 5120×1440 screen, for example, a game runs at
2560×1440 on the left, in the middle or on the right.

Why do all this? Because on my ultrawide, with one DisplayPort instead of two, I couldn't get all games and programs to use only
the left half while being borderless, keeping the mouse locked in and staying on top of the taskbar. So I figured I could just do
it properly myself.

## What it can do

- One entry per game or program, used at every start – whichever way you start it.
- Zones: whole screen, left or right half, 16:9 left, middle or right, 21:9 middle, or an aspect ratio of your own.
- Removes the window's frame and keeps the game in front of the taskbar while you play.
- If you want: keeps the mouse in the game's window. Alt+Tab and the Windows key let it go.
- If you want: the game stays in front of the taskbar while you work in a window beside it.
- If you want: keys that put the active window into a zone, also without an entry.
- Gives each window its frame and its old place back when you stop the program.
- German and English.

## Install

- **With the Windows Toolbox:** open **Get programs** and choose Screen Zones.
- **Without it:** download the zip from the [releases page](https://github.com/Windows-Toolbox/Screen-Zones/releases), unpack it
  into a folder of its own (not inside *Program Files*) and double-click `ScreenZones.exe`.

**Windows blocked it?** The exe is not signed (signing costs money), so Windows SmartScreen may warn at the first start:
*More info → Run anyway*.

## What it needs

- Windows 11, 64-bit. Windows 10 should work but has not been tested, nor have virtual PCs and remote desktops. If **Smart App Control**
  is on in Windows 11, it may block the program, because it is not signed.
- Games that have a windowed mode.

## Kurz auf Deutsch

Setzt Spiele und Programme ohne Rahmen in einen festen Bereich des Bildschirms und hält sie dort – gedacht für breite Monitore. Das Programm gibt es ganz auf Deutsch, es läuft allein oder in der
[Windows Toolbox](https://github.com/Windows-Toolbox/Toolbox).

1. In der Toolbox unter **Programme holen** Screen Zones wählen – oder das Zip von der
   [Release-Seite](https://github.com/Windows-Toolbox/Screen-Zones/releases) laden, in einen eigenen Ordner entpacken (nicht unter *Programme*) und
   `ScreenZones.exe` doppelklicken. Warnt Windows beim ersten Start: *Weitere Informationen → Trotzdem ausführen*.
2. Das Programm starten, dein Spiel öffnen und im Spiel den Fenstermodus wählen.
3. **+ Spiel hinzufügen** klicken, das Spiel wählen und in seinem Eintrag die **Zone** einstellen.

Zum Entfernen: „Mit Windows starten“ ausschalten, das Programm beenden und seinen Ordner löschen.

## First steps

1. Open the program's page: in the Toolbox, or **Settings** in the menu of its tray icon. **Start** it if it does not run.
2. Start your game and set it to windowed mode.
3. Press **+ Add a game** and click the game in the list of open programs.
4. Open its entry and choose the **Zone**.
5. Set the resolution that the entry names once in the game.
6. Switch on **Start with Windows** if it should always run.

## Good to know

- **No icon in the taskbar?** The switch **Icon in the taskbar** on the program's page turns it off and on. Without it you reach the
  program through the Toolbox or with a double-click on its exe.
- The picture is not scaled: the game draws at the size of its window. So set the zone's size in the game.
- Exclusive fullscreen is not redirected: the game needs a windowed mode.
- A game that runs as administrator cannot be changed by a normal program. Its entry says so.
- If a game does not take the size, its entry says so, too, with the size to set in the game.
- To get the taskbar back while a game stays in front of it: move the mouse to the bottom edge of the screen below the game, press the
  Windows key, or click the free part of the taskbar or the desktop.
- A key combination that another program or Windows has already taken gets a red frame on the page. Choose another one there.
- Nothing is injected into a game; only the normal window functions of Windows are used. For games with kernel anti-cheat
  there is still no guarantee.

## Uninstall

1. Switch **Start with Windows** off and choose **Quit** in the menu of the tray icon. All windows get their frame back.
2. Delete the folder of the program. Its settings are in there, too. It puts nothing elsewhere.

## More

- [What the program does to your PC, and how to report a security problem](https://github.com/Windows-Toolbox/Screen-Zones/blob/main/SECURITY.md)
- [For developers: building it, and how it works](https://github.com/Windows-Toolbox/Screen-Zones/blob/main/DEVELOPING.md)
- [What is new](https://github.com/Windows-Toolbox/Screen-Zones/blob/main/CHANGELOG.md)
- [License (MIT)](https://github.com/Windows-Toolbox/Screen-Zones/blob/main/LICENSE)

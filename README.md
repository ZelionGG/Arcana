<p align="center">
  <img src="assets/arcana.png" width="180" alt="Arcana">
</p>

# Arcana

Arcana is a game library for Linux. Your Windows games sit in a row. The one you pick fills the window, and Play starts it through Proton.

Steam games open through Steam. Epic games open through the Epic Games Launcher. The others go through umu.

## Before you play

You need a Linux desktop, Steam, and `umu-run` on your PATH. Proton builds that Arcana can find show up in its list. You choose one when a game needs it.

## Install Arcana

[GitHub Releases](https://github.com/ZelionGG/Arcana/releases) is where we publish Linux x86_64 builds. If no release is listed yet, [build from source](#build-it-yourself).

Download one file and `SHA256SUMS` from the same release into an empty folder. In that folder, run `sha256sum --check --ignore-missing SHA256SUMS`. Make sure the file you chose shows `OK` before you run it.

- **AppImage** — Keep the file in a permanent location. Run `chmod +x arcana-*.AppImage` and then `./arcana-*.AppImage`. If FUSE is unavailable, try `./arcana-*.AppImage --appimage-extract-and-run`.
- **Arch Linux** — Run `sudo pacman -U ./arcana-*.pkg.tar.zst`, then open Arcana from the applications menu.
- **Manual installation** — Run `tar -xzf arcana-*-x86_64.tar.gz` in the empty download folder, then `./arcana`. This build uses your system libraries. See [runtime dependencies](#build-it-yourself).

## Using it

Select the **ⓘ** next to Settings in the upper right to see your Arcana version, visit GitHub or report a bug. Choose **What's new** below the title to read release highlights offline. Scroll with the mouse wheel, Up and Down, the D-pad or the right stick. When several versions are listed, switch between them with the arrows or LB and RB. Select **GitHub** beside the date to open the release notes for that version.

At startup Arcana checks GitHub for a stable release at most once every 24 hours. Turn this off in **Settings → General → Startup**. A cream dot on **ⓘ** means a newer version is available. Open **ⓘ** and select **Check now** to check manually. The result clears after five seconds unless a new release is available. In that case, **View on GitHub** stays visible. Download and install it yourself. Automatic checks stay quiet when offline.

After setup, choose **Add a game**, press Enter or use the bottom face button on your controller to start an empty library. The row, search and filters appear after you add your first game.

Arcana opens one window per library. Opening Arcana again brings that window back, including from the system tray. Game shortcuts still work independently and their playtime is added when the game closes.

In **Settings**, use **General** for everyday preferences and **Games and compatibility** for Proton, prefixes and launch tools. Switching tabs keeps your edits until you choose **Save** or **Cancel**. Changing the language updates the interface immediately. **Save** keeps the new language and **Cancel** restores the previous one.

Open **Settings → Library and data → Manage categories** to organize games. Saving or canceling returns you to the same tab. Saving categories leaves other settings edits pending.

Open **Library and data** to back up your library, saved settings and artwork. Archives exclude installed games and game saves. A new backup replaces the previous archive only after compression succeeds. If artwork is being updated, wait for it to finish and try again.

Close running games and wait for installations and artwork updates before restoring. Check the archive name before choosing **Restore and replace**. This discards unsaved edits. Arcana validates the archive before replacing your files. If Arcana closes during replacement, the next start recovers the previous library, settings and artwork. A valid library is required. Missing settings revert to defaults and missing artwork starts empty.

The first time Arcana starts, an onboarding assistant walks you through picking your language, migrating all or part of an existing Faugus library, selecting installed Steam games, and checking Steam, umu, and Proton. Games stay on this machine, under `~/.local/share/arcana`. If `settings.json` there is unreadable, Arcana refuses to start until you fix or delete it, the same way you recover a forgotten PIN. New prefixes go in `~/Arcana` unless you choose another folder in Settings.

If setup cannot save your library or settings, retry in the assistant. Games already imported are kept when you retry. Settings take effect after saving. If playtime cannot be saved after a game closes, that session may be missing from the total.

Running Arcana also adds Arcana itself to the application menu.

## Features

- Filter the row by All, Favorites, Recently played, Hidden, Uncategorized, or a category you gave a game. Recently played lists games launched less than 30 days ago, newest launch first.
- Open **Categories** at the end of the filter bar to search all categories. Pinned categories appear first and have their own shortcuts in the bar. When you select an unpinned category, its name replaces **Categories** until you switch filters.
- Choose **Manage categories** to create, rename, delete or pin a category. Search for games and check the ones to include, then choose **Save**. The **System** section lets you check or uncheck multiple games in **Favorites** and **Hidden**. **Uncategorized** is read-only. Only **Hidden** lists hidden games. If a PIN is set, the lock hides the count and protects the list and its search results. Save to make unhidden games visible in other lists. Deleting a category removes its assignments, including those on hidden games, and keeps the games.
- In **Settings → Library and data → Categories**, choose which filters appear beside **All**. The keyboard and controller skip filters you turn off. If you turn off the current or startup filter, Arcana shows **All** and remembers your startup choice.
- In the same section, you can lock **Hidden** with a four-digit PIN, change the PIN and choose when to lock again. To make all hidden games visible again, uncheck **Enable Hidden**, enter your PIN if prompted, confirm the game count and choose **Save**. This removes Hidden from the filter bar, category manager and game controls. Turn it back on and save to hide the same games again with your previous PIN settings. Your library stays unencrypted. The first wrong try starts a five-minute window. A third wrong try during that window pauses the pad until the window ends, even if you restart Arcana. If you forget the PIN, remove `hidden_pin` from `~/.local/share/arcana/settings.json`.
- Use the sort button beside Search, press **T**, or click the left stick. Choose date added (oldest first, with imported games in import order), title (A to Z), last played (newest first), playtime (most first), or release year (newest first). Arcana keeps the selected game and remembers the order across filters, searches and restarts. Recently played always puts the latest launch first.
- Search the row by title with the magnifying glass, or with S. Hidden games stay out of the results. If nothing matches, choose **Clear search** to return to the previous filter. From an empty filter, choose **View all games** to return to All.
- Right-click a game tile to act on that game while keeping your current selection and background. The menu shows the game title and platform. Play, stop, locate a missing file, change favorites or visibility, open options or artwork, create a shortcut, or remove the game. Stop and removal require confirmation.
- In the game menu, **Categories** toggles membership in existing categories. Choose **Edit categories…** to open the category manager directly. If the game belongs to a category, Arcana selects one of its categories. **Files** opens the game folder, the Windows prefix or the launch log when available. Steam and Epic games only offer the game folder.
- Mark a game as a favorite with the heart next to Options. A hidden favorite stays out of Favorites until you show the game again.
- Game tiles show corner badges for status and provenance: a red heart for favorites, a pulsing green dot while a game is running, a warning mark when its executable is missing, and a Steam or Epic Games logo in the bottom-right corner for games from those stores. The Steam and Epic Games logos can be hidden from Settings. The heart, the running dot, and the warning mark stay.
- Play a game. Stop it, and confirm before it actually stops. Cancel a launch while the launch screen is up. If that process exits while the launch screen is still up, Arcana says it could not start the game. Arcana saves stdout and stderr for native and umu launches in `~/.local/share/arcana/logs`. Click the message to open that log. Steam and Epic launches have no Arcana log.
- See the current session while a game is running, or the last session after it ends, plus the total playtime, the last time you played, the release year, and the genres. For a Steam game, the total is the playtime Steam keeps on this machine. A game that has not been played yet still shows Last session as —.
- Switch the window to fullscreen. Arcana can open fullscreen. Turn it on in Settings, and it applies the next time Arcana starts.
- Choose where Arcana opens. In Settings, pick a category and whether the row starts on the first game, the last game you played, or the last tile you chose. This applies the next time Arcana starts.
- Add a Windows executable and give it a title. Leaving the title empty uses the file name.
- Launch a Steam game through Steam. When that game closes, Arcana quits the Steam client it opened, once no Steam game is still running. A Steam client you opened yourself stays open. This is on unless you turn it off in Settings.
- Add an Epic game that is already installed. Arcana reads the Epic launcher's install journal and opens the game with the Epic protocol. It does not install the game. The session counts toward the playtime Arcana keeps. Closing the game does not quit the Epic launcher.
- Add the Epic Games Launcher preview. If it is already the handler for its link, Arcana adds a tile that opens it. If not, Arcana downloads the official AppImage into `~/Applications`, registers it, then adds that same tile.
- For a game that is not from Steam or Epic, choose a Proton build, set launch arguments, set game arguments, and set a command to run before launch. A Linux game has a Steam runtime or runs on the host, plus those same game arguments.
- If a Windows or native Linux game file is missing, choose **Locate game**, browse to the file in Options, then save. The game stays closed until you choose Play. Steam and Epic manage their own game files.
- For a Windows game, change the executable and the prefix folder from Options. The previous prefix folder stays on disk.
- Rename a game from Options. The id, the prefix folder, and the shortcut file name stay the same.
- Removing a game saves the library before deleting its artwork, menu shortcut or optional prefix. If saving fails, you can retry in the same dialog. Arcana keeps shared prefixes and reports any files left behind after cleanup. Client installations require a new prefix folder.
- Turn on GameMode, MangoHud, or Gamescope for that same game.
- Give a game a category, or hide it from the main row.
- Create a menu shortcut for a game.
- Open Winecfg or Winetricks for a game that is not from Steam or Epic.
- When adding a game, Arcana selects artwork automatically. Expand **Artwork** to change the icon, background or logo. Esc or the controller’s Back action collapses the section and keeps your choices. You can add the game while artwork is loading.
- Search artwork for the icon, the background, and the logo. Take a result from Steam, Xbox, or SteamGridDB, pick a local file, or leave the slot on automatic or none. Without a logo, Arcana shows up to two lines of the game title above the play controls. The controls move up to make room for screenshots and trailers. When you stop on a game without previews, they slide back down.
- Save a SteamGridDB API key, and allow NSFW icons from that source.

## Keyboard and controller

The library shows hints for the last keyboard or controller input. Use a controller button or move the left stick to see controller hints, including LB and RB beside the filters. Press a key to bring back keyboard hints. Controller labels follow the Xbox layout.

| Action | Keyboard | Controller |
| --- | --- | --- |
| Move along the game row | Left / Right | D-pad or left stick |
| Move between rows | Up / Down | Up / Down |
| Move across a row or between Settings columns | Left / Right | Left / Right |
| Activate the outlined button | Enter or Space | South (A) |
| Go back one step | Esc | East (B) |
| Open game options or toggle artwork while adding a game | O on the game row, Enter on the Artwork header | West (X) |
| Toggle favorite | F | North (Y) |
| Open the selected game’s menu | Shift+F10 | — |
| Navigate an open game menu | Arrows, Enter, Esc | D-pad, A, B |
| Open the sort menu | T | Left stick click |
| Switch library filter | Q / E | LB / RB |
| Open Settings | Ctrl+, | Select |
| Switch Settings tab | Ctrl+Tab / Ctrl+Shift+Tab | RB / LB |
| Toggle fullscreen from the library | F11 | Start |

The **+** button follows the last visible game and stays at the right edge when the row fills up. From the game row, press Tab or D-pad Down to reach it directly. Press Left from **+** to return to the selected game. Tap Left or Right to move one game, or hold the arrow key, D-pad or left stick to keep scrolling. After two seconds, scrolling speeds up until you release or change direction. Scrolling stops at the first or last game. Press Right again on the last game to return to **+**.

A two-tone outline marks the game or button focused by the keyboard or controller. Moving the mouse hides the outline and keeps your selection. On a controller, press Down from the game row to reach the controls and East to return. In a panel, the focus stays put at the edge of a row. Open a dropdown before using Up and Down to change its value.

Tab and Shift+Tab still move through controls in order. Left and Right move the text cursor. Up and Down also move the cursor in multiline fields. Use a keyboard to type. System file and folder pickers follow your desktop’s controls and may require a keyboard or mouse.

Focus a text field and press **A** to open the on-screen keyboard. Use the D-pad to move and **A** to type. **X** deletes, **Y** inserts a space, **LT / RT** move the cursor and clicking the left stick selects all. **RB** toggles uppercase or the second symbol page. **LB** switches between AZERTY (the default) and QWERTY. Arcana remembers your layout.

**Start** keeps the text without submitting the form or launching a game. **B** cancels the edit and restores the previous search and game selection. You can also click keys or type on a physical keyboard. The PIN pad and system file pickers keep their own controls.

Arcana ignores controller input while its window is in the background or a game is on screen.

## Build it yourself

Install Rust 1.95 or newer. The window is drawn with Slint, and that is the version it asks for. [rustup](https://rustup.rs) is the direct way to get it. `rustc --version` tells you what you have.

The build also needs a C compiler, pkg-config, clang (for Skia), GStreamer (trailers), udev (controllers), and the libraries the window talks to: fontconfig, xkbcommon, xcb, and Wayland.

On Arch and its derivatives:

```sh
sudo pacman -S --needed base-devel pkgconf clang fontconfig libxkbcommon libxcb wayland xdg-desktop-portal \
  gstreamer gst-plugins-base gst-plugins-good gst-libav systemd-libs
```

On Debian and Ubuntu:

```sh
sudo apt install build-essential pkg-config clang \
  libfontconfig1-dev libxkbcommon-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev \
  xdg-desktop-portal libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libudev-dev \
  gstreamer1.0-plugins-good gstreamer1.0-libav
```

Then, from this directory:

```sh
cargo run
```

A binary you already built still needs GStreamer (good plugins and libav for HLS), fontconfig, and xkbcommon at runtime. File dialogs use XDG Desktop Portal and the file chooser provided by your desktop environment. `umu-run` and Steam are still required when you actually start a game.

## Screenshots

| Add a game | General settings |
| --- | --- |
| [![Choose a Windows executable, title and artwork](assets/screenshots/add-game.png)](assets/screenshots/add-game.png) | [![Configure the interface, startup and library](assets/screenshots/settings.png)](assets/screenshots/settings.png) |

## Faugus and Arcane

Arcana can open a library you already keep in [Faugus](https://github.com/Faugus/faugus-launcher). Prefixes follow the same idea, including the umu game id Faugus uses. Faugus is MIT.

The library screen follows [Arcane](https://github.com/Bium23/NxLibrary) closely. Arcane is the MIT launcher for Mac, published as NxLibrary.

The GitHub icon in About comes from [Exafunction’s VS Code Codicons](https://github.com/Exafunction/vscode-codicons) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Arcana adjusts its color to match the link.

## License

Copyright © 2026 ZelionGG. Arcana is licensed under the [GNU General Public License, version 3 only](LICENSE).

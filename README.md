<p align="center">
  <img src="assets/arcana.png" width="120" alt="Arcana">
</p>

<h1 align="center">Arcana</h1>

<p align="center">
  <strong>One Linux game library for Steam, Epic, and the games you installed yourself.</strong>
</p>

<p align="center">
  <a href="https://github.com/ZelionGG/Arcana/releases"><strong>Download for Linux</strong></a> ·
  <a href="#build-it-yourself">Build it yourself</a> ·
  <a href="docs/guide.md">Player guide</a>
</p>

![Arcana library with No Man’s Sky selected, playtime, trailers, and screenshots](assets/screenshots/library.png)

As you browse your library, each game’s artwork fills the window. Watch a trailer, check how long you played last night, or hit **Play**.

- **Browse your way.** Switch freely between mouse, keyboard, and controller. On-screen hints adapt as you go.
- **Make the library yours.** Pin a collection for co-op nights. Pick icons, backgrounds, and logos from Steam, Xbox, SteamGridDB, or your own files.
- **Tune each game.** Pick a Proton build for a Windows executable, add launch arguments, or turn on GameMode, MangoHud, and Gamescope.

After an update, Arcana opens **What’s new** once when you first see your library. Choose **Continue** to return directly to your library. If Arcana starts in the system tray, the notes wait until you open the window. You can read them again offline from **About → What’s new**.

## Install Arcana

You’ll need a Linux desktop, Steam, and `umu-run` on your `PATH`.

Download **one package** and `SHA256SUMS` from the same [x86_64 release](https://github.com/ZelionGG/Arcana/releases) into an empty folder. If no release is available yet, [build from source](#build-it-yourself).

In that folder, run `sha256sum --check --ignore-missing SHA256SUMS`. Check that your package shows `OK` before continuing.

| Package | Install and launch |
| --- | --- |
| AppImage | Move it where you want to keep it. In that folder, run `chmod +x arcana-*.AppImage`, then `./arcana-*.AppImage`. |
| Arch Linux | Run `sudo pacman -U ./arcana-*.pkg.tar.zst`, then open Arcana from the applications menu. |
| Tarball | Check the [runtime dependencies](#build-it-yourself), then run `tar -xzf arcana-*-x86_64.tar.gz` followed by `./arcana`. |

If FUSE is unavailable, run `./arcana-*.AppImage --appimage-extract-and-run`.

Arcana prepares backgrounds for nearby games as you browse. It keeps up to 256 MiB of resized copies in the system cache so they load faster after a restart.

While Arcana tracks a running game, it limits library backgrounds to 1280 × 720 and pauses background crossfades to leave more graphics memory for the game. Your artwork files stay unchanged.

If `nvidia-smi` reports a single GPU, Arcana also applies these limits below 512 MiB of free graphics memory. After the last game closes, full quality returns automatically once at least 1 GiB is free. Without a reliable reading, Arcana restores full quality when the last game closes. These changes keep the same renderer and require no restart. When Arcana falls back to software rendering, tiles, backgrounds, and panels change instantly to keep navigation responsive. To force software rendering on any GPU, quit Arcana completely and start it with `SLINT_BACKEND=winit-skia-software arcana`.

## Bring your games

On first launch, import installed Steam games or bring over all or part of your [Faugus](https://github.com/Faugus/faugus-launcher) library. Choose **Add a game** for installed Epic titles, Windows executables, and native Linux games.

Steam and Epic games open through their own launchers. Other Windows games run through umu and Proton.

[Learn the controls](docs/guide.md#keyboard-and-controller) · [Back up your library](docs/guide.md#settings-and-backups) · [Updates and release notes](docs/guide.md#updates-and-release-notes)

## Build it yourself

Install [Rust](https://rustup.rs) **1.95 or newer** and the dependencies for your distribution.

**Arch Linux and derivatives**

```sh
sudo pacman -S --needed base-devel pkgconf clang fontconfig libxkbcommon libxcb wayland xdg-desktop-portal \
  gstreamer gst-plugins-base gst-plugins-good gst-libav systemd-libs
```

**Debian and Ubuntu**

```sh
sudo apt install build-essential pkg-config clang \
  libfontconfig1-dev libxkbcommon-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev \
  xdg-desktop-portal libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libudev-dev \
  gstreamer1.0-plugins-good gstreamer1.0-libav
```

From the repository root, run

```sh
cargo run
```

A binary you already built still needs GStreamer (good plugins and libav for HLS), fontconfig, and xkbcommon at runtime. File dialogs use XDG Desktop Portal and the file chooser provided by your desktop environment. `umu-run` and Steam are still required when you actually start a game.

## Faugus and Arcane

Arcana can open a library you already keep in [Faugus](https://github.com/Faugus/faugus-launcher). Prefixes follow the same idea, including the umu game id Faugus uses. Faugus is MIT.

The library screen follows [Arcane](https://github.com/Bium23/NxLibrary) closely. Arcane is the MIT launcher for Mac, published as NxLibrary.

The GitHub icon in About comes from [Exafunction’s VS Code Codicons](https://github.com/Exafunction/vscode-codicons) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Arcana adjusts its color to match the link.

## License

Copyright © 2026 ZelionGG. Arcana is licensed under the [GNU General Public License, version 3 only](LICENSE).

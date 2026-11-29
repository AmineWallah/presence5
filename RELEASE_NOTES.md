# Presence5 v1.0.3

presence5 has been rewritten in Rust, the app and the command-line version both. Homebrew apps now get their own icon and the right kind of card on Discord. There's a new `presence.elf` for that, so send the new one to your console.

## New: a much lighter app

The app is new, with the same settings as before, and:

- **About 10 MB of memory while it's in the tray**, instead of about 140 MB. The window closes completely when you close it and only uses memory while it's open.
- **The card as Discord shows it:** the window shows the picture, the name, the lines under it and the time, the way they look on your profile.
- **Settings fold away while sharing**, so the card fits; open **Settings** to see them.
- **This app:** change the cover and the kind of card for the app that's open, right under the card (see below).
- **A log file** to include when reporting an issue: `~/.cache/presence5/presence5.log` on Linux, `%LOCALAPPDATA%\presence5\presence5.log` on Windows.
- **Your settings carry over** from the old app, and so does "Open presence5 when I log in": the startup entry moves to the new app the first time you open it.
- Single small files (about 12 MB for the app, under 4 MB for the command-line version) that carry their own web certificates, so they work on any Linux from 2022 on without extra packages.

The command-line versions do everything the old ones did, with the same options, in about 10 MB of memory instead of about 50 MB.

## New: covers for homebrew

Homebrew that no website knows used to show the PlayStation logo, or sometimes a wrong cover. Now:

- **The console's own icon.** With **App icons** ticked in the app (or `--upload-covers`), the payload uploads the icon the console shows for the app to a temporary host, so Discord can show it: [0x0.st](https://0x0.st) or [litterbox](https://litterbox.catbox.moe) (kept 72 hours), or [uguu.se](https://uguu.se) (3 hours). It's uploaded again before it expires. Nothing is kept online for good. It's off unless you turn it on.
- **Checked with Discord.** Every new cover is checked against Discord's own image proxy. If Discord can't load it, the next source is used instead of a "?" box.
- **Remembered covers.** Covers are saved between runs, so apps are found straight away. `--forget-covers` starts over.
- **No more wrong covers.** Homebrew is never matched by name against games, so *BlackBox* can't get a game's cover.

## New: the right card for apps

Homebrew stores, browsers and tools now show with their own name and *Browsing on PlayStation 5* under it (so *Playing Padrino Store* in the member list), instead of as a game. Video apps show as *Watching* and music apps as *Listening to*. This is worked out from the [PS5 homebrew catalog](https://github.com/darkxex/ps5-homebrew-catalog) and the app itself, not from a fixed list.

## New: your own choice per app

If an app still slips through, set it once and it's remembered. In the app, pick **Cover** and **Shown as** under the card while the app is open. In the command-line version:

```sh
presence5-cli --app-cover PPSA99059=console   # always the console's icon
presence5-cli --app-kind PPSA11453=app        # show as Browsing
presence5-cli --app-settings                  # list what you've set
```

`--app-cover` also takes `catalog`, `discord`, `steamgriddb`, `store`, `wikipedia`, `none`, or the `https://` address of any picture. `auto` goes back to the usual order.

## The payload

The new `presence.elf` adds the icon upload. Everything else it does is unchanged, and older apps work with it as before. With an older payload, uploading icons still works: the PC uploads the icon itself.

For everything else since the original project, see the [v1.0.0](https://github.com/3SXOPE/presence5/releases/tag/v1.0.0), [v1.0.1](https://github.com/3SXOPE/presence5/releases/tag/v1.0.1) and [v1.0.2](https://github.com/3SXOPE/presence5/releases/tag/v1.0.2) releases.

## Files

| File | What it is |
| --- | --- |
| `presence.elf` | The payload, for the PS5 (new in this version) |
| `presence5-linux` | The Linux app |
| `presence5-linux-cli` | The Linux command-line version |
| `presence5-windows.exe` | The Windows app |
| `presence5-cli.exe` | The Windows command-line version |
| Source code (zip / tar.gz) | The full code for this version |

## Credits

Original project by [AmineWallah](https://github.com/AmineWallah). Changes by 3SXOPE, built with help from [Claude](https://claude.ai) by Anthropic. The payload's HTTPS uses [BearSSL](https://bearssl.org) (MIT), as [ps5upload](https://github.com/phantomptr/ps5upload) does. The app's window is made with [egui](https://github.com/emilk/egui).

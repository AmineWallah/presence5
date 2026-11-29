# Presence5 v1.0.3

The command-line version has been rewritten in Rust, and homebrew apps now get their own icon and the right kind of card on Discord. There's a new `presence.elf` for that, so send the new one to your console.

## New: a faster command-line version

`presence5-linux-cli` and `presence5-cli.exe` are now written in Rust. They do everything the old ones did, with the same options, and:

- use about 12 MB of memory instead of about 50 MB, and about a quarter of the processor time
- are single small files (about 4 MB) that start straight away
- carry their own list of web certificates, so they work on any recent Linux without extra packages

The app with a window (`presence5-linux`, `presence5-windows.exe`) is unchanged for now.

## New: covers for homebrew

Homebrew that no website knows used to show the PlayStation logo, or sometimes a wrong cover. In the command-line version:

- **The console's own icon.** With `--upload-covers`, the payload uploads the icon the console shows for the app to a temporary host, so Discord can show it: [0x0.st](https://0x0.st) or [litterbox](https://litterbox.catbox.moe) (kept 72 hours), or [uguu.se](https://uguu.se) (3 hours). It's uploaded again before it expires. Nothing is kept online for good. It's off unless you turn it on.
- **Checked with Discord.** Every new cover is checked against Discord's own image proxy. If Discord can't load it, the next source is used instead of a "?" box.
- **Remembered covers.** Covers are saved between runs, so apps are found straight away. `--forget-covers` starts over.
- **No more wrong covers.** Homebrew is never matched by name against games, so *BlackBox* can't get a game's cover.

## New: the right card for apps

Homebrew stores, browsers and tools now show as **PlayStation 5 / Browsing *the app*** instead of *Playing*. Video apps show as *Watching* and music apps as *Listening to*. This is worked out from the [PS5 homebrew catalog](https://github.com/darkxex/ps5-homebrew-catalog) and the app itself, not from a fixed list.

## New: your own choice per app

If an app still slips through, set it once and it's remembered:

```sh
presence5-cli --app-cover PPSA99059=console   # always the console's icon
presence5-cli --app-kind PPSA11453=app        # show as Browsing
presence5-cli --app-settings                  # list what you've set
```

`--app-cover` also takes `catalog`, `discord`, `steamgriddb`, `store`, `wikipedia`, `none`, or the `https://` address of any picture. `auto` goes back to the usual order.

## The payload

The new `presence.elf` adds the icon upload. Everything else it does is unchanged, and the app and older clients work with it as before. With an older payload, `--upload-covers` still works: the PC uploads the icon itself.

For everything else since the original project, see the [v1.0.0](https://github.com/3SXOPE/presence5/releases/tag/v1.0.0), [v1.0.1](https://github.com/3SXOPE/presence5/releases/tag/v1.0.1) and [v1.0.2](https://github.com/3SXOPE/presence5/releases/tag/v1.0.2) releases.

## Files

| File | What it is |
| --- | --- |
| `presence.elf` | The payload, for the PS5 (new in this version) |
| `presence5-linux` | The Linux app |
| `presence5-linux-cli` | The Linux command-line version (Rust) |
| `presence5-windows.exe` | The Windows app |
| `presence5-cli.exe` | The Windows command-line version (Rust) |
| Source code (zip / tar.gz) | The full code for this version |

## Credits

Original project by [AmineWallah](https://github.com/AmineWallah). Changes by 3SXOPE, built with help from [Claude](https://claude.ai) by Anthropic. The payload's HTTPS uses [BearSSL](https://bearssl.org) (MIT), as [ps5upload](https://github.com/phantomptr/ps5upload) does.

# Presence5 v1.0.3

A major update. presence5 has been rewritten in Rust, the app and the command-line version both. It now uses a fraction of the memory, homebrew apps get their own icon and the right kind of card on Discord, and you can choose the cover and card for any app yourself.

There's a new `presence.elf`, so send the new one to your console.

## Highlights

- **About 10 MB of memory while in the tray**, instead of about 140 MB.
- **Covers for homebrew**: the console's own icon, when no website has one.
- **Apps show as apps**: *Padrino Store / Browsing on PlayStation 5*, not as a game.
- **Your own choice per app**: cover and kind of card, right in the window.
- **Your settings carry over** from the old app.

## New features

### The app

- **A new window that shows the card the way Discord does**: the picture with the small PlayStation logo, the name, the lines under it and the time.
- **Settings fold away while sharing**, so the card fits. Open **Settings** to see them.
- **This app**: while an app or game is open, change its **Cover** and how it's **Shown as**, right under the card. The choice is saved for that app and used straight away.
- **App icons** setting: upload an app's own icon when no cover is online (see below).
- **Tray menu** with **Show window**, **Start**/**Stop** and **Quit**.
- **A log file** to include when reporting an issue: `~/.cache/presence5/presence5.log` on Linux, `%LOCALAPPDATA%\presence5\presence5.log` on Windows. The previous run's log is kept as `presence5.old.log`.
- **Only one copy runs**: opening presence5 again brings up its window instead of starting a second one.
- **Quit presence5** button in the window, for when the tray icon is hidden.

### Covers for homebrew

Homebrew that no website knows used to show the PlayStation logo, or sometimes a wrong cover. Now:

- **The console's own icon.** With **App icons** ticked (or `--upload-covers`), the payload uploads the icon the console shows for the app to a temporary host, so Discord can show it. The hosts are [0x0.st](https://0x0.st) or [litterbox](https://litterbox.catbox.moe) (kept 72 hours), or [uguu.se](https://uguu.se) (kept 3 hours).
  - It's uploaded again before it expires, or when the app's icon changes.
  - Nothing is kept online for good.
  - It's off unless you turn it on.
- **Checked with Discord.** Every new cover is checked against Discord's own image proxy. If Discord can't load it, the next source is used instead of a "?" box, and upload hosts Discord can't reach are skipped.
- **Remembered covers.** Covers are saved between runs, so apps you've opened before show straight away. `--forget-covers` starts over.
- **No more wrong covers.** Homebrew is never matched by name against games, so *BlackBox* can't pick up a game's cover.

### The right card for apps

- Homebrew stores, browsers and tools show with **their own name** and *Browsing on PlayStation 5* under it. In Discord's member list that's *Playing Padrino Store*.
- Video apps show as *Watching*, and music apps as *Listening to*.
- This is worked out from the [PS5 homebrew catalog](https://github.com/darkxex/ps5-homebrew-catalog) and the app itself, not from a fixed list, so new homebrew works too.

### Your own choice per app

If an app still slips through, set it once and it's remembered. In the app, pick **Cover** and **Shown as** under the card while the app is open. In the command-line version:

```sh
presence5-cli --app-cover PPSA99059=console   # always the console's icon
presence5-cli --app-kind PPSA11453=app        # show as Browsing
presence5-cli --app-settings                  # list what you've set
```

- `--app-cover` also takes `catalog`, `discord`, `steamgriddb`, `store`, `wikipedia`, `none`, or the `https://` address of any picture.
- `--app-kind` takes `game`, `app`, `watch` or `listen`.
- `auto` goes back to the usual for either.

## Optimizations

| | v1.0.2 (Python) | v1.0.3 (Rust) |
| --- | --- | --- |
| App, in the tray | about 140 MB | **about 10 MB** (7.8 MB measured on Windows) |
| App, window open | about 140 MB | about 25–50 MB, back down when you close it |
| Command-line version | about 50 MB | **about 10 MB** |
| Processor time | 100% | about 25% |
| App file size | 41 MB (Windows), 59 MB (Linux) | 8 MB (Windows), 12 MB (Linux) |
| Command-line file size | 9 MB (Windows), 8 MB (Linux) | 3 MB (Windows), 4 MB (Linux) |

How:

- **A separate window.** The part in the tray does the sharing; the window opens on its own and closes completely, so it only uses memory while it's open.
- **Discord's game list** (25,000 games) is kept packed: 3.1 MB instead of 7.2 MB.
- **Memory is handed back** to the system after each change. Downloads for covers and lists don't keep presence5's memory high afterwards.
- **Built for size.** presence5 spends its time waiting on the network, so smaller code beats faster code.
- **Quick to give up on slow hosts.** An upload host gets 5 seconds to connect and 15 to answer, then the next one is tried.
- **Quieter log**: no line for every check of the console, only for changes.

The programs are single files. They carry their own web certificates, so they need no extra packages. The Linux ones run on any Linux with glibc 2.35 or newer (2022 on).

## Upgrading from v1.0.2

1. **Quit the old app** (tray icon › **Quit**).
2. **Send the new `presence.elf`** to your console.
3. **Open the new app.** Your settings (IP address, keys, "Show with it" and the rest) are taken over the first time, and "Open presence5 when I log in" moves to the new app.
4. To get covers for homebrew, tick **App icons** under **Settings**. To change it, press **Stop** first.

If Windows shows "Windows protected your PC", click **More info › Run anyway**. It appears because the program isn't signed.

## The payload

- The new `presence.elf` adds the icon upload, over HTTPS with [BearSSL](https://bearssl.org).
- Everything else it does is unchanged, and older apps work with it as before.
- With an older payload, uploading icons still works: the PC uploads the icon itself.
- Uploads run in presence5's own payload, take about half a megabyte every few days, and don't slow other payloads such as ps5upload.

## Files

| File | What it is |
| --- | --- |
| `presence.elf` | The payload, for the PS5 (new in this version) |
| `presence5-linux` | The Linux app |
| `presence5-linux-cli` | The Linux command-line version |
| `presence5-windows.exe` | The Windows app |
| `presence5-cli.exe` | The Windows command-line version |
| Source code (zip / tar.gz) | The full code for this version |

For earlier changes, see the [v1.0.0](https://github.com/3SXOPE/presence5/releases/tag/v1.0.0), [v1.0.1](https://github.com/3SXOPE/presence5/releases/tag/v1.0.1) and [v1.0.2](https://github.com/3SXOPE/presence5/releases/tag/v1.0.2) releases.

## Credits

Original project by [AmineWallah](https://github.com/AmineWallah). Changes by 3SXOPE, built with help from [Claude](https://claude.ai) by Anthropic.

- The payload's HTTPS uses [BearSSL](https://bearssl.org) (MIT), as [ps5upload](https://github.com/phantomptr/ps5upload) does.
- The app's window is made with [egui](https://github.com/emilk/egui), its tray icon with [ksni](https://github.com/iovxw/ksni) on Linux and [tray-icon](https://github.com/tauri-apps/tray-icon) on Windows.
- Homebrew icons and categories come from [ps5-homebrew-catalog](https://github.com/darkxex/ps5-homebrew-catalog) by darkxex.
- Uploaded icons are kept by [0x0.st](https://0x0.st), [litterbox](https://litterbox.catbox.moe) and [uguu.se](https://uguu.se).

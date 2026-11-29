# PS5 Rich Presence v1.0.4

**presence5 is now PS5 Rich Presence for Discord.** Same app, same features, new name. Since 1.0.3 it's a full rewrite in Rust, and it has grown well apart from the original Python project, so a name of its own makes it clear which is which. The original [presence5](https://github.com/AmineWallah/presence5) by AmineWallah is still credited, and it's where this project started.

## What's renamed

- **The project and its page:** [github.com/3SXOPE/PS5-Rich-Presence-for-Discord](https://github.com/3SXOPE/PS5-Rich-Presence-for-Discord). The old `3SXOPE/presence5` addresses forward to it.
- **The app:** shown as **PS5 Rich Presence** in its window, its tray icon and the startup apps list. On Windows, Task Manager and the file's Properties now show the name and version too.
- **The files:** `ps5-rich-presence-linux`, `ps5-rich-presence-windows.exe`, `ps5-rich-presence-linux-cli`, `ps5-rich-presence-cli.exe`, and the payload `ps5-rich-presence.elf`.
- **The payload's notification:** "PS5 Rich Presence 1.0.4: payload sent".

## What stays the same

- **Everything you've set up.** Settings, your per-app covers, remembered covers and the log stay in the same folders (`presence5`, the earlier name), so nothing is lost and nothing needs setting again.
- **Your Discord card** looks exactly as before. It shows "PlayStation 5" or the game's name, never the project's name.
- **How it works:** the same payload commands, the same detection, the same memory use.

## Upgrading from 1.0.3

1. **Quit the running app** (tray icon › **Quit**).
2. **Send the new `ps5-rich-presence.elf`** to your console. If you load payloads automatically at boot (an autoload folder or config, or a payload manager), update it from `presence.elf` to the new file.
3. **Open `ps5-rich-presence-linux` / `ps5-rich-presence-windows.exe`.** If "Open PS5 Rich Presence when I log in" is on, the startup entry moves to the new file the first time you open it.
4. Delete the old `presence5-*` files.

Coming from 1.0.2 or older? The same steps work, and your settings carry over from the old app as well. See the [1.0.3 release](https://github.com/3SXOPE/PS5-Rich-Presence-for-Discord/releases/tag/v1.0.3) for everything new since then: the Rust rewrite, about 10 MB of memory in the tray, covers for homebrew, and choosing the cover and card per app.

## Files

| File | What it is |
| --- | --- |
| `ps5-rich-presence.elf` | The payload, for the PS5 |
| `ps5-rich-presence-linux` | The Linux app |
| `ps5-rich-presence-linux-cli` | The Linux command-line version |
| `ps5-rich-presence-windows.exe` | The Windows app |
| `ps5-rich-presence-cli.exe` | The Windows command-line version |
| Source code (zip / tar.gz) | The full code for this version |

If Windows shows "Windows protected your PC", click **More info › Run anyway**. It appears because the program isn't signed.

## Credits

Based on [presence5](https://github.com/AmineWallah/presence5) by AmineWallah. Changes by 3SXOPE, built with help from [Claude](https://claude.ai) by Anthropic. The payload's HTTPS uses [BearSSL](https://bearssl.org) (MIT), as [ps5upload](https://github.com/phantomptr/ps5upload) does. The app's window is made with [egui](https://github.com/emilk/egui). The full list is in the [README](https://github.com/3SXOPE/PS5-Rich-Presence-for-Discord#credits).

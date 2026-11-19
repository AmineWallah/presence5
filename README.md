# Presence5

A PlayStation5 payload that works alongside a desktop client to display your game activity on Discord
through its Rich Presence feature.

| Client preview | Discord preview |
| :---: | :---: |
| ![Client preview](./assets/client.png) | ![Discord preview](./assets/discord.png) |

The payload runs on the console and reports which game is open and for how long. The client runs
on your PC, asks the payload every few seconds, and passes the result to your local Discord app.

## Setup

Please note that this has only been tested on firmware 13.60, CachyOS and Windows 11. I will be
more than happy to fix any issues that come up, so feel free to open one.

### What you will need

- The latest payload (`presence.elf`) and client from the
  [releases page](https://github.com/AmineWallah/presence5/releases). Either the GUI or the CLI
  client will do the job.
- A jailbroken PS5 with an ELF loader.
- The Discord desktop app, open on the same PC as the client. The browser version will not work.
- Your PS5 and your PC on the same local network.
- **Optional but recommended:** [PS5 Payload Manager](https://github.com/itsPLK/ps5-payload-manager)

### 1. Load the payload on the PS5
**It is VERY RECOMMENDED to load it with PS5 Payload Manager, but if you do not have access to it:**

Send `presence.elf` to your ELF loader, which usually listens on port 9021. Replace `<PS5_IP>`
with your console's IP address, found on the PS5 under
Settings > Network > Connection Status > View Connection Status.

```sh
nc -q0 <PS5_IP> 9021 < presence.elf
```

If your version of `nc` does not accept `-q0`, use `-N` or `-w 1` in its place.


A "Server initialized" notification on the console means the payload is running. It keeps
running until the console is turned off or restarted, so it needs to be loaded again after each
jailbreak.

To stop the payload without restarting the console:

```sh
echo QUIT | nc -w 1 <PS5_IP> 8000
```

### 2. Run the client on your PC

Make sure Discord is open, and that activity sharing is turned on in Discord under
Settings > Activity Privacy.

#### GUI

| System | How to start it |
| --- | --- |
| Linux | `chmod +x presence5-linux`, then `./presence5-linux` |
| Windows | Double-click `presence5-windows.exe` |

Enter your PS5's IP address and press **Start**. The game you are playing shows up in the window
and on your Discord profile within a few seconds.

The other settings are optional:

| Setting | What it does |
| --- | --- |
| Artwork key | A [SteamGridDB](https://www.steamgriddb.com) API key, for game logos and icons. See [Game artwork](#game-artwork). |
| Artwork type | Which SteamGridDB picture to show: **Logo**, **Icon** or **Cover**. |
| Show "Browsing the menu" | When ticked, Discord shows *Playing PlayStation 5 / Browsing the menu* while you are on the home screen. Untick it to show nothing there. |

Closing the window sends the client to the system tray, where it keeps running. Click the tray
icon to bring the window back, or right-click it and choose **Quit** to exit.

#### CLI

```sh
# Linux
chmod +x presence5-linux-cli
./presence5-linux-cli <PS5_IP>

# Windows
presence5-cli.exe <PS5_IP>
```

| Option | Description |
| --- | --- |
| `-i`, `--interval SECONDS` | How often to ask the console for its state. Default: 5. |
| `-d`, `--discord PATH` | Path to Discord's IPC socket or pipe, if it is not found automatically. |
| `--no-menu` | Show nothing on Discord while the console is on the home screen. |
| `--sgdb-key KEY` | SteamGridDB API key for game artwork. Can also be set with the `SGDB_API_KEY` environment variable. |
| `--art {logo,icon,cover}` | Which SteamGridDB picture to show. Default: `logo`. |
| `-v`, `--verbose` | Print debug output. Useful when reporting an issue. |

Press Ctrl+C to stop it.

The client does not have to be started after the payload. If the console or Discord is not
available, it keeps retrying until they are.

## Build from source

### Payload

You need the [PS5 Payload SDK](https://github.com/ps5-payload-dev/sdk) installed, with the
`PS5_PAYLOAD_SDK` environment variable pointing at it.

```sh
export PS5_PAYLOAD_SDK=/opt/ps5-payload-sdk
make -C payload
```

This produces `payload/presence.elf`.

### Client

You need Python 3.10 or newer and [uv](https://docs.astral.sh/uv/).

```sh
uv sync

# Run from source
uv run client/gui.py
uv run client/main.py <PS5_IP>

# Build standalone executables into dist/
uv run pyinstaller --onefile --windowed --name presence5 client/gui.py
uv run pyinstaller --onefile --name presence5-cli client/main.py
```

Executables are built for the system you run the build on, so the Windows ones have to be built
on Windows and the Linux ones on Linux.

## How it looks on Discord

| Console state | Discord card | Member list |
| --- | --- | --- |
| In a game | The game's name, *Playing on PlayStation 5* under it, the game's artwork with a small PlayStation logo, and the time played | Playing *game name* |
| On the home screen | **PlayStation 5**, *Browsing the menu*, the PlayStation logo, and the time since you left your last game | Playing PlayStation 5 |
| Off, or the payload is not running | Nothing | Nothing |

The menu timer starts when the client first sees the home screen, so if you start the client while
already on the home screen, it counts from then.

## Game artwork

The client looks for a picture of the game in this order, by the game's name:

1. **Discord's own game list.** Discord keeps a public list of the games it recognises, each with
   an icon, and this is the picture it shows for the game on PC. Edition words such as "Special
   Edition" or "Director's Cut" are ignored if the full name finds nothing, so a PlayStation edition
   still finds the PC game. If Discord's copy of the list can't be read, the client uses
   [dgdb](https://github.com/teyd/dgdb), a daily mirror of it.
2. **SteamGridDB**, if you've set a key (see below).
3. **The PlayStation Store cover**, as described under [How the titles are resolved](#how-the-titles-are-resolved).

If none of them has a picture, the PlayStation logo is shown instead.

For games Discord doesn't know, such as homebrew or PlayStation exclusives it has never listed, get
a free API key from
[SteamGridDB](https://www.steamgriddb.com/profile/preferences/api) (you need a Steam account to sign
in) and enter it as the artwork key. The client then looks the game up by name and uses the
best-voted picture of the type you picked, whenever Discord's list has nothing. If SteamGridDB has
nothing for a game either, or the key is wrong, it falls back to the store cover, and the GUI says
so.

Discord shows the large image in a square, so **Icon** and **Cover** fill it best. Logos are usually
wide; if Discord crops yours badly, switch to Icon.

## How the titles are resolved

The payload only knows a game's title ID, such as `PPSA17221` or `CUSA00900`. The client turns
that into a name and a cover image by trying these sources in order:

1. **The game's own `param.json`, read from the console.** This covers PS5 games and homebrew.
   The name comes from the file, and the cover is fetched from the PlayStation Store using the
   content ID found in it.
2. **Sony's title metadata service, looked up by title ID.** This covers PS4 games, which have no
   `param.json`.
3. **The title ID on its own,** if neither of the above returns anything.

The name found in step 1 or 2 is then used to find the game's artwork, as described under
[Game artwork](#game-artwork); the store cover is the last resort.

Results are remembered while the client is running, so each game is only looked up once.

The two Sony services used here are not officially documented. If they change, names or covers
may stop appearing until the client is updated. Game detection and the timer do not depend on
them.

## Credits

- [PS5 Payload SDK](https://github.com/ps5-payload-dev/sdk) by John Törnblom, used to build the
  payload.
- [etaHEN](https://github.com/etaHEN/etaHEN) by LightningMods, whose Discord RPC server this
  payload's game detection is based on.
- [PS5 Payload Manager](https://github.com/itsPLK/ps5-payload-manager) by itsPLK.
- [SteamGridDB](https://www.steamgriddb.com) for game artwork.
- [dgdb](https://github.com/teyd/dgdb) by teyd, a daily mirror of Discord's game list.
- PlayStation logo from [dashboard-icons](https://github.com/homarr-labs/dashboard-icons)
  (Apache 2.0).

## License

Presence5 is released under the GNU General Public License, version 3 or later. See
[LICENSE](./LICENSE) for the full text.
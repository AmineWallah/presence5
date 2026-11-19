from ps5 import fetch_state, GameState, ConsoleUnreachable, fetch_param
from titles import TitleInfo, title_from_param, lookup_ps4_title, store_image_for
from discord_games import GameList
from artwork import find_artwork, ArtworkError, KINDS as ART_KINDS
from discord_ipc import DiscordIPC, DiscordUnavailable, APP_ID, default_discord_path
import os
import time
import logging
import argparse
import ipaddress

log = logging.getLogger(__name__)

PAYLOAD_PORT = 8000  # Fixed in the PS5 payload

CONSOLE_NAME = "PlayStation 5"
# The line under the game's name while playing.
PLAYING_TEXT = "Playing on PlayStation 5"
# PlayStation logo from the dashboard-icons collection (Apache 2.0), served by jsDelivr.
CONSOLE_IMAGE = "https://cdn.jsdelivr.net/gh/homarr-labs/dashboard-icons/png/playstation.png"
MENU_TEXT = "Browsing the menu"

# Discord's status_display_type: which line the member list shows after "Playing".
SHOW_NAME, SHOW_STATE, SHOW_DETAILS = 0, 1, 2

_UNSET = object()  # "nothing polled yet", so the first answer always counts as a change


class PresenceClient:
    def __init__(self, host: str, port: int, discord_path: str | None = None,
                 show_menu: bool = True, sgdb_key: str | None = None, art_kind: str = "logo"):
        self.host = host
        self.port = port
        self.show_menu = show_menu
        self.sgdb_key = sgdb_key or None
        self.art_kind = art_kind
        self.ipc = DiscordIPC(APP_ID, discord_path)
        self.previous_id = _UNSET
        self.desired = None
        self.synced = False
        self.discord_down = False
        self.title_cache = {}
        self.games = GameList()  # Discord's own game list, for icons
        self.platform_ok = True   # set False once Discord refuses the "platform" field
        self.art_warning: str | None = None  # last SteamGridDB problem, for the GUI

        self.title_id: str | None = None
        self.title: TitleInfo | None = None
        self.started_at: int | None = None  # Unix time the game (or menu) started
        self.in_menu = False

    @property
    def console_reachable(self) -> bool:
        return self.previous_id != "unreachable"

    @property
    def discord_connected(self) -> bool:
        return self.ipc.connected

    def resolve_title(self, title_id: str) -> TitleInfo | None:
        if title_id in self.title_cache:
            log.debug("title cache hit for %s", title_id)
            return self.title_cache[title_id]

        # 1. The game's own param.json, from the console (PS5 titles, homebrew).
        try:
            param = fetch_param(self.host, self.port)
        except ConsoleUnreachable:
            log.warning("could not fetch title info for %s, console unreachable", title_id)
            return None

        info = title_from_param(param, with_image=False) if param is not None else None
        source = "param.json"

        # 2. Sony's title metadata service (PS4 titles, which have no param.json).
        if info is None:
            log.debug("no param.json for %s, trying the metadata service", title_id)
            info = lookup_ps4_title(title_id)
            source = "metadata service"

        # Artwork, by the name found above. The first source with a picture wins.
        if info is not None:
            art, art_source = None, None
            # a. Discord's own game list: the icon Discord shows for the game on PC.
            art = self.games.icon_url(info.name)
            if art:
                art_source = "Discord"
            # b. SteamGridDB, when a key is set.
            if not art and self.sgdb_key:
                try:
                    art = find_artwork(info.name, self.sgdb_key, self.art_kind)
                    self.art_warning = None
                except ArtworkError as e:
                    log.warning("%s; using the store cover instead", e)
                    self.art_warning = str(e)
                if art:
                    art_source = f"SteamGridDB {self.art_kind}"
            # c. The PlayStation Store cover (PS5) or the metadata service's icon (PS4).
            if not art:
                art = store_image_for(param) if param is not None else info.image_url
                art_source = "store" if art else None
            info = TitleInfo(name=info.name, image_url=art)
            source += f", artwork from {art_source or 'nowhere'}"

        self.title_cache[title_id] = info

        if info is None:
            log.info("no title info for %s, using the title ID", title_id)
        else:
            log.info("resolved %s -> %s (from %s)", title_id, info.name, source)
        return info

    def step(self) -> None:
        # 1. What is the console doing?
        try:
            state = fetch_state(self.host, self.port)
            current_id = state.title_id if state else None

            if current_id != self.previous_id:
                if state is not None:
                    info = self.resolve_title(state.title_id)
                    log.info("game started: %s (%s, elapsed %ss)",
                             info.name if info else state.title_id, state.title_id, state.elapsed)
                    self.desired = build_activity(state, info)
                    self.title_id = state.title_id
                    self.title = info
                    self.started_at = self.desired["timestamps"]["start"]
                    self.in_menu = False
                else:
                    self._clear_game()
                    if self.show_menu:
                        log.info("console on the home screen")
                        self.desired = build_menu_activity(int(time.time()))
                        self.started_at = self.desired["timestamps"]["start"]
                        self.in_menu = True
                    else:
                        log.info("console idle, clearing presence")
                        self.desired = None
                self.synced = False
                self.previous_id = current_id

        except ConsoleUnreachable:
            if self.previous_id != "unreachable":
                log.warning("console unreachable at %s:%s, clearing presence", self.host, self.port)
                self.desired = None
                self.synced = False
                self._clear_game()
            self.previous_id = "unreachable"

        # 2. Did Discord go away while nothing else changed?
        if self.synced and not self.ipc.is_alive():
            log.warning("lost the connection to Discord")
            self.ipc.close()
            self.synced = False

        # 3. Bring Discord in line with what should be showing.
        if not self.synced:
            try:
                if not self.ipc.connected:
                    self.ipc.connect()
                    log.info("connected to Discord at %s", self.ipc.path)
                activity = self.desired
                if activity and not self.platform_ok:
                    activity = {k: v for k, v in activity.items() if k != "platform"}
                accepted = self.ipc.set_activity(activity)
                if not accepted and activity and "platform" in activity:
                    # Experimental field: drop it for the rest of the run and resend.
                    log.warning("Discord refused the PlayStation 5 platform tag; sending without it")
                    self.platform_ok = False
                    activity = {k: v for k, v in activity.items() if k != "platform"}
                    self.ipc.set_activity(activity)
                self.synced = True
                self.discord_down = False
                log.debug("presence %s", "updated" if self.desired else "cleared")
            except DiscordUnavailable:
                if not self.discord_down:
                    log.warning("Discord is not reachable (%s). Is it running? Will keep retrying.",
                                self.ipc.requested_path or "looked in the usual places")
                self.discord_down = True

    def _clear_game(self) -> None:
        self.title_id = None
        self.title = None
        self.started_at = None
        self.in_menu = False

    def close(self) -> None:
        self.ipc.close()


def build_activity(state: GameState, info: TitleInfo | None) -> dict:
    """In a game: the game's name as the title, "Playing on PlayStation 5" under it.

    The member list reads "Playing <game>".
    """
    game = info.name if info else state.title_id
    activity = {
        "type": 0,
        "name": game,
        "details": PLAYING_TEXT,
        # Tells Discord the activity is on a PS5. Experimental: only Discord's own
        # PlayStation integration is documented as using it.
        "platform": "ps5",
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": int(time.time()) - state.elapsed},
        "assets": {"small_image": CONSOLE_IMAGE, "small_text": CONSOLE_NAME},
    }
    if info and info.image_url:
        activity["assets"]["large_image"] = info.image_url
        activity["assets"]["large_text"] = game
    else:
        # No artwork: put the console logo in the big slot instead.
        activity["assets"] = {"large_image": CONSOLE_IMAGE, "large_text": CONSOLE_NAME}

    log.debug("built activity: %s", activity)
    return activity


def build_menu_activity(since: int) -> dict:
    """On the home screen: "Playing PlayStation 5 / Browsing the menu"."""
    activity = {
        "type": 0,
        "name": CONSOLE_NAME,
        "details": MENU_TEXT,
        "status_display_type": SHOW_NAME,
        "timestamps": {"start": since},
        "assets": {"large_image": CONSOLE_IMAGE, "large_text": CONSOLE_NAME},
    }
    log.debug("built menu activity: %s", activity)
    return activity


def valid_ipv4(ip_str: str) -> str:
    """For argparse validation"""
    try:
        ip = ipaddress.ip_address(ip_str)
    except ValueError:
        raise argparse.ArgumentTypeError(f"'{ip_str}' is not a valid IPv4 address.") from None
    if ip.version != 4:
        raise argparse.ArgumentTypeError(f"'{ip_str}' is an IPv6 address, expected IPv4.")
    return ip_str


def positive_seconds(value: str) -> float:
    """For argparse validation"""
    try:
        seconds = float(value)
    except ValueError:
        raise argparse.ArgumentTypeError(f"'{value}' is not a number.") from None
    if seconds <= 0:
        raise argparse.ArgumentTypeError("the interval must be greater than 0.")
    return seconds


def main():
    parser = argparse.ArgumentParser(
        prog='presence5',
        description='A Discord Rich Presence client for PlayStation 5 game activity display'
    )

    parser.add_argument('ps5_ip', type=valid_ipv4, help="Target PS5 IP Address (e.g, 192.168.1.1)")
    parser.add_argument('--discord', '-d', default=None, metavar='PATH',
                        help="Path to Discord's IPC socket or pipe, if auto-detection fails "
                             f"(usually {default_discord_path()})".replace('%', '%%'))
    parser.add_argument('--interval', '-i', type=positive_seconds, default=5,
                        help="Activity refresh interval in seconds (default: %(default)s)")
    parser.add_argument('--no-menu', action='store_true',
                        help="Show nothing on Discord while the console is on the home screen")
    parser.add_argument('--sgdb-key', default=os.environ.get("SGDB_API_KEY"), metavar='KEY',
                        help="SteamGridDB API key, for game artwork (or set SGDB_API_KEY)")
    parser.add_argument('--art', choices=ART_KINDS, default="logo",
                        help="Which SteamGridDB picture to show (default: %(default)s)")
    parser.add_argument('--verbose', '-v', action='store_true', help="Enable verbose logging")

    args = parser.parse_args()

    logging.basicConfig(
        level=logging.DEBUG if args.verbose else logging.INFO,
        format="%(asctime)s %(levelname)s %(name)s: %(message)s",
        datefmt="%H:%M:%S",
    )

    client = PresenceClient(args.ps5_ip, PAYLOAD_PORT, args.discord,
                            show_menu=not args.no_menu, sgdb_key=args.sgdb_key, art_kind=args.art)
    try:
        while True:
            client.step()
            time.sleep(args.interval)
    except KeyboardInterrupt:
        log.info("stopping")
    finally:
        client.close()


if __name__ == "__main__":
    main()

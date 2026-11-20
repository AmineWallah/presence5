"""ProsperoEden, the Eden emulator port for PS5
(https://github.com/cualquiercosa327/ProsperoEden).

To the console every game runs inside ProsperoEden's own title ID, so the
payload's usual answer is only "ProsperoEden is running". ProsperoEden has no
network API, but it writes a session log and remembers the last game it
started; the payload reads both (its EDEN command) and this module turns the
answer into a game name and a cover.
"""
import logging
import re
from dataclasses import dataclass

from ps5 import fetch_raw

log = logging.getLogger(__name__)

APP_NAME = "ProsperoEden"
TITLE_ID = "PPSA99008"
ICON_URL = "https://raw.githubusercontent.com/cualquiercosa327/ProsperoEden/main/sce_sys/icon0.png"
MENU_TEXT = "Browsing the library"
# Game icons by program ID, as other presence tools use them.
ICON_BY_ID = "https://tinfoil.media/ti/{program_id}/512/512/"


def is_eden(title_id: str | None) -> bool:
    return title_id == TITLE_ID


@dataclass(frozen=True)
class EdenState:
    in_game: bool
    file: str | None = None        # the ROM's file name
    title: str | None = None       # the game's name, from the file name
    program_id: str | None = None  # "0100ABCD12345000", when the file name carries it
    age: int | None = None         # seconds since the game was started


_PROGRAM_ID = re.compile(r"\[(01[0-9A-Fa-f]{14})\]")
_EXTENSION = re.compile(r"\.(nsp|xci|nsz|xcz|nro)$", re.I)
_TAGS = re.compile(r"\s*[\(\[][^\)\]]*[\)\]]\s*$")


def parse_rom_name(filename: str) -> tuple[str, str | None]:
    """('Sample Quest', '0100ABCD12345000') from 'Sample Quest [0100ABCD12345000][v0].nsp'."""
    found = _PROGRAM_ID.search(filename)
    program_id = found.group(1).upper() if found else None
    title = _EXTENSION.sub("", filename.strip())
    if title.startswith("[Game] "):
        title = title[7:]
    while True:  # "[id]", "[v0]", "(USA)" and the like at the end
        stripped = _TAGS.sub("", title)
        if stripped == title or not stripped.strip():
            break
        title = stripped
    if "_" in title and " " not in title:
        title = title.replace("_", " ")
    title = re.sub(r"\s+", " ", title).strip()
    return title or filename, program_id


def fetch_eden(host: str, port: int = 8000) -> EdenState | None:
    """What ProsperoEden is doing. None when the payload can't tell: it is an
    older payload, or ProsperoEden's log isn't where it is expected."""
    data = fetch_raw(host, "EDEN", port, timeout=5)
    state, last, age = None, None, None
    for line in data.splitlines()[1:]:  # the first line is the usual state line
        key, _, value = line.partition(" ")
        value = value.strip()
        if key == "STATE":
            state = value
        elif key == "LAST" and value:
            last = value
        elif key == "AGE" and value.isdigit():
            age = int(value)
    log.debug("EDEN reply: %r", data)
    if state not in ("game", "menu"):
        return None
    if state == "game" and last:
        title, program_id = parse_rom_name(last)
        return EdenState(True, last, title, program_id, age)
    return EdenState(False)

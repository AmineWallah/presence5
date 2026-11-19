"""Movies, TV and the PS5's own system apps.

The console reports system apps by their NPXS title ID, which means nothing to
a person. This module names them, says which ones are for watching, and finds
a poster for a movie disc.
"""
import json
import logging
import re
import urllib.error
import urllib.parse
import urllib.request

log = logging.getLogger(__name__)

DISC_PLAYER = "NPXS40140"  # the Blu-ray / DVD player

# System apps the console can report as running. ("menu", text) shows like the
# home screen with that text; ("watch", name) is something being watched.
SYSTEM_APPS = {
    DISC_PLAYER: ("watch", "Blu-ray Disc Player"),
    "NPXS40075": ("watch", "Media Gallery"),
    "NPXS40053": ("menu", "Browsing TV & Video"),
    "NPXS40054": ("menu", "Browsing Music"),
    "NPXS40047": ("menu", "Browsing PlayStation Store"),
    "NPXS40037": ("menu", "Browsing PlayStation Plus"),
    "NPXS40063": ("menu", "Browsing Discover"),
    "NPXS40071": ("menu", "Browsing the Game Library"),
    "NPXS40139": ("menu", "Browsing the App Library"),
    "NPXS40056": ("menu", "Browsing All Apps"),
    "NPXS40008": ("menu", "In Settings"),
    "NPXS40074": ("menu", "Using Remote Play"),
    "NPXS40099": ("menu", "In Share Play"),
}


def system_app(title_id: str) -> tuple[str, str] | None:
    """(kind, text) for a system app; every NPXS title is one."""
    if title_id in SYSTEM_APPS:
        return SYSTEM_APPS[title_id]
    if title_id.startswith("NPXS"):
        return ("menu", "Browsing the menu")
    return None


# Store apps that are for watching or listening, matched by name.
WATCH_APPS = [
    "netflix", "youtube", "youtube tv", "disney+", "disney plus", "prime video", "amazon prime video",
    "crunchyroll", "max", "hbo max", "hulu", "apple tv", "plex", "twitch", "peacock",
    "paramount+", "tubi", "pluto tv", "funimation", "jellyfin", "emby", "vlc",
    "dazn", "espn", "britbox", "mubi", "rakuten tv", "now", "stan", "binge", "iplayer",
    "bbc iplayer", "itvx", "my5", "channel 4", "all 4", "crave", "viki", "hidive",
]
LISTEN_APPS = ["spotify", "apple music", "youtube music", "deezer", "tidal", "amazon music"]


def _norm(name: str) -> str:
    name = re.sub(r"[™®©]", "", name).casefold()
    return re.sub(r"\s+", " ", name).strip()


def app_kind(name: str) -> str:
    """'watch', 'listen' or 'play' for a store app's name."""
    n = _norm(name)
    for kind, names in (("listen", LISTEN_APPS), ("watch", WATCH_APPS)):
        for app in names:
            # "Netflix", "Netflix (PS5)", "Crunchyroll – Anime"; not "Max Payne"
            if n == app or re.match(re.escape(app) + r"\s*[:(–-]", n):
                return kind
    return "play"


# ---------------------------------------------------------------------------
# Disc titles and posters

_DISC_NOISE = re.compile(
    r"\s*([\[(]?\b(blu[- ]?ray|bd|uhd|4k( ultra hd)?|dvd|disc \d+|disk \d+|"
    r"feature film|digital copy)\b[\])]?)\s*",
    re.I)


_LABEL_TAIL = re.compile(r"(\s+(BD|BD25|BD50|BD66|BD100|UHD|US|USA|UK|EU|EUR|NA|DE|FR|"
                         r"DISC\s*\d|DISK\s*\d|D\d|WS|FS|R\d))+$", re.I)


def clean_label(label: str) -> str:
    """A volume name: 'THE_BACKROOMS_BD' -> 'THE BACKROOMS'."""
    name = re.sub(r"[_.]+", " ", label).strip()
    return _LABEL_TAIL.sub("", name).strip() or name


def clean_disc_name(name: str) -> str:
    """'THE BACKROOMS &amp; [Blu-ray]' -> 'THE BACKROOMS &'."""
    name = (name.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", '"')
                .replace("&lt;", "<").replace("&gt;", ">"))
    name = _DISC_NOISE.sub(" ", name)
    name = re.sub(r"[\s:–-]+$", "", name)
    return re.sub(r"\s+", " ", name).strip() or name.strip()


def tidy_case(name: str) -> str:
    """Disc names are often all capitals: 'THE BACKROOMS' -> 'The Backrooms'."""
    if name.isupper():
        small = {"a", "an", "and", "of", "the", "in", "on", "at", "to", "for", "or"}
        words = name.lower().split()
        return " ".join(w if i and w in small else w[:1].upper() + w[1:]
                        for i, w in enumerate(words))
    return name


ITUNES_SEARCH = "https://itunes.apple.com/search"


def _itunes(term: str, media: str, entity: str) -> list[dict]:
    query = urllib.parse.urlencode({"term": term, "media": media, "entity": entity, "limit": 10})
    try:
        with urllib.request.urlopen(f"{ITUNES_SEARCH}?{query}", timeout=6) as resp:
            return json.load(resp).get("results", [])
    except (urllib.error.URLError, OSError, ValueError) as e:
        log.debug("poster search failed: %s", e)
        return []


def find_poster(name: str) -> tuple[str, str] | None:
    """(official title, poster URL) for a movie or TV season, from Apple's catalogue.

    No key is needed. Posters come back at 100px; the same address serves
    any size, so 600px is asked for.
    """
    if not name:
        return None
    season = re.search(r"\b(season|series)\s*(\d+)", name, re.I)
    base = re.sub(r"[\s:–-]*\b(season|series)\s*\d+.*$", "", name, flags=re.I).strip() or name
    searches = ([("tvShow", "tvSeason", "collectionName")] if season else []) + \
               [("movie", "movie", "trackName"), ("tvShow", "tvSeason", "collectionName")]
    want = _norm(base)
    for media, entity, field in searches:
        results = [r for r in _itunes(base, media, entity) if r.get("artworkUrl100")]
        if not results:
            continue
        exact = [r for r in results if _norm(r.get(field, "")).startswith(want)]
        if season:
            numbered = [r for r in exact or results
                        if re.search(rf"\bseason {season.group(2)}\b", r.get(field, ""), re.I)]
            exact = numbered or exact
        if media == "movie" and not exact:
            continue  # a loose movie match is worse than trying TV
        best = (exact or results)[0]
        art = best["artworkUrl100"].replace("100x100bb", "600x600bb")
        log.info("poster for %r: %s (%s)", name, best.get(field), media)
        return best.get(field) or name, art
    found = wikipedia_poster(base)
    if found:
        return found
    log.info("no poster found for %r", name)
    return None


WIKI_API = "https://en.wikipedia.org/w/api.php"
_SCREEN = re.compile(r"\b(film|movie|television|tv series|miniseries|series|anime|documentary)\b", re.I)


def wikipedia_poster(name: str) -> tuple[str, str] | None:
    """(page title, poster URL) from the Wikipedia article about the film or show.

    Catches what the iTunes catalogue doesn't have, such as films not on sale
    there yet. The article's lead image is normally its poster.
    """
    query = urllib.parse.urlencode({
        "action": "query", "format": "json", "formatversion": 2,
        "generator": "search", "gsrsearch": f"{name} film OR series", "gsrlimit": 8,
        "prop": "pageimages|description", "piprop": "thumbnail", "pithumbsize": 600, "pilicense": "any",
    })
    req = urllib.request.Request(f"{WIKI_API}?{query}",
                                 headers={"User-Agent": "presence5 (Discord Rich Presence for PS5)"})
    try:
        with urllib.request.urlopen(req, timeout=6) as resp:
            pages = json.load(resp).get("query", {}).get("pages", [])
    except (urllib.error.URLError, OSError, ValueError) as e:
        log.debug("Wikipedia search failed: %s", e)
        return None
    want = _norm(name)
    for page in sorted(pages, key=lambda p: p.get("index", 99)):
        title = page.get("title", "")
        bare = _norm(re.sub(r"\s*\([^)]*\)$", "", title))  # "Backrooms (film)" -> "backrooms"
        thumb = page.get("thumbnail", {}).get("source")
        about = page.get("description", "") + " " + title
        if thumb and bare in (want, "the " + want, want.removeprefix("the ")) and _SCREEN.search(about):
            log.info("poster for %r: Wikipedia, %s", name, title)
            return title, thumb
    return None

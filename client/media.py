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
from dataclasses import dataclass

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
# Disc titles
#
# A Blu-ray names itself in its metadata file, or failing that in its volume
# label, and both are written for shelves rather than people:
#   "MARVEL STUDIOS' DEADPOOL AND WOLVERINE - Ultra HD™"
#   "Re:ZERO Starting Life in Another World S3 D1"
#   "TORADORA_D2"
# parse_disc_title() splits off the season, disc and volume numbers and the
# format words, leaving a name to look up. The poster lookup then gives the
# official title, which is what Discord shows.

@dataclass
class DiscTitle:
    name: str                  # cleaned name, for display when nothing better is found
    season: int | None = None
    disc: int | None = None
    volume: int | None = None

    @property
    def is_series(self) -> bool:
        return self.season is not None or self.disc is not None or self.volume is not None

    def detail(self) -> str:
        """'Season 3 · Disc 1'."""
        parts = []
        if self.season is not None:
            parts.append(f"Season {self.season}")
        if self.volume is not None:
            parts.append(f"Vol. {self.volume}")
        if self.disc is not None:
            parts.append(f"Disc {self.disc}")
        return " · ".join(parts)


_WORD_NUMBERS = {"one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6,
                 "seven": 7, "eight": 8, "nine": 9, "ten": 10}
_NUM = r"(\d{1,2}|one|two|three|four|five|six|seven|eight|nine|ten)"

_SEASON = re.compile(rf"\b(?:season|series|saison|staffel|s)\s*0*{_NUM}\b", re.I)
_DISC = re.compile(rf"\b(?:disc|disk|dvd|d)\s*0*{_NUM}\b", re.I)
_VOLUME = re.compile(rf"\b(?:volume|vol\.?)\s*0*{_NUM}\b", re.I)
_ORDINALS = {"first": 1, "second": 2, "third": 3, "fourth": 4, "fifth": 5, "sixth": 6,
             "seventh": 7, "eighth": 8, "ninth": 9, "tenth": 10, "final": None}
# "The Complete First Season", "Season One - Complete"
_ORDINAL_SEASON = re.compile(r"\b(?:the\s+)?(?:complete\s+)?(first|second|third|fourth|fifth|sixth|seventh|"
                             r"eighth|ninth|tenth)\s+(?:season|series)\b(?:\s*[-:]?\s*complete)?", re.I)
_OF_TOTAL = re.compile(r"\s*(?:of|/)\s*\d{1,2}\b", re.I)  # "Disc 1 of 3"

_FORMAT_NOISE = re.compile(
    r"[\[(]?\b(?:4k\s*)?(?:ultra\s*hd|uhd)(?:\s*blu[- ]?ray)?\b[\])]?|"
    r"[\[(]?\bblu[- ]?ray(?:\s*disc)?\b[\])]?|"
    r"[\[(]?\b(?:bd|bd25|bd50|bd66|bd100|dvd|hdr10\+?|dolby vision|digital copy|"
    r"feature film|bonus disc|special features|steelbook)\b[\])]?",
    re.I)
# Edition words: they're on the box, not in the databases.
_EDITION = re.compile(
    r"[\[(]?\b(?:the\s+)?(?:\d+(?:st|nd|rd|th)\s+anniv(?:ersary)?(?:\s+edition)?|anniv(?:ersary)?\s+edition|"
    r"\d+(?:st|nd|rd|th)|anniv|"
    r"(?:special|collector'?s|limited|deluxe|ultimate|definitive|remastered|restored|criterion|"
    r"extended|unrated|theatrical|director'?s cut|final cut|anniversary|steelbook|premium|"
    r"standard|digital)\s+(?:edition|cut|collection|version)|"
    r"director'?s cut|extended cut|unrated cut|theatrical cut|final cut)\b[\])]?",
    re.I)
# Names some discs carry instead of a title.
_GENERIC = {"", "blu ray", "bluray", "blu ray disc", "bd", "bd rom", "bdrom", "bdmv", "disc", "disc 1",
            "title", "untitled", "no title", "movie", "feature", "main feature", "video", "dvd",
            "volume", "vol", "new volume", "label", "disc title", "title name", "uhd", "4k"}


def is_generic(name: str | None) -> bool:
    """True for names that aren't a title at all: '.', 'BLU-RAY', 'DISC1'."""
    if not name:
        return True
    key = re.sub(r"[^a-z0-9]+", " ", _unescape(name).casefold()).strip()
    letters = sum(c.isalpha() for c in key)
    return letters < 2 or key in _GENERIC or re.fullmatch(r"(disc|disk|volume|vol|bd|dvd)\s*\d*", key) is not None


# Studio names put in front of the title on the box.
_STUDIO_PREFIX = re.compile(
    r"^(?:marvel studios'?|marvel's|disney\s*[•·-]?\s*pixar'?s?|pixar'?s|dreamworks'?|"
    r"walt disney'?s|disney'?s|lucasfilm'?s?|a24'?s?|universal pictures'?|warner bros\.?'?)\s+",
    re.I)
_LABEL_TAIL = re.compile(r"(\s+(US|USA|UK|EU|EUR|NA|DE|FR|JP|WS|FS|R\d))+$", re.I)


def _number(text: str) -> int:
    text = text.lower()
    return _WORD_NUMBERS.get(text) or int(text)


def _unescape(name: str) -> str:
    return (name.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", '"')
                .replace("&lt;", "<").replace("&gt;", ">").replace("&#39;", "'"))


def parse_disc_title(raw: str, from_label: bool = False) -> DiscTitle:
    name = _unescape(raw)
    name = re.sub(r"[™®©]", "", name)
    if from_label:
        name = re.sub(r"[_.]+", " ", name)

    found = {}
    m = _ORDINAL_SEASON.search(name)
    if m:
        found["season"] = _ORDINALS[m.group(1).lower()]
        name = name[:m.start()] + " " + name[m.end():]
    for key, pattern in (("disc", _DISC), ("season", _SEASON), ("volume", _VOLUME)):
        match = None
        for m in pattern.finditer(name):
            match = m  # the last one: "S3 D1" has its numbers at the end
        if match:
            # A lone "S"/"D" only counts next to the end or another marker,
            # so "D Gray-man" or "S Club" stay intact.
            if key in found:
                continue
            short = re.match(r"(?i)[sd]\s*\d", match.group(0)) is not None
            if short and match.end() < len(name.rstrip()) - 4 and key != "season":
                continue
            found[key] = _number(match.group(1))
            name = name[:match.start()] + " " + _OF_TOTAL.sub("", name[match.end():], count=1)

    name = _FORMAT_NOISE.sub(" ", name)
    name = _EDITION.sub(" ", name)
    if from_label:
        name = _LABEL_TAIL.sub("", name)
    name = _STUDIO_PREFIX.sub("", name.strip())
    name = re.sub(r"\(\s*\)|\[\s*\]", " ", name)
    name = re.sub(r"[\s:–—,-]+$", "", name)     # separators left at the end
    name = re.sub(r"^[\s:–—,-]+", "", name)
    name = re.sub(r"\s+", " ", name).strip() or _unescape(raw).strip()
    return DiscTitle(tidy_case(name), found.get("season"), found.get("disc"), found.get("volume"))


def tidy_case(name: str) -> str:
    """Disc names are often all capitals: 'THE BACKROOMS' -> 'The Backrooms'."""
    letters = [c for c in name if c.isalpha()]
    if letters and all(c.isupper() for c in letters):
        small = {"a", "an", "and", "of", "the", "in", "on", "at", "to", "for", "or", "vs"}
        words = name.lower().split()
        roman = re.compile(r"^(i{1,3}|iv|v|vi{1,3}|ix|x)[:.,!?]*$")
        return " ".join(w.upper() if roman.match(w) else
                        w if i and w in small else w[:1].upper() + w[1:]
                        for i, w in enumerate(words))
    return name


# ---------------------------------------------------------------------------
# Posters
#
# Tried in order, the first confident match wins:
#   1. TMDB, if a key is set: the biggest film and TV database, season posters too.
#   2. Cinemeta (Stremio's IMDb-based catalogue): no key, films and series.
#   3. Apple's iTunes catalogue: no key.
#   4. Wikipedia: the article's lead image, for anything the others lack.

@dataclass
class Poster:
    title: str   # the official title
    url: str
    source: str


def _key(name: str) -> str:
    """For comparing titles: 'Deadpool & Wolverine' == 'DEADPOOL AND WOLVERINE'."""
    name = _unescape(name).casefold().replace("&", " and ")
    name = re.sub(r"[™®©'’`]", "", name)
    name = re.sub(r"[^\w]+", " ", name)
    name = re.sub(r"^(the|a|an) ", "", name.strip())
    return re.sub(r"\s+", " ", name).strip()


def same_title(found: str, wanted: str) -> bool:
    a, b = _key(found), _key(wanted)
    if not a or not b:
        return False
    if a == b or a.replace(" ", "") == b.replace(" ", ""):  # "FIGHTCLUB" labels
        return True
    # "Re:ZERO -Starting Life in Another World-" vs "Re:ZERO", or a subtitle on one side.
    short, long_ = sorted((a, b), key=len)
    return long_.startswith(short + " ") and len(short) >= max(4, len(long_) * 0.4)


_UA = {"User-Agent": "presence5 (Discord Rich Presence for PS5)"}


def _get_json(url: str, headers: dict | None = None, body: dict | None = None,
              key_errors: bool = False):
    data = json.dumps(body).encode() if body is not None else None
    hdrs = {**_UA, **(headers or {})}
    if data is not None:
        hdrs["Content-Type"] = "application/json"
        hdrs["Accept"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=hdrs)
    try:
        with urllib.request.urlopen(req, timeout=6) as resp:
            return json.load(resp)
    except urllib.error.HTTPError as e:
        log.debug("%s: HTTP %s", url.split("?")[0], e.code)
        if key_errors and e.code in (401, 403):
            raise PosterKeyError() from None
    except (urllib.error.URLError, OSError, ValueError) as e:
        log.debug("%s: %s", url.split("?")[0], e)
    return None


class PosterKeyError(Exception):
    pass


TMDB_API = "https://api.themoviedb.org/3"
TMDB_IMAGE = "https://image.tmdb.org/t/p/w500"


def _tmdb_auth(key: str) -> tuple[dict, dict]:
    # A v4 "read access token" is long and goes in a header; a v3 key is a parameter.
    return ({"Authorization": f"Bearer {key}"}, {}) if len(key) > 40 else ({}, {"api_key": key})


def _tmdb_search(title: DiscTitle, key: str, kind: str) -> dict | None:
    headers, auth = _tmdb_auth(key)
    query = urllib.parse.urlencode({"query": title.name, "include_adult": "false", **auth})
    data = _get_json(f"{TMDB_API}/search/{kind}?{query}", headers, key_errors=True) or {}
    for r in data.get("results", [])[:8]:
        found = r.get("title") or r.get("name") or ""
        alt = r.get("original_title") or r.get("original_name") or ""
        if same_title(found, title.name) or same_title(alt, title.name):
            return r
    return None


def tmdb_season_poster(title: DiscTitle, key: str) -> Poster | None:
    show = _tmdb_search(title, key, "tv")
    if not show:
        return None
    headers, auth = _tmdb_auth(key)
    q = urllib.parse.urlencode(auth)
    season = _get_json(f"{TMDB_API}/tv/{show['id']}/season/{title.season}?{q}", headers) or {}
    if season.get("poster_path"):
        return Poster(show.get("name") or title.name, TMDB_IMAGE + season["poster_path"], "TMDB season")
    return None


def tmdb_poster(title: DiscTitle, key: str) -> Poster | None:
    for kind in (("tv", "movie") if title.is_series else ("movie", "tv")):
        r = _tmdb_search(title, key, kind)
        if r and r.get("poster_path"):
            return Poster(r.get("title") or r.get("name") or title.name,
                          TMDB_IMAGE + r["poster_path"], "TMDB")
    return None


ANILIST = "https://graphql.anilist.co"
_ANILIST_QUERY = """query ($q: String) { Page(perPage: 15) { media(search: $q, type: ANIME) {
  title { romaji english } synonyms format coverImage { extraLarge large } } } }"""
# "Season 3", "3rd Season", "Part 2" (a split season), roman numerals: what AniList puts after the name.
_ANIME_SEASON = re.compile(r"\b(?:season\s*(\d+)|(\d+)(?:st|nd|rd|th)\s+season)\b", re.I)


def _anime_season(name: str) -> int | None:
    m = _ANIME_SEASON.search(name)
    return int(m.group(1) or m.group(2)) if m else None


def _strip_anime_season(name: str) -> str:
    stripped = _ANIME_SEASON.sub(" ", name)
    stripped = re.sub(r"\b(part|cour)\s*\d+\b", " ", stripped, flags=re.I)
    if stripped == name:
        return name.strip()
    return re.sub(r"[\s:–]+$", "", stripped).strip()


def anilist_season_poster(title: DiscTitle) -> Poster | None:
    """Anime list each season as its own entry, with its own cover."""
    results = []
    for q in (f"{title.name} season {title.season}", title.name):
        data = _get_json(ANILIST, body={"query": _ANILIST_QUERY, "variables": {"q": q}}) or {}
        results = (data.get("data") or {}).get("Page", {}).get("media", []) or []
        if results:
            break
    for media in results:
        if media.get("format") not in ("TV", "TV_SHORT", "ONA", None):
            continue
        names = [n for n in (media["title"].get("english"), media["title"].get("romaji"))
                 if n] + (media.get("synonyms") or [])
        for n in names:
            number = _anime_season(n) or 1
            if number == title.season and same_title(_strip_anime_season(n), title.name):
                cover = media.get("coverImage") or {}
                url = cover.get("extraLarge") or cover.get("large")
                if url:
                    shown = _strip_anime_season(media["title"].get("english") or media["title"]["romaji"])
                    return Poster(shown, url, "AniList")
    return None


TVMAZE = "https://api.tvmaze.com"


def tvmaze_season_poster(title: DiscTitle) -> Poster | None:
    q = urllib.parse.urlencode({"q": title.name})
    shows = _get_json(f"{TVMAZE}/search/shows?{q}") or []
    for entry in shows[:5]:
        show = entry.get("show") or {}
        if not same_title(show.get("name", ""), title.name):
            continue
        seasons = _get_json(f"{TVMAZE}/shows/{show['id']}/seasons") or []
        for season in seasons:
            image = season.get("image") or {}
            if season.get("number") == title.season and (image.get("original") or image.get("medium")):
                return Poster(show["name"], image.get("original") or image["medium"], "TVmaze season")
        return None
    return None


CINEMETA = "https://v3-cinemeta.strem.io/catalog/{kind}/top/search={query}.json"


def cinemeta_poster(title: DiscTitle) -> Poster | None:
    kinds = ("series", "movie") if title.is_series else ("movie", "series")
    for kind in kinds:
        url = CINEMETA.format(kind=kind, query=urllib.parse.quote(title.name))
        data = _get_json(url) or {}
        for meta in data.get("metas", [])[:8]:
            if same_title(meta.get("name", ""), title.name) and meta.get("poster"):
                poster = meta["poster"].replace("/poster/small/", "/poster/medium/")
                return Poster(meta["name"], poster, "Cinemeta")
    return None


ITUNES_SEARCH = "https://itunes.apple.com/search"


def itunes_season_poster(title: DiscTitle) -> Poster | None:
    return itunes_poster(title, exact_season=True)


def itunes_poster(title: DiscTitle, exact_season: bool = False) -> Poster | None:
    searches = [("tvShow", "tvSeason", "collectionName"), ("movie", "movie", "trackName")]
    if exact_season:
        searches = searches[:1]
    elif not title.is_series:
        searches.reverse()
    for media, entity, field in searches:
        query = urllib.parse.urlencode({"term": title.name, "media": media, "entity": entity, "limit": 10})
        data = _get_json(f"{ITUNES_SEARCH}?{query}") or {}
        results = [r for r in data.get("results", [])
                   if r.get("artworkUrl100") and same_title(
                       re.sub(r",?\s*(season|series)\s*\d+.*$", "", r.get(field, ""), flags=re.I),
                       title.name)]
        if title.season is not None:
            numbered = [r for r in results
                        if re.search(rf"\bseason {title.season}\b", r.get(field, ""), re.I)]
            results = numbered if exact_season else (numbered or results)
        if results:
            best = results[0]
            name = re.sub(r",?\s*(season|series)\s*\d+.*$", "", best.get(field, ""), flags=re.I)
            return Poster(name or title.name, best["artworkUrl100"].replace("100x100bb", "600x600bb"),
                          "iTunes")
    return None


WIKI_API = "https://en.wikipedia.org/w/api.php"
_SCREEN = re.compile(r"\b(film|movie|television|tv series|miniseries|series|anime|documentary)\b", re.I)


def wikipedia_poster(title: DiscTitle) -> Poster | None:
    query = urllib.parse.urlencode({
        "action": "query", "format": "json", "formatversion": 2,
        "generator": "search", "gsrsearch": f"{title.name} film OR series", "gsrlimit": 8,
        "prop": "pageimages|description", "piprop": "thumbnail", "pithumbsize": 600,
        "pilicense": "any",
    })
    pages = (_get_json(f"{WIKI_API}?{query}") or {}).get("query", {}).get("pages", [])
    for page in sorted(pages, key=lambda p: p.get("index", 99)):
        name = re.sub(r"\s*\([^)]*\)$", "", page.get("title", ""))  # "Backrooms (film)"
        thumb = page.get("thumbnail", {}).get("source")
        about = page.get("description", "") + " " + page.get("title", "")
        if thumb and _key(name) == _key(title.name) and _SCREEN.search(about):
            return Poster(name, thumb, "Wikipedia")
    return None


def find_poster(title: DiscTitle, tmdb_key: str | None = None) -> Poster | None:
    """The poster for a disc: for a series with a season number, that season's
    poster, from whichever source has one; otherwise (or if none does) the
    film's or show's own poster."""
    stages = []
    if title.season is not None:
        season = []
        if tmdb_key:
            season.append(lambda t: tmdb_season_poster(t, tmdb_key))
        season += [anilist_season_poster, tvmaze_season_poster, itunes_season_poster]
        stages.append(season)
    show = []
    if tmdb_key:
        show.append(lambda t: tmdb_poster(t, tmdb_key))
    show += [cinemeta_poster, itunes_poster, wikipedia_poster]
    stages.append(show)
    for stage in stages:
        for source in stage:
            try:
                found = source(title)
            except PosterKeyError:
                log.warning("TMDB refused the key; check it in the settings")
                continue
            except Exception as e:  # one broken source mustn't stop the others
                log.debug("poster source failed: %r", e)
                continue
            if found:
                log.info("poster for %r: %s (%s)", title.name, found.title, found.source)
                return found
    log.info("no poster found for %r", title.name)
    return None

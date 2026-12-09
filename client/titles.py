import hashlib
import hmac
import html
import json
import logging
import re
import sys
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from difflib import SequenceMatcher

log = logging.getLogger(__name__)

# Store cover image, addressed by the content ID found in param.json.
STORE_IMAGE_URL = (
    "https://commerce1.api.np.km.playstation.net/store/api/ps4/"
    "00_09_000/container/{country}/{language}/19/{content_id}/image"
)

# A game is only listed in the stores of its own region, and the first two
# letters of the content ID say which region that is. Asking the wrong store
# gives a 404, so the matching stores are tried first.
REGION_STORES = {
    "UP": [("US", "en")],                               # Americas
    "EP": [("GB", "en"), ("DE", "de"), ("FR", "fr")],   # Europe
    "JP": [("JP", "ja")],                               # Japan
    "HP": [("HK", "en")],                               # Asia
    "KP": [("KR", "ko")],                               # Korea
}
# Tried afterwards, in case the prefix is unknown or its own store says no.
FALLBACK_STORES = [("US", "en"), ("GB", "en"), ("JP", "ja"), ("HK", "en")]

# Title metadata service. The URL carries an HMAC-SHA1 signature of the ID.
# The key is public and used by several open-source projects.
TMDB_KEY = bytes.fromhex(
    "F5DE66D2680E255B2DF79E74F890EBF349262F618BCAE2A9ACCDEE5156CE8DF2"
    "CDF2D48C71173CDC2594465B87405D197CF1AED3B7E9671EEB56CA6753C2E6B0"
)
TMDB_URL = "https://tmdb.np.dl.playstation.net/tmdb2/{signed_id}_{signature}/{signed_id}.json"

# Community title databases, used when Sony's services have no cover or no
# name. PROSPEROPatches lists PS5 games and its sister site ORBISPatches lists
# PS4 games. Both serve one page per title ID, with the name in <title> and
# the game's icon on their CDN.
PATCH_SITES = {
    "PPSA": "prosperopatches",  # PS5
    "CUSA": "orbispatches",     # PS4
}
PATCH_SITE_URL = "https://{site}.com/{title_id}"
TITLE_ID_RE = re.compile(r"[A-Z]{4}\d{5}")
TITLE_TAG_RE = re.compile(r"<title[^>]*>(.*?)</title>", re.IGNORECASE | re.DOTALL)
MAX_PAGE_BYTES = 1024 * 1024  # title pages are ~30 KB

# The same game gets a separate title ID in each region, and the sites do not
# always have an icon for every one of them. Searching by name finds the other
# regions' entries. Results whose name is less similar than this are ignored.
SEARCH_URL = "https://{site}.com/api/internal/search?term={term}"
NAME_MATCH_THRESHOLD = 0.85

# The sites sit behind a CDN that tends to turn away urllib's default agent.
USER_AGENT = "Mozilla/5.0 (compatible; presence5; +https://github.com/AmineWallah/presence5)"


@dataclass
class TitleInfo:
    name: str
    image_url: str | None


def title_from_param(param: dict, with_image: bool = True) -> TitleInfo | None:
    """with_image=False skips the store lookup; the caller can do it later with
    store_image_for(param) if no better picture turns up."""
    if not isinstance(param, dict):
        return None

    localized = param.get("localizedParameters", {})
    language = localized.get("defaultLanguage")
    name = localized.get(language, {}).get("titleName")
    if not name:
        return None

    image_url = store_image_for(param) if with_image else None
    return TitleInfo(name=name, image_url=image_url)


def store_image_for(param: dict) -> str | None:
    content_id = param.get("contentId") if isinstance(param, dict) else None
    return find_store_image(content_id) if content_id else None


def store_image_candidates(content_id: str) -> list[str]:
    stores = REGION_STORES.get(content_id[:2].upper(), []) + FALLBACK_STORES
    urls = []
    for country, language in stores:
        url = STORE_IMAGE_URL.format(country=country, language=language, content_id=content_id)
        if url not in urls:
            urls.append(url)
    return urls


def find_store_image(content_id: str) -> str | None:
    for url in store_image_candidates(content_id):
        try:
            # Opening the URL is enough: a missing cover raises HTTPError.
            with urllib.request.urlopen(url, timeout=5):
                log.debug("cover found at %s", url)
                return url
        except urllib.error.HTTPError as e:
            log.debug("no cover at %s (HTTP %s)", url, e.code)
        except (OSError, ValueError) as e:
            # Not a "this store doesn't have it" answer but a network problem,
            # so the other stores would fail the same way.
            log.debug("could not check covers for %s: %r", content_id, e)
            return None

    log.info("no store cover found for %s", content_id)
    return None


def tmdb_url(title_id: str) -> str:
    signed_id = f"{title_id}_00"
    signature = hmac.new(TMDB_KEY, signed_id.encode(), hashlib.sha1).hexdigest().upper()
    return TMDB_URL.format(signed_id=signed_id, signature=signature)


def lookup_ps4_title(title_id: str) -> TitleInfo | None:
    url = tmdb_url(title_id)
    try:
        with urllib.request.urlopen(url, timeout=5) as response:
            data = json.load(response)

        name = data["names"][0]["name"]

        image_url = None
        icons = data.get("icons") or []
        if icons and icons[0].get("icon"):
            # The service returns http:// links; the same host serves https.
            image_url = icons[0]["icon"].replace("http://", "https://", 1)

    except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError) as e:
        log.debug("metadata lookup failed for %s: %r", title_id, e)
        return None

    if not name:
        return None
    return TitleInfo(name=name, image_url=image_url)


def patch_site_for(title_id: str) -> str | None:
    """The site that lists this title, or None for IDs neither site covers
    (homebrew, system apps)."""
    if not TITLE_ID_RE.fullmatch(title_id):
        return None
    return PATCH_SITES.get(title_id[:4])


def name_from_page(page: str, title_id: str, site: str) -> str | None:
    match = TITLE_TAG_RE.search(page)
    if not match:
        return None
    # A game page reads "PPSA01467: Marvel's Spider-Man Remastered | PROSPEROPatches.com".
    # Anything without the ID in front is the site's own page, not a game.
    text = " ".join(html.unescape(match.group(1)).split())
    prefix = f"{title_id}:"
    if not text.upper().startswith(prefix):
        return None
    name = text[len(prefix):]

    for separator in (" | ", " - "):
        cut = name.rfind(separator)
        if cut != -1 and name[cut + len(separator):].lower().startswith(site):
            name = name[:cut]
    return name.strip() or None


def icon_from_page(page: str, title_id: str, site: str) -> str | None:
    # e.g. https://cdn.prosperopatches.com/titles/PPSA01467_ab12/icon0.webp
    # Only the site's own CDN and this title's folder are accepted.
    pattern = rf"https://cdn\.{site}\.com/titles/{title_id}_[^\"'\s<>()]*/icon0\.[A-Za-z]+"
    match = re.search(pattern, page)
    return match.group(0) if match else None


def lookup_patch_site(title_id: str) -> TitleInfo | None:
    site = patch_site_for(title_id)
    if site is None:
        return None

    url = PATCH_SITE_URL.format(site=site, title_id=title_id)
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            page = response.read(MAX_PAGE_BYTES).decode("utf-8", errors="replace")
    except urllib.error.HTTPError as e:
        # 404 is the normal answer for a game the site does not know.
        log.debug("%s has no page for %s (HTTP %s)", site, title_id, e.code)
        return None
    except (OSError, ValueError) as e:
        log.debug("could not reach %s for %s: %r", site, title_id, e)
        return None

    name = name_from_page(page, title_id, site)
    image_url = icon_from_page(page, title_id, site)
    log.debug("%s: name %r, icon %s", site, name, image_url)
    if not name and not image_url:
        return None
    return TitleInfo(name=name or title_id, image_url=image_url)


def clean_name(name: str) -> str:
    """The name with trademark signs dropped, as typed into a search box."""
    # Signs first: NFKC would turn ™ into the letters "TM".
    name = unicodedata.normalize("NFKC", re.sub(r"[™®©]", " ", name))
    return " ".join(name.split())


def comparable_name(name: str) -> str:
    """The name reduced to lowercase words, for comparing two spellings."""
    return " ".join(re.sub(r"[\W_]+", " ", clean_name(name).casefold()).split())


def numerals(name: str) -> list[str]:
    """Numbers and Roman numerals in a comparable name. "grand theft auto v"
    and "grand theft auto vi" are 97% alike but different games."""
    return [word for word in name.split() if re.fullmatch(r"\d+|[ivx]+", word)]


def name_match(wanted: str, candidate: str) -> float:
    if numerals(wanted) != numerals(candidate):
        return 0.0
    return SequenceMatcher(None, wanted, candidate).ratio()


def search_patch_site(term: str, site: str) -> list[dict]:
    url = SEARCH_URL.format(site=site, term=urllib.parse.quote(term))
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            data = json.loads(response.read(MAX_PAGE_BYTES))
    except (OSError, ValueError) as e:
        log.debug("search on %s for %r failed: %r", site, term, e)
        return []

    results = data.get("results") if isinstance(data, dict) and data.get("success") else None
    if not isinstance(results, list):
        log.debug("search on %s for %r gave no results: %.200r", site, term, data)
        return []
    return [result for result in results if isinstance(result, dict)]


def find_icon_by_name(title_id: str, name: str) -> str | None:
    """The icon of the best-matching game with this name on the title ID's
    site, usually the same game listed under another region's title ID."""
    site = patch_site_for(title_id)
    if site is None or not name or TITLE_ID_RE.fullmatch(name):
        return None

    wanted = comparable_name(name)
    best_score, best_id, best_icon = 0.0, None, None
    for result in search_patch_site(clean_name(name), site):
        icon = result.get("icon")
        if isinstance(icon, str) and icon.startswith("//"):
            icon = "https:" + icon
        # Same rule as for title pages: only icons on the site's own CDN.
        if not isinstance(icon, str) or not re.fullmatch(
                rf"https://cdn\.{site}\.com/titles/[A-Z]{{4}}\d{{5}}_[^\"'\s<>()]*/icon0\.[A-Za-z]+", icon):
            continue

        score = name_match(wanted, comparable_name(str(result.get("name", ""))))
        log.debug("search result %s %r (%s), match %.2f",
                  result.get("titleid"), result.get("name"), result.get("region"), score)
        if score > best_score:
            best_score, best_id, best_icon = score, result.get("titleid"), icon

    if best_icon is None or best_score < NAME_MATCH_THRESHOLD:
        log.info("no game named like %r with an icon on %s", name, site)
        return None
    log.info("using the icon of %s for %s (name match %.2f)", best_id, title_id, best_score)
    return best_icon


if __name__ == "__main__":
    # Usage: titles.py [TITLE_ID] [NAME]
    logging.basicConfig(level=logging.DEBUG)
    test_id = sys.argv[1] if len(sys.argv) > 1 else "CUSA00900"
    print(tmdb_url(test_id))
    print(lookup_ps4_title(test_id))
    print(lookup_patch_site(test_id))
    if len(sys.argv) > 2:
        print(find_icon_by_name(test_id, sys.argv[2]))
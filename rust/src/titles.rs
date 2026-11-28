//! Game names and store covers.

use crate::http::{self, Fail};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha1::Sha1;

#[derive(Debug, Clone, PartialEq)]
pub struct TitleInfo {
    pub name: String,
    pub image_url: Option<String>,
}

/// Store cover image, addressed by the content ID found in param.json.
const STORE_IMAGE_URL: &str =
    "https://commerce1.api.np.km.playstation.net/store/api/ps4/00_09_000/container/{country}/{language}/19/{content_id}/image";

/// A game is only listed in the stores of its own region, and the first two
/// letters of the content ID say which region that is.
fn region_stores(prefix: &str) -> &'static [(&'static str, &'static str)] {
    match prefix {
        "UP" => &[("US", "en")],                              // Americas
        "EP" => &[("GB", "en"), ("DE", "de"), ("FR", "fr")],  // Europe
        "JP" => &[("JP", "ja")],                              // Japan
        "HP" => &[("HK", "en")],                              // Asia
        "KP" => &[("KR", "ko")],                              // Korea
        _ => &[],
    }
}
/// Tried afterwards, in case the prefix is unknown or its own store says no.
const FALLBACK_STORES: &[(&str, &str)] = &[("US", "en"), ("GB", "en"), ("JP", "ja"), ("HK", "en")];

/// Title metadata service key (public; used by several open-source projects).
const META_KEY: &str = "F5DE66D2680E255B2DF79E74F890EBF349262F618BCAE2A9ACCDEE5156CE8DF2\
CDF2D48C71173CDC2594465B87405D197CF1AED3B7E9671EEB56CA6753C2E6B0";
const META_URL: &str = "https://tmdb.np.dl.playstation.net/tmdb2/{signed_id}_{signature}/{signed_id}.json";

/// The game's name from its param.json.
pub fn title_from_param(param: &Value) -> Option<String> {
    let localized = param.get("localizedParameters")?;
    let language = localized.get("defaultLanguage")?.as_str()?;
    let name = localized.get(language)?.get("titleName")?.as_str()?;
    (!name.is_empty()).then(|| name.to_string())
}

pub fn store_image_for(param: &Value) -> Option<String> {
    http::s(param, "contentId").and_then(find_store_image)
}

pub fn store_image_candidates(content_id: &str) -> Vec<String> {
    let prefix: String = content_id.chars().take(2).collect::<String>().to_uppercase();
    let mut urls: Vec<String> = Vec::new();
    for (country, language) in region_stores(&prefix).iter().chain(FALLBACK_STORES) {
        let url = STORE_IMAGE_URL
            .replace("{country}", country)
            .replace("{language}", language)
            .replace("{content_id}", content_id);
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    urls
}

pub fn find_store_image(content_id: &str) -> Option<String> {
    for url in store_image_candidates(content_id) {
        match http::get(http::agent(), &url, &[], 5.0) {
            Ok(_) => {
                log::debug!("cover found at {url}");
                return Some(url);
            }
            Err(Fail::Status(code)) => log::debug!("no cover at {url} (HTTP {code})"),
            Err(Fail::Net(e)) => {
                // Not a "this store doesn't have it" answer but a network problem,
                // so the other stores would fail the same way.
                log::debug!("could not check covers for {content_id}: {e}");
                return None;
            }
        }
    }
    log::info!("no store cover found for {content_id}");
    None
}

fn hex_decode(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn meta_url(title_id: &str) -> String {
    let signed_id = format!("{title_id}_00");
    let mut mac = Hmac::<Sha1>::new_from_slice(&hex_decode(META_KEY)).expect("any key length works");
    mac.update(signed_id.as_bytes());
    let signature: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02X}")).collect();
    META_URL.replace("{signed_id}", &signed_id).replace("{signature}", &signature)
}

/// A PS4 game's name and icon from Sony's title metadata service.
pub fn lookup_ps4_title(title_id: &str) -> Option<TitleInfo> {
    let data = match http::get_json(&meta_url(title_id), &[], 5.0) {
        Ok(d) => d,
        Err(e) => {
            log::debug!("metadata lookup failed for {title_id}: {e}");
            return None;
        }
    };
    let name = data.get("names")?.get(0)?.get("name")?.as_str()?.to_string();
    if name.is_empty() {
        return None;
    }
    // The service returns http:// links; the same host serves https.
    let image_url = data
        .get("icons")
        .and_then(|i| i.get(0))
        .and_then(|i| http::s(i, "icon"))
        .map(|u| u.replacen("http://", "https://", 1));
    Some(TitleInfo { name, image_url })
}

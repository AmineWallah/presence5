//! Web requests.
//!
//! The certificates for secure connections are built into the program, so it
//! works the same on every Linux system and on Windows. Setting SSL_CERT_FILE
//! to a PEM bundle uses that bundle instead (for networks that inspect HTTPS).

use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use ureq::tls::{parse_pem, PemItem, RootCerts, TlsConfig};
use ureq::Agent;

// Some sites (the patch sites' CDN) turn away agents that don't look like a browser.
pub const USER_AGENT: &str = "Mozilla/5.0 (compatible; presence5; +https://github.com/AmineWallah/presence5)";

/// Why a request didn't give an answer.
#[derive(Debug)]
pub enum Fail {
    /// The server answered with this HTTP status (404 and so on).
    Status(u16),
    /// No answer: no connection, a timeout, a broken reply.
    Net(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fail::Status(code) => write!(f, "HTTP {code}"),
            Fail::Net(e) => write!(f, "{e}"),
        }
    }
}

static HTTPS_WARNED: AtomicBool = AtomicBool::new(false);

fn net_fail(e: ureq::Error) -> Fail {
    if let ureq::Error::StatusCode(code) = e {
        return Fail::Status(code);
    }
    let text = e.to_string();
    if text.to_lowercase().contains("certificate") && !HTTPS_WARNED.swap(true, Ordering::Relaxed) {
        log::warn!(
            "secure connections are failing ({text}): covers and logos can't be looked up. \
             If your network inspects HTTPS, set SSL_CERT_FILE to its certificate bundle."
        );
    }
    Fail::Net(text)
}

fn root_certs() -> RootCerts {
    if let Some(path) = std::env::var_os("SSL_CERT_FILE") {
        if let Ok(pem) = std::fs::read(&path) {
            let certs: Vec<_> = parse_pem(&pem)
                .filter_map(|item| match item {
                    Ok(PemItem::Certificate(cert)) => Some(cert.to_owned()),
                    _ => None,
                })
                .collect();
            if !certs.is_empty() {
                log::debug!("using {} certificates from SSL_CERT_FILE", certs.len());
                return RootCerts::Specific(Arc::new(certs));
            }
        }
    }
    RootCerts::WebPki
}

/// For the internet.
pub fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .tls_config(TlsConfig::builder().root_certs(root_certs()).build())
            .user_agent(USER_AGENT)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into()
    })
}

/// For the console on the home network: never through a proxy.
pub fn lan_agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            .proxy(None)
            .user_agent(USER_AGENT)
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .into()
    })
}

pub type Response = ureq::http::Response<ureq::Body>;

/// A GET request. Errors for any status that isn't a success.
pub fn get(agent: &Agent, url: &str, headers: &[(&str, &str)], timeout: f64) -> Result<Response, Fail> {
    let mut req = agent.get(url);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    req.config()
        .timeout_global(Some(Duration::from_secs_f64(timeout)))
        .build()
        .call()
        .map_err(net_fail)
}

pub fn head(url: &str, timeout: f64) -> Result<(), Fail> {
    agent()
        .head(url)
        .config()
        .timeout_global(Some(Duration::from_secs_f64(timeout)))
        .build()
        .call()
        .map(|_| ())
        .map_err(net_fail)
}

/// The most a JSON answer may be. Discord's game list is the big one (about 15 MB).
const JSON_LIMIT: u64 = 100 * 1024 * 1024;

pub fn read_json(mut resp: Response) -> Result<Value, Fail> {
    resp.body_mut()
        .with_config()
        .limit(JSON_LIMIT)
        .read_json::<Value>()
        .map_err(|e| Fail::Net(e.to_string()))
}

pub fn get_json(url: &str, headers: &[(&str, &str)], timeout: f64) -> Result<Value, Fail> {
    read_json(get(agent(), url, headers, timeout)?)
}

pub fn get_text(url: &str, headers: &[(&str, &str)], timeout: f64) -> Result<String, Fail> {
    let mut resp = get(agent(), url, headers, timeout)?;
    resp.body_mut()
        .with_config()
        .limit(JSON_LIMIT)
        .read_to_string()
        .map_err(|e| Fail::Net(e.to_string()))
}

pub fn post_json(url: &str, body: &Value, headers: &[(&str, &str)], timeout: f64) -> Result<Value, Fail> {
    let mut req = agent().post(url);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let resp = req
        .header("Accept", "application/json")
        .config()
        .timeout_global(Some(Duration::from_secs_f64(timeout)))
        .build()
        .send_json(body)
        .map_err(net_fail)?;
    read_json(resp)
}

/// True if the address serves an image, false if it doesn't, None if it
/// couldn't be checked (no connection, or secure connections failing).
pub fn image_online(url: &str) -> Option<bool> {
    // A small GET rather than HEAD: some image services refuse HEAD.
    match get(agent(), url, &[("Range", "bytes=0-1023")], 6.0) {
        Ok(resp) => {
            let kind = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            Some(kind.trim().to_lowercase().starts_with("image/"))
        }
        Err(Fail::Status(_)) => Some(false),
        Err(Fail::Net(_)) => None,
    }
}

// --- Building addresses ---------------------------------------------------------

fn encode(s: &str, safe: &str, plus: bool) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || "_.-~".contains(c) || safe.contains(c) {
            out.push(c);
        } else if plus && c == ' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Like Python's urllib.parse.quote(s, safe).
pub fn quote(s: &str, safe: &str) -> String {
    encode(s, safe, false)
}

/// Like Python's urllib.parse.urlencode: "a=1&b=two+words".
pub fn urlencode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k, "", true), encode(v, "", true)))
        .collect::<Vec<_>>()
        .join("&")
}

// --- Reading JSON like Python's dict.get ------------------------------------------

/// A string field, if it is a non-empty string.
pub fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|x| !x.is_empty())
}

/// Python truthiness of a JSON value.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// An array field, or an empty slice.
pub fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// A value as text for an address: numbers and strings.
pub fn id_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

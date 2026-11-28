//! Compares the Rust functions with the Python version's answers
//! (cases.json, made by test/parity/gen.py). Run with:
//!   PARITY_CASES=path/to/cases.json cargo test parity -- --nocapture

use crate::{artwork, discord_games, eden, media, ps5sx2};
use serde_json::{json, Value};

fn disc(t: &media::DiscTitle) -> Value {
    json!([t.name, t.season, t.disc, t.volume])
}

#[test]
fn parity() {
    let Ok(path) = std::env::var("PARITY_CASES") else { return };
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut total = 0;
    let mut check = |group: &str, input: String, got: Value, want: &Value| {
        total += 1;
        if &got != want {
            failures.push(format!("{group}: {input}\n    python: {want}\n    rust:   {got}"));
        }
    };
    let s = |v: &Value| v.as_str().map(String::from);
    for c in cases["parse"].as_array().unwrap() {
        let t = media::parse_disc_title(c[0].as_str().unwrap(), c[1].as_bool().unwrap());
        check("parse", format!("{} label={}", c[0], c[1]), disc(&t), &c[2]);
    }
    for c in cases["title_of_disc"].as_array().unwrap() {
        let (n, l) = (s(&c[0]), s(&c[1]));
        let got = media::title_of_disc(n.as_deref(), l.as_deref()).map(|t| disc(&t)).unwrap_or(Value::Null);
        check("title_of_disc", format!("{} + {}", c[0], c[1]), got, &c[2]);
    }
    for c in cases["generic"].as_array().unwrap() {
        check("generic", c[0].to_string(), json!(media::is_generic(c[0].as_str())), &c[1]);
    }
    for c in cases["score"].as_array().unwrap() {
        let got = media::match_score(c[0].as_str().unwrap(), c[1].as_str().unwrap());
        check("score", format!("{} vs {}", c[0], c[1]), json!(got), &c[2]);
    }
    for c in cases["key"].as_array().unwrap() {
        check("key", c[0].to_string(), json!(media::key(c[0].as_str().unwrap())), &c[1]);
    }
    for c in cases["tidy"].as_array().unwrap() {
        check("tidy", c[0].to_string(), json!(media::tidy_case(c[0].as_str().unwrap())), &c[1]);
    }
    for c in cases["kind"].as_array().unwrap() {
        check("kind", c[0].to_string(), json!(media::app_kind(c[0].as_str().unwrap())), &c[1]);
    }
    for c in cases["split"].as_array().unwrap() {
        let (base, n) = media::split_season(c[0].as_str().unwrap());
        check("split", c[0].to_string(), json!([base, n]), &c[1]);
    }
    for c in cases["clean_ps2"].as_array().unwrap() {
        check("clean_ps2", c[0].to_string(), json!(ps5sx2::clean_title(c[0].as_str().unwrap())), &c[1]);
    }
    for c in cases["rom"].as_array().unwrap() {
        let (t, id) = eden::parse_rom_name(c[0].as_str().unwrap());
        check("rom", c[0].to_string(), json!([t, id]), &c[1]);
    }
    for c in cases["normalize"].as_array().unwrap() {
        let g = c[0].as_str().unwrap();
        check("normalize", c[0].to_string(), json!(discord_games::normalize(g)), &c[1]);
        check("core", c[0].to_string(), json!(discord_games::core(g)), &c[2]);
    }
    for c in cases["sgdb_clean"].as_array().unwrap() {
        check("sgdb_clean", c[0].to_string(), json!(artwork::clean_name(c[0].as_str().unwrap())), &c[1]);
    }
    for c in cases["detail"].as_array().unwrap() {
        let t = media::parse_disc_title(c[0].as_str().unwrap(), false);
        check("detail", c[0].to_string(), json!(t.detail()), &c[1]);
    }
    println!("parity: {} of {total} cases match", total - failures.len());
    for f in &failures {
        println!("{f}");
    }
    assert!(failures.is_empty(), "{} differences", failures.len());
}

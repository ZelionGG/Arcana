use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::shape::{is_screen, is_square_aspect, is_square_tile, titles_match};
use super::{CRISP_HERO_HEIGHT, MIN_TILE_EDGE};

pub(super) struct Candidate {
    pub(super) url: String,
    pub(super) allow_wide: bool,
    pub(super) rank: u8,
}

pub(super) fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub(super) fn encode_path(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub(super) fn storesearch_items(term: &str) -> Option<Vec<Value>> {
    if term.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english",
        encode(term)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    value.get("items")?.as_array().cloned()
}

pub(super) fn fetch_steam_appdetails(app_id: &str, lang: &str) -> Option<Value> {
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let url =
        format!("https://store.steampowered.com/api/appdetails?appids={app_id}&l={steam_lang}");
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    value.get(app_id)?.get("data").cloned()
}

pub(super) fn fetch_steamcmd_info<'a>(
    app_id: &str,
    slot: &'a mut Option<Option<Value>>,
) -> Option<&'a Value> {
    if slot.is_none() {
        let info_url = format!("https://api.steamcmd.net/v1/info/{app_id}");
        let parsed = get_bytes(&info_url).and_then(|bytes| serde_json::from_slice(&bytes).ok());
        *slot = Some(parsed);
    }
    slot.as_ref().and_then(Option::as_ref)
}

pub(super) fn extract_steamcmd_clienticon(info: &Value, app_id: &str) -> Option<String> {
    let raw = info
        .get("data")?
        .get(app_id)?
        .get("common")?
        .get("clienticon")?
        .as_str()?
        .trim();
    (!raw.is_empty() && raw.chars().all(|ch| ch.is_ascii_hexdigit())).then(|| raw.to_string())
}

pub(super) fn extract_steamcmd_logo_rels(info: &Value, app_id: &str, lang: &str) -> Vec<String> {
    extract_steamcmd_asset_rels(info, app_id, "library_logo", lang)
}

pub(super) fn extract_steamcmd_asset_rels(
    info: &Value,
    app_id: &str,
    asset_key: &str,
    lang: &str,
) -> Vec<String> {
    let mut out = extract_steamcmd_group_rels(info, app_id, asset_key, lang, "image2x");
    for rel in extract_steamcmd_group_rels(info, app_id, asset_key, lang, "image") {
        if !out.iter().any(|existing| existing == &rel) {
            out.push(rel);
        }
    }
    out
}

pub(super) fn extract_steamcmd_group_rels(
    info: &Value,
    app_id: &str,
    asset_key: &str,
    lang: &str,
    group: &str,
) -> Vec<String> {
    let Some(map) = info
        .get("data")
        .and_then(|d| d.get(app_id))
        .and_then(|a| a.get("common"))
        .and_then(|c| c.get("library_assets_full"))
        .and_then(|l| l.get(asset_key))
        .and_then(|a| a.get(group))
    else {
        return Vec::new();
    };
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let mut out = Vec::new();
    for key in [steam_lang, "english"] {
        if let Some(rel) = map.get(key).and_then(Value::as_str) {
            if !rel.is_empty() && !out.iter().any(|existing| existing == rel) {
                out.push(rel.to_string());
            }
        }
    }
    out
}

pub(super) fn extract_steam_meta(data: &Value) -> (Vec<String>, String) {
    let mut genres = Vec::new();
    if let Some(items) = data.get("genres").and_then(Value::as_array) {
        for item in items {
            if let Some(desc) = item.get("description").and_then(Value::as_str) {
                let clean = desc.trim();
                if !clean.is_empty() && !genres.iter().any(|g| g == clean) {
                    genres.push(clean.to_string());
                    if genres.len() == 4 {
                        break;
                    }
                }
            }
        }
    }
    let year = data
        .get("release_date")
        .and_then(|r| r.get("date"))
        .and_then(Value::as_str)
        .and_then(extract_year)
        .unwrap_or_default();
    (genres, year)
}

pub(super) fn steam_candidates_from_data(data: &Value) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    if let Some(raw) = data.get("background_raw").and_then(Value::as_str) {
        if !raw.is_empty() {
            candidates.push(Candidate {
                url: raw.to_string(),
                allow_wide: false,
                rank: 3,
            });
        }
    }
    if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
        for shot in shots.iter().take(4) {
            if let Some(full) = shot.get("path_full").and_then(Value::as_str) {
                if !full.is_empty() {
                    candidates.push(Candidate {
                        url: full.to_string(),
                        allow_wide: false,
                        rank: 5,
                    });
                }
            }
        }
    }
    candidates
}

pub(super) fn read_cached_steam_file(app_cache: &Path, names: &[&str]) -> Option<PathBuf> {
    if !app_cache.is_dir() {
        return None;
    }
    for name in names {
        let direct = app_cache.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    let entries = fs::read_dir(app_cache).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub(super) fn xbox_product_id(title: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://storeedgefd.dsx.mp.microsoft.com/v9.0/pages/searchResults?market=US&locale=en-US&deviceFamily=Windows.Desktop&query={}",
        encode(title)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    let mut found = None;
    find_product(&value, title, &mut found);
    found
}

pub(super) fn find_product(node: &Value, title: &str, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match node {
        Value::Object(fields) => {
            let name = fields.get("Title").and_then(Value::as_str).unwrap_or("");
            if titles_match(title, name) {
                if let Some(id) = fields.get("ProductId").and_then(Value::as_str) {
                    if !id.is_empty() {
                        *found = Some(id.to_string());
                        return;
                    }
                }
            }
            for value in fields.values() {
                find_product(value, title, found);
            }
        }
        Value::Array(items) => {
            for value in items {
                find_product(value, title, found);
            }
        }
        _ => {}
    }
}

pub(super) fn fetch_xbox_product(product_id: &str, lang: &str) -> Option<Value> {
    let (market, locale) = if lang == "fr" {
        ("FR", "fr-FR")
    } else {
        ("US", "en-US")
    };
    let url = format!("https://displaycatalog.mp.microsoft.com/v7.0/products/{product_id}?market={market}&languages={locale}");
    serde_json::from_slice::<Value>(&get_bytes(&url)?).ok()
}

pub(super) fn collect_xbox(node: &Value, heroes: &mut Vec<Candidate>, shots: &mut Vec<Candidate>) {
    match node {
        Value::Object(fields) => {
            let purpose = fields
                .get("ImagePurpose")
                .and_then(Value::as_str)
                .unwrap_or("");
            let uri = fields.get("Uri").and_then(Value::as_str).unwrap_or("");
            let width = fields.get("Width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fields.get("Height").and_then(Value::as_u64).unwrap_or(0) as u32;
            if !uri.is_empty() && (width == 0 || is_screen(width, height)) {
                let url = if let Some(rest) = uri.strip_prefix("//") {
                    format!("https://{rest}")
                } else {
                    uri.to_string()
                };
                if let Some(rank) = match purpose {
                    "SuperHeroArt" => Some(0),
                    "TitledHeroArt" => Some(1),
                    "Screenshot" => Some(2),
                    _ => None,
                } {
                    let candidate = Candidate {
                        url,
                        allow_wide: false,
                        rank,
                    };
                    if rank < 2 {
                        heroes.push(candidate);
                    } else {
                        shots.push(candidate);
                    }
                }
            }
            for value in fields.values() {
                collect_xbox(value, heroes, shots);
            }
        }
        Value::Array(items) => {
            for value in items {
                collect_xbox(value, heroes, shots);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_xbox_tiles(node: &Value, tiles: &mut Vec<Candidate>) {
    match node {
        Value::Object(fields) => {
            let purpose = fields
                .get("ImagePurpose")
                .and_then(Value::as_str)
                .unwrap_or("");
            let uri = fields.get("Uri").and_then(Value::as_str).unwrap_or("");
            let width = fields.get("Width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fields.get("Height").and_then(Value::as_u64).unwrap_or(0) as u32;
            let square_ok = (width == 0 && height == 0) || is_square_tile(width, height);
            if !uri.is_empty() && square_ok {
                if let Some(rank) = match purpose {
                    "BoxArt" => Some(0),
                    "FeaturePromotionalSquareArt" => Some(1),
                    _ => None,
                } {
                    let url = if let Some(rest) = uri.strip_prefix("//") {
                        format!("https://{rest}")
                    } else {
                        uri.to_string()
                    };
                    tiles.push(Candidate {
                        url,
                        allow_wide: false,
                        rank,
                    });
                }
            }
            for value in fields.values() {
                collect_xbox_tiles(value, tiles);
            }
        }
        Value::Array(items) => {
            for value in items {
                collect_xbox_tiles(value, tiles);
            }
        }
        _ => {}
    }
}

pub(super) fn sgdb_nsfw_param(allow_nsfw: bool) -> &'static str {
    if allow_nsfw {
        "any"
    } else {
        "false"
    }
}

pub(super) fn extract_sgdb_game_id(resp: &Value, title: &str) -> Option<String> {
    let items = resp.get("data")?.as_array()?;
    for item in items {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            if let Some(id) = item.get("id").and_then(json_id) {
                return Some(id);
            }
        }
    }
    items
        .first()
        .and_then(|item| item.get("id"))
        .and_then(json_id)
}

pub(super) fn extract_sgdb_asset_urls(resp: &Value, limit: usize) -> Vec<String> {
    let Some(items) = resp.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for item in items {
        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        if (w > 0 && w < MIN_TILE_EDGE) || (h > 0 && h < MIN_TILE_EDGE) {
            continue;
        }
        if w > 0 && h > 0 && !is_square_aspect(w, h) {
            continue;
        }
        if let Some(url) = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        {
            urls.push(url.to_string());
            if urls.len() >= limit {
                break;
            }
        }
    }
    urls
}

pub(super) fn fetch_steamgriddb_candidates(
    title: &str,
    app_id: Option<&str>,
    token: &str,
    allow_nsfw: bool,
    endpoint: &str,
    extra_query: &str,
    limit: usize,
) -> Vec<(String, String, u32, u32)> {
    let nsfw = sgdb_nsfw_param(allow_nsfw);
    let mut resolved_game_id: Option<String> = None;
    for step in 0..2 {
        let target = if step == 0 {
            let Some(id) = app_id else {
                continue;
            };
            format!("steam/{id}")
        } else {
            if resolved_game_id.is_none() {
                if title.trim().is_empty() {
                    break;
                }
                let search_url = format!(
                    "https://www.steamgriddb.com/api/v2/search/autocomplete/{}",
                    encode_path(title)
                );
                resolved_game_id = get_json_bearer(&search_url, token)
                    .and_then(|resp| extract_sgdb_game_id(&resp, title));
            }
            let Some(ref gid) = resolved_game_id else {
                break;
            };
            format!("game/{gid}")
        };

        let url = format!(
            "https://www.steamgriddb.com/api/v2/{endpoint}/{target}?types=static&humor=false&nsfw={nsfw}{extra_query}"
        );
        if let Some(resp) = get_json_bearer(&url, token) {
            let items = if endpoint == "heroes" {
                extract_sgdb_heroes(&resp, limit)
            } else {
                extract_sgdb_items(&resp, limit)
            };
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

fn extract_sgdb_items(resp: &Value, limit: usize) -> Vec<(String, String, u32, u32)> {
    let Some(items) = resp.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(full) = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        let thumb = item
            .get("thumb")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .unwrap_or(full);
        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        out.push((thumb.to_string(), full.to_string(), w, h));
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub(super) fn extract_sgdb_heroes(resp: &Value, limit: usize) -> Vec<(String, String, u32, u32)> {
    let mut pool = extract_sgdb_items(resp, limit.max(24));
    pool.sort_by_key(|(_, _, w, h)| {
        if *h >= CRISP_HERO_HEIGHT || *w >= 2560 {
            0u8
        } else {
            1u8
        }
    });
    pool.truncate(limit);
    pool
}

pub(super) fn json_id(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_string))
}

pub(super) fn get_bytes(url: &str) -> Option<Vec<u8>> {
    get_bytes_capped(url, 16 * 1024 * 1024)
}

pub(super) fn get_bytes_capped(url: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", "arcana")
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(max_bytes)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() {
        None
    } else {
        Some(bytes)
    }
}

pub(super) fn get_json_bearer(url: &str, token: &str) -> Option<Value> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", "arcana")
        .set("Authorization", &format!("Bearer {}", token.trim()))
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn extract_year(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for idx in 0..=bytes.len() - 4 {
        let slice = &bytes[idx..idx + 4];
        if !slice.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let prev_digit = idx > 0 && bytes[idx - 1].is_ascii_digit();
        let next_digit = idx + 4 < bytes.len() && bytes[idx + 4].is_ascii_digit();
        if prev_digit || next_digit {
            continue;
        }
        let candidate = std::str::from_utf8(slice).ok()?;
        if let Ok(year) = candidate.parse::<u32>() {
            if (1970..=2099).contains(&year) {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

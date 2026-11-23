use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::model::{Game, GameKind, Library};

const MIN_WIDTH: u32 = 1280;
const MIN_HEIGHT: u32 = 720;
const SHARP_WIDTH: u32 = 1920;

struct Candidate {
    url: String,
    allow_wide: bool,
    rank: u8,
}

#[derive(Debug, Clone)]
pub struct MetadataJob {
    pub id: String,
    pub title: String,
    pub app_id: Option<String>,
    pub need_banner: bool,
    pub need_logo: bool,
    pub need_meta: bool,
    pub need_shots: bool,
}

#[derive(Debug, Default)]
pub struct FetchedMetadata {
    pub banner: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub genres: Vec<String>,
    pub release_year: String,
    pub screenshots: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct RawPixels {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rgba: bool,
}

pub fn jobs(library: &Library) -> Vec<MetadataJob> {
    library
        .games
        .iter()
        .filter_map(|game| {
            let need_banner = !banner_is_ready(&game.banner);
            let need_logo = !logo_is_ready(&game.logo);
            let need_meta = game.genres.is_empty() && game.release_year.is_empty();
            let need_shots = !shots_are_ready(&game.screenshots);
            if !(need_banner || need_logo || need_meta || need_shots) {
                return None;
            }
            Some(MetadataJob {
                id: game.id.clone(),
                title: game.title.clone(),
                app_id: steam_app_id(game),
                need_banner,
                need_logo,
                need_meta,
                need_shots,
            })
        })
        .collect()
}

pub fn shot_thumb_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
    path.with_file_name(format!("{stem}-thumb.{ext}"))
}

pub fn fetch_metadata(
    job: &MetadataJob,
    artwork_dir: &Path,
    steam_cache_dir: Option<&Path>,
    lang: &str,
) -> FetchedMetadata {
    let mut out = FetchedMetadata::default();
    if fs::create_dir_all(artwork_dir).is_err() {
        return out;
    }

    let app_id = job
        .app_id
        .clone()
        .or_else(|| steam_app_for_title(&job.title));

    let steam_data = if let Some(ref id) = app_id {
        if job.need_banner || job.need_meta || job.need_shots {
            fetch_steam_appdetails(id, lang)
        } else {
            None
        }
    } else {
        None
    };

    let xbox_doc = if job.need_banner || (steam_data.is_none() && (job.need_meta || job.need_shots)) {
        xbox_product_id(&job.title).and_then(|pid| fetch_xbox_product(&pid, lang))
    } else {
        None
    };

    if job.need_banner {
        out.banner = save_best_banner(&job.id, app_id.as_deref(), steam_data.as_ref(), xbox_doc.as_ref(), artwork_dir);
    }

    if job.need_logo {
        if let Some(ref id) = app_id {
            out.logo = fetch_steam_logo(&job.id, id, lang, artwork_dir, steam_cache_dir);
        }
    }

    if job.need_meta {
        if let Some(ref data) = steam_data {
            let (genres, year) = extract_steam_meta(data);
            out.genres = genres;
            out.release_year = year;
        }
        if out.genres.is_empty() && out.release_year.is_empty() {
            if let Some(ref doc) = xbox_doc {
                let (genres, year) = extract_xbox_meta(doc);
                out.genres = genres;
                out.release_year = year;
            }
        }
    }

    if job.need_shots {
        out.screenshots = save_screenshots(&job.id, steam_data.as_ref(), xbox_doc.as_ref(), artwork_dir);
    }

    out
}

pub fn remember_metadata(library: &mut Library, id: &str, fetched: FetchedMetadata) -> bool {
    let Some(game) = library.games.iter_mut().find(|game| game.id == id) else {
        return false;
    };
    let mut changed = false;
    if let Some(path) = fetched.banner {
        if !banner_is_ready(&game.banner) {
            game.banner = path.to_string_lossy().into_owned();
            changed = true;
        }
    }
    if let Some(path) = fetched.logo {
        if !logo_is_ready(&game.logo) {
            game.logo = path.to_string_lossy().into_owned();
            changed = true;
        }
    }
    if game.genres.is_empty() && !fetched.genres.is_empty() {
        game.genres = fetched.genres;
        changed = true;
    }
    if game.release_year.is_empty() && !fetched.release_year.is_empty() {
        game.release_year = fetched.release_year;
        changed = true;
    }
    if !shots_are_ready(&game.screenshots) && !fetched.screenshots.is_empty() {
        game.screenshots = fetched
            .screenshots
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        changed = true;
    }
    changed
}

fn save_best_banner(
    id: &str,
    app_id: Option<&str>,
    steam_data: Option<&Value>,
    xbox_doc: Option<&Value>,
    artwork_dir: &Path,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(doc) = xbox_doc {
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(doc, &mut heroes, &mut shots);
        candidates.extend(heroes);
        candidates.extend(shots);
    }
    if let Some(data) = steam_data {
        candidates.extend(steam_candidates_from_data(data));
    }
    if let Some(app_id) = app_id {
        for name in ["library_hero_2x.jpg", "library_hero.jpg"] {
            candidates.push(Candidate {
                url: format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/{name}"),
                allow_wide: true,
                rank: 4,
            });
        }
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|candidate| candidate.rank);
    for candidate in candidates {
        let Some(bytes) = get_bytes(&candidate.url) else {
            continue;
        };
        let Some((width, height)) = image_size(&bytes) else {
            continue;
        };
        if !art_is_usable(width, height, candidate.allow_wide) {
            continue;
        }
        let path = artwork_dir.join(format!("{id}-background.{}", extension(&bytes)));
        fs::write(&path, &bytes).ok()?;
        return Some(path);
    }
    None
}

fn fetch_steam_logo(
    id: &str,
    app_id: &str,
    lang: &str,
    artwork_dir: &Path,
    steam_cache_dir: Option<&Path>,
) -> Option<PathBuf> {
    let dest = artwork_dir.join(format!("{id}-logo.png"));
    if let Some(cache_root) = steam_cache_dir {
        if let Some(bytes) = read_cached_steam_logo(&cache_root.join(app_id)) {
            fs::write(&dest, &bytes).ok()?;
            return Some(dest);
        }
    }

    let mut urls = vec![
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/logo_2x.png"),
        format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/logo.png"),
    ];
    for url in urls.drain(..) {
        if let Some(bytes) = get_bytes(&url).filter(|b| png_has_alpha(b)) {
            fs::write(&dest, &bytes).ok()?;
            return Some(dest);
        }
    }

    let info_url = format!("https://api.steamcmd.net/v1/info/{app_id}");
    let info: Value = serde_json::from_slice(&get_bytes(&info_url)?).ok()?;
    for rel in extract_steamcmd_logo_rels(&info, app_id, lang) {
        let url = format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{app_id}/{rel}");
        if let Some(bytes) = get_bytes(&url).filter(|b| png_has_alpha(b)) {
            fs::write(&dest, &bytes).ok()?;
            return Some(dest);
        }
    }
    None
}

fn read_cached_steam_logo(app_cache: &Path) -> Option<Vec<u8>> {
    if !app_cache.is_dir() {
        return None;
    }
    for name in ["logo_2x.png", "logo.png"] {
        let direct = app_cache.join(name);
        if let Ok(bytes) = fs::read(&direct) {
            if png_has_alpha(&bytes) {
                return Some(bytes);
            }
        }
    }
    let entries = fs::read_dir(app_cache).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        for name in ["logo_2x.png", "logo.png"] {
            let candidate = dir.join(name);
            if let Ok(bytes) = fs::read(&candidate) {
                if png_has_alpha(&bytes) {
                    return Some(bytes);
                }
            }
        }
    }
    None
}

fn extract_steamcmd_logo_rels(info: &Value, app_id: &str, lang: &str) -> Vec<String> {
    let Some(logo) = info
        .get("data")
        .and_then(|d| d.get(app_id))
        .and_then(|a| a.get("common"))
        .and_then(|c| c.get("library_assets_full"))
        .and_then(|l| l.get("library_logo"))
    else {
        return Vec::new();
    };
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let mut out = Vec::new();
    for group in ["image2x", "image"] {
        if let Some(map) = logo.get(group) {
            for key in [steam_lang, "english"] {
                if let Some(rel) = map.get(key).and_then(Value::as_str) {
                    if !rel.is_empty() && !out.iter().any(|existing| existing == rel) {
                        out.push(rel.to_string());
                    }
                }
            }
        }
    }
    out
}

fn extract_steam_meta(data: &Value) -> (Vec<String>, String) {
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

fn extract_xbox_meta(doc: &Value) -> (Vec<String>, String) {
    let mut genres = Vec::new();
    let product = doc.get("Product").unwrap_or(doc);
    if let Some(props) = product.get("Properties") {
        if let Some(items) = props.get("Categories").and_then(Value::as_array) {
            for item in items.iter().filter_map(Value::as_str) {
                let clean = item.trim();
                if !clean.is_empty() && !genres.iter().any(|g| g == clean) {
                    genres.push(clean.to_string());
                    if genres.len() == 4 {
                        break;
                    }
                }
            }
        }
        if genres.is_empty() {
            if let Some(cat) = props.get("Category").and_then(Value::as_str) {
                let clean = cat.trim();
                if !clean.is_empty() {
                    genres.push(clean.to_string());
                }
            }
        }
    }
    let mut year = String::new();
    find_release_year(product, &mut year);
    (genres, year)
}

fn find_release_year(node: &Value, found: &mut String) {
    if !found.is_empty() {
        return;
    }
    match node {
        Value::Object(fields) => {
            if let Some(raw) = fields.get("OriginalReleaseDate").and_then(Value::as_str) {
                if let Some(year) = extract_year(raw) {
                    *found = year;
                    return;
                }
            }
            for value in fields.values() {
                find_release_year(value, found);
            }
        }
        Value::Array(items) => {
            for value in items {
                find_release_year(value, found);
            }
        }
        _ => {}
    }
}

fn extract_year(text: &str) -> Option<String> {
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

fn save_screenshots(
    id: &str,
    steam_data: Option<&Value>,
    xbox_doc: Option<&Value>,
    artwork_dir: &Path,
) -> Vec<PathBuf> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(data) = steam_data {
        if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
            for shot in shots.iter().take(4) {
                let full = shot.get("path_full").and_then(Value::as_str).unwrap_or("");
                let thumb = shot.get("path_thumbnail").and_then(Value::as_str).unwrap_or(full);
                if !full.is_empty() {
                    pairs.push((thumb.to_string(), full.to_string()));
                }
            }
        }
    }
    if pairs.is_empty() {
        if let Some(doc) = xbox_doc {
            let mut heroes = Vec::new();
            let mut shots = Vec::new();
            collect_xbox(doc, &mut heroes, &mut shots);
            for shot in shots.into_iter().take(4) {
                let sep = if shot.url.contains('?') { '&' } else { '?' };
                let thumb = format!("{}{sep}w=640&h=360&q=85", shot.url);
                let full = format!("{}{sep}w=1920&h=1080&q=85", shot.url);
                pairs.push((thumb, full));
            }
        }
    }

    let mut saved = Vec::new();
    for (index, (thumb_url, full_url)) in pairs.into_iter().take(4).enumerate() {
        let Some(full_bytes) = get_bytes(&full_url) else {
            continue;
        };
        let Some((w, h)) = image_size(&full_bytes) else {
            continue;
        };
        if w <= h || w < 600 {
            continue;
        }
        let thumb_bytes = get_bytes(&thumb_url)
            .filter(|b| image_size(b).is_some())
            .unwrap_or_else(|| full_bytes.clone());
        let ext = extension(&full_bytes);
        let full_path = artwork_dir.join(format!("{id}-shot-{index}.{ext}"));
        let thumb_path = shot_thumb_path(&full_path);
        if fs::write(&full_path, &full_bytes).is_ok() && fs::write(&thumb_path, &thumb_bytes).is_ok() {
            saved.push(full_path);
        }
    }
    saved
}

fn steam_app_id(game: &Game) -> Option<String> {
    if game.kind == GameKind::Steam && game.path.chars().all(|ch| ch.is_ascii_digit()) && !game.path.is_empty() {
        Some(game.path.clone())
    } else {
        None
    }
}

fn banner_is_ready(path: &str) -> bool {
    if path.is_empty() || path.contains("-wallpaper.") {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    image_size(&bytes).is_some_and(|(width, height)| art_is_usable(width, height, true))
}

fn logo_is_ready(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    fs::read(path).ok().is_some_and(|bytes| png_has_alpha(&bytes))
}

fn shots_are_ready(paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|raw| {
            let full = Path::new(raw);
            full.is_file() && shot_thumb_path(full).is_file()
        })
}

pub fn png_has_alpha(bytes: &[u8]) -> bool {
    if bytes.len() < 29 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap_or_default());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap_or_default());
    if width < 100 || height < 24 {
        return false;
    }
    let color_type = bytes[25];
    if matches!(color_type, 4 | 6) {
        return true;
    }
    let mut cursor = 8usize;
    while cursor + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap_or_default()) as usize;
        let kind = &bytes[cursor + 4..cursor + 8];
        if kind == b"tRNS" {
            return true;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        let Some(next) = cursor.checked_add(12).and_then(|n| n.checked_add(len)) else {
            break;
        };
        cursor = next;
    }
    false
}

pub fn is_wallpaper(width: u32, height: u32) -> bool {
    is_screen(width, height)
}

fn is_screen(width: u32, height: u32) -> bool {
    height > 0 && width >= MIN_WIDTH && height >= MIN_HEIGHT && width * 20 <= height * 41 && width > height
}

fn art_is_usable(width: u32, height: u32, allow_wide: bool) -> bool {
    if is_screen(width, height) {
        return true;
    }
    allow_wide && width >= SHARP_WIDTH && height >= 600 && width > height
}

pub fn titles_match(game: &str, steam: &str) -> bool {
    let game = normalize(game);
    let steam = normalize(steam);
    !game.is_empty() && game == steam
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

fn steam_app_for_title(title: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english",
        encode(title)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    let items = value.get("items")?.as_array()?;
    for item in items.iter().take(5) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            return item.get("id").and_then(json_id);
        }
    }
    None
}

fn fetch_steam_appdetails(app_id: &str, lang: &str) -> Option<Value> {
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let url = format!("https://store.steampowered.com/api/appdetails?appids={app_id}&l={steam_lang}");
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    value.get(app_id)?.get("data").cloned()
}

fn steam_candidates_from_data(data: &Value) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
        for shot in shots.iter().take(4) {
            if let Some(full) = shot.get("path_full").and_then(Value::as_str) {
                if !full.is_empty() {
                    candidates.push(Candidate {
                        url: full.to_string(),
                        allow_wide: false,
                        rank: 2,
                    });
                }
            }
        }
    }
    if let Some(raw) = data.get("background_raw").and_then(Value::as_str) {
        if !raw.is_empty() {
            candidates.push(Candidate {
                url: raw.to_string(),
                allow_wide: false,
                rank: 3,
            });
        }
    }
    candidates
}

fn xbox_product_id(title: &str) -> Option<String> {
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

fn find_product(node: &Value, title: &str, found: &mut Option<String>) {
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

fn fetch_xbox_product(product_id: &str, lang: &str) -> Option<Value> {
    let (market, locale) = if lang == "fr" {
        ("FR", "fr-FR")
    } else {
        ("US", "en-US")
    };
    let url = format!("https://displaycatalog.mp.microsoft.com/v7.0/products/{product_id}?market={market}&languages={locale}");
    serde_json::from_slice::<Value>(&get_bytes(&url)?).ok()
}

fn collect_xbox(node: &Value, heroes: &mut Vec<Candidate>, shots: &mut Vec<Candidate>) {
    match node {
        Value::Object(fields) => {
            let purpose = fields.get("ImagePurpose").and_then(Value::as_str).unwrap_or("");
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

fn json_id(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_string))
}

fn get_bytes(url: &str) -> Option<Vec<u8>> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(15))
        .set("User-Agent", "arcana")
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(16 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() { None } else { Some(bytes) }
}

fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG") {
        "png"
    } else {
        "jpg"
    }
}

pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    png_size(bytes).or_else(|| jpeg_size(bytes))
}

fn decode_image_file(path: &Path) -> Option<image::DynamicImage> {
    if !path.is_file() {
        return None;
    }
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
}

pub fn cap_hero_rgb(img: image::DynamicImage, max_w: u32, max_h: u32) -> RawPixels {
    let resized = if img.width() > max_w || img.height() > max_h {
        img.resize(max_w, max_h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = resized.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn load_hero_rgb(path: &str) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(cap_hero_rgb(img, 1920, 1080))
}

pub fn trim_logo_rgba(src_rgba: &[u8], w: u32, h: u32) -> Option<RawPixels> {
    if w == 0 || h == 0 || src_rgba.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if src_rgba[(row + x as usize) * 4 + 3] > 4 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    if x0 == 0 && y0 == 0 && x1 == w && y1 == h {
        return Some(RawPixels {
            bytes: src_rgba.to_vec(),
            width: w,
            height: h,
            rgba: true,
        });
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let row_bytes = (cw as usize) * 4;
    for y in 0..ch {
        let src_start = (((y0 + y) * w + x0) as usize) * 4;
        let dst_start = (y as usize) * row_bytes;
        out[dst_start..dst_start + row_bytes]
            .copy_from_slice(&src_rgba[src_start..src_start + row_bytes]);
    }
    Some(RawPixels {
        bytes: out,
        width: cw,
        height: ch,
        rgba: true,
    })
}

pub fn load_trimmed_logo_rgba(path: &str) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let rgba = decode_image_file(Path::new(path))?.into_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    trim_logo_rgba(rgba.as_raw(), w, h)
}

pub fn load_inlaid_shot_rgba(full_path: &str) -> Option<RawPixels> {
    if full_path.is_empty() {
        return None;
    }
    let thumb = shot_thumb_path(Path::new(full_path));
    let img = decode_image_file(&thumb).or_else(|| decode_image_file(Path::new(full_path)))?;
    let rgba = img.into_rgba8();
    let (bytes, width, height) = inlay_screenshot_rgba(rgba.as_raw(), rgba.width(), rgba.height())?;
    Some(RawPixels {
        bytes,
        width,
        height,
        rgba: true,
    })
}

pub fn square_cover_thumb(img: image::DynamicImage, max_edge: u32) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    let side = w.min(h).max(1);
    let cropped = if w != h {
        img.crop_imm((w - side) / 2, (h - side) / 2, side, side)
    } else {
        img
    };
    let scaled = if side > max_edge {
        cropped.resize_exact(max_edge, max_edge, image::imageops::FilterType::Triangle)
    } else {
        cropped
    };
    if scaled.color().has_alpha() {
        let rgba = scaled.into_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        RawPixels {
            bytes: rgba.into_raw(),
            width,
            height,
            rgba: true,
        }
    } else {
        let rgb = scaled.into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        RawPixels {
            bytes: rgb.into_raw(),
            width,
            height,
            rgba: false,
        }
    }
}

pub fn load_cover_thumb_rgba(path: &str) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(square_cover_thumb(img, 256))
}

pub fn inlay_screenshot_rgba(src_rgba: &[u8], src_w: u32, src_h: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (sw, sh) = (src_w as usize, src_h as usize);
    if sw < 4 || sh < 4 || src_rgba.len() != sw * sh * 4 {
        return None;
    }

    let (cx0, cy0, cw, ch) = if sw * 9 > sh * 16 {
        let w16 = (sh * 16 / 9).max(4).min(sw);
        ((sw - w16) / 2, 0, w16, sh)
    } else {
        let h9 = (sw * 9 / 16).max(4).min(sh);
        (0, (sh - h9) / 2, sw, h9)
    };

    let (w, h) = if cw > 640 {
        (624usize, 351usize)
    } else {
        (cw, ch)
    };

    let mut rgb = vec![[0u8; 3]; w * h];
    for y in 0..h {
        let sy = cy0 + (y * ch) / h;
        for x in 0..w {
            let sx = cx0 + (x * cw) / w;
            let idx = (sy * sw + sx) * 4;
            rgb[y * w + x] = [src_rgba[idx], src_rgba[idx + 1], src_rgba[idx + 2]];
        }
    }

    let max_r = (h as f32 * 0.036).clamp(2.0, 14.0);
    let pass1 = variable_blur_pass(&rgb, w, h, max_r);
    let blurred = variable_blur_pass(&pass1, w, h, max_r);

    let rad = (w as f32 * (12.0 / 312.0)).clamp(3.0, 32.0);
    let (wf, hf) = (w as f32, h as f32);
    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![0u8; w * h * 4];

    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.22) / (0.96 - 0.22)).clamp(0.0, 1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        let v_alpha = (1.0 - smooth).powf(1.30);
        let py = y as f32 + 0.5;
        let dy = (rad - py).max(0.0).max(py - (hf - rad));
        let rim_fade = (1.0 - (t / 0.42)).clamp(0.0, 1.0);

        for x in 0..w {
            let px = x as f32 + 0.5;
            let dx = (rad - px).max(0.0).max(px - (wf - rad));
            let dist = if dx > 0.0 || dy > 0.0 {
                (dx * dx + dy * dy).sqrt() - rad
            } else {
                -(px.min(wf - px).min(py).min(hf - py))
            };
            let corner_cov = (0.5 - dist).clamp(0.0, 1.0);
            let alpha = (v_alpha * corner_cov * 255.0).round() as u8;
            let mut c = blurred[y * w + x];

            if rim_fade > 0.0 && dist > -1.4 && dist < 0.4 {
                let k = 0.11 * rim_fade * (1.0 - (dist + 0.5).abs().min(1.0));
                c[0] = (c[0] as f32 + (239.0 - c[0] as f32) * k).round() as u8;
                c[1] = (c[1] as f32 + (233.0 - c[1] as f32) * k).round() as u8;
                c[2] = (c[2] as f32 + (222.0 - c[2] as f32) * k).round() as u8;
            }

            let o = (y * w + x) * 4;
            out[o] = c[0];
            out[o + 1] = c[1];
            out[o + 2] = c[2];
            out[o + 3] = alpha;
        }
    }

    Some((out, w as u32, h as u32))
}

fn variable_blur_pass(src: &[[u8; 3]], w: usize, h: usize, max_r: f32) -> Vec<[u8; 3]> {
    let stride = w + 1;
    let mut sat = vec![[0u32; 3]; stride * (h + 1)];
    for y in 0..h {
        let mut row_sum = [0u32; 3];
        for x in 0..w {
            let p = src[y * w + x];
            row_sum[0] += p[0] as u32;
            row_sum[1] += p[1] as u32;
            row_sum[2] += p[2] as u32;
            let above = sat[y * stride + x + 1];
            let dst = &mut sat[(y + 1) * stride + x + 1];
            dst[0] = above[0] + row_sum[0];
            dst[1] = above[1] + row_sum[1];
            dst[2] = above[2] + row_sum[2];
        }
    }

    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![[0u8; 3]; w * h];
    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.26) / 0.74).clamp(0.0, 1.0);
        let rf = max_r * u * u;
        if rf <= 0.02 {
            out[y * w..(y + 1) * w].copy_from_slice(&src[y * w..(y + 1) * w]);
            continue;
        }
        let r0 = rf.floor() as usize;
        let frac = rf - r0 as f32;
        for x in 0..w {
            let a0 = sat_box_avg(&sat, stride, w, h, x, y, r0);
            let mixed = if frac > 0.01 {
                let a1 = sat_box_avg(&sat, stride, w, h, x, y, r0 + 1);
                [
                    a0[0] + (a1[0] - a0[0]) * frac,
                    a0[1] + (a1[1] - a0[1]) * frac,
                    a0[2] + (a1[2] - a0[2]) * frac,
                ]
            } else {
                a0
            };
            out[y * w + x] = [
                mixed[0].round() as u8,
                mixed[1].round() as u8,
                mixed[2].round() as u8,
            ];
        }
    }
    out
}

#[inline]
fn sat_box_avg(
    sat: &[[u32; 3]],
    stride: usize,
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    r: usize,
) -> [f32; 3] {
    let x0 = x.saturating_sub(r);
    let y0 = y.saturating_sub(r);
    let x1 = (x + r + 1).min(w);
    let y1 = (y + r + 1).min(h);
    let br = sat[y1 * stride + x1];
    let tr = sat[y0 * stride + x1];
    let bl = sat[y1 * stride + x0];
    let tl = sat[y0 * stride + x0];
    let inv = 1.0 / ((x1 - x0) * (y1 - y0)) as f32;
    [
        (br[0] + tl[0] - tr[0] - bl[0]) as f32 * inv,
        (br[1] + tl[1] - tr[1] - bl[1]) as f32 * inv,
        (br[2] + tl[2] - tr[2] - bl[2]) as f32 * inv,
    ]
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut index = 2;
    while index + 8 < bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) {
            let height = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
            let width = u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]) as u32;
            return Some((width, height));
        }
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            index += 2;
            continue;
        }
        let length = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if length < 2 {
            return None;
        }
        index += 2 + length;
    }
    None
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_cover_is_not_a_wallpaper() {
        assert!(!is_wallpaper(460, 690));
        assert!(!is_wallpaper(460, 215));
        assert!(is_wallpaper(1438, 810));
        assert!(is_wallpaper(1920, 1080));
        assert!(is_wallpaper(3840, 2160));
        assert!(!is_wallpaper(3840, 1240));
        assert!(art_is_usable(3840, 1240, true));
        assert!(!art_is_usable(3840, 1240, false));
    }

    #[test]
    fn title_match_ignores_case_and_punctuation() {
        assert!(titles_match("AION 2", "AION 2"));
        assert!(titles_match("The Sims 4", "the sims 4"));
        assert!(!titles_match("Battle.net", "Hearthstone"));
    }

    #[test]
    fn xbox_hero_comes_before_a_screenshot() {
        let value = serde_json::json!({
            "Images": [
                {"ImagePurpose": "Screenshot", "Uri": "https://example.test/shot.jpg", "Width": 1920, "Height": 2160},
                {"ImagePurpose": "Screenshot", "Uri": "https://example.test/wide.jpg", "Width": 1920, "Height": 1080},
                {"ImagePurpose": "SuperHeroArt", "Uri": "//example.test/hero.jpg", "Width": 3840, "Height": 2160},
                {"ImagePurpose": "Poster", "Uri": "https://example.test/poster.jpg", "Width": 1440, "Height": 2160}
            ]
        });
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(&value, &mut heroes, &mut shots);
        heroes.extend(shots);
        heroes.sort_by_key(|candidate| candidate.rank);
        assert_eq!(heroes.len(), 2);
        assert_eq!(heroes[0].url, "https://example.test/hero.jpg");
        assert_eq!(heroes[1].rank, 2);
    }

    #[test]
    fn xbox_search_keeps_the_exact_title() {
        let value = serde_json::json!([
            {"Title": "Hades II", "ProductId": "wrong"},
            {"Payload": {"SearchResults": [{"Title": "Hades", "ProductId": "right"}]}}
        ]);
        let mut found = None;
        find_product(&value, "Hades", &mut found);
        assert_eq!(found.as_deref(), Some("right"));
    }

    #[test]
    fn saved_page_background_is_fetched_again() {
        let dir = std::env::temp_dir().join(format!("arcana-art-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bytes = png_header_with_color(1920, 1080, 6);
        let old = dir.join("game-wallpaper.png");
        let fresh = dir.join("game-background.png");
        fs::write(&old, &bytes).unwrap();
        fs::write(&fresh, &bytes).unwrap();
        assert!(!banner_is_ready(&old.to_string_lossy()));
        assert!(banner_is_ready(&fresh.to_string_lossy()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn png_alpha_accepts_rgba_and_rejects_opaque_or_jpeg() {
        let rgba = png_header_with_color(640, 240, 6);
        let rgb = png_header_with_color(640, 240, 2);
        let tiny = png_header_with_color(32, 32, 6);
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        assert!(png_has_alpha(&rgba));
        assert!(!png_has_alpha(&rgb));
        assert!(!png_has_alpha(&tiny));
        assert!(!png_has_alpha(&jpeg));
    }

    #[test]
    fn steam_and_steamcmd_metadata_extract_cleanly() {
        let app = serde_json::json!({
            "genres": [
                {"description": "Action"},
                {"description": "Aventure"},
                {"description": "RPG"}
            ],
            "release_date": {"date": "17 sept. 2020"}
        });
        let (genres, year) = extract_steam_meta(&app);
        assert_eq!(genres, vec!["Action", "Aventure", "RPG"]);
        assert_eq!(year, "2020");

        let cmd = serde_json::json!({
            "data": {
                "3393110": {
                    "common": {
                        "library_assets_full": {
                            "library_logo": {
                                "image": {"english": "hash/logo.png"},
                                "image2x": {"english": "hash/logo_2x.png"}
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(
            extract_steamcmd_logo_rels(&cmd, "3393110", "fr"),
            vec!["hash/logo_2x.png", "hash/logo.png"]
        );
    }

    #[test]
    fn png_size_reads_the_header() {
        assert_eq!(image_size(&png_header_with_color(1920, 1080, 6)), Some((1920, 1080)));
    }

    #[test]
    fn screenshot_inlay_keeps_top_sharp_and_dissolves_bottom() {
        let (w, h) = (160u32, 90u32);
        let mut raw = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = if ((x / 2) + (y / 2)) % 2 == 0 { 240u8 } else { 20u8 };
                let i = ((y * w + x) * 4) as usize;
                raw[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let (out, ow, oh) = inlay_screenshot_rgba(&raw, w, h).expect("inlay");
        assert_eq!((ow, oh), (160, 90));

        // Top-center stays opaque and sharp
        let top_mid = ((10 * ow + ow / 2) * 4) as usize;
        let top_next = ((10 * ow + ow / 2 + 2) * 4) as usize;
        assert_eq!(out[top_mid + 3], 255);
        let top_contrast = (out[top_mid] as i32 - out[top_next] as i32).abs();
        assert!(top_contrast > 180);

        // Lower-quarter checkerboard is strongly smoothed by progressive blur
        let low_y = oh * 3 / 4;
        let low_mid = ((low_y * ow + ow / 2) * 4) as usize;
        let low_next = ((low_y * ow + ow / 2 + 2) * 4) as usize;
        let low_contrast = (out[low_mid] as i32 - out[low_next] as i32).abs();
        assert!(low_contrast < 40);
        assert!(out[low_mid + 3] > 0 && out[low_mid + 3] < 120);

        // Bottom row dissolves completely to transparent (zero hard seam)
        for x in 0..ow {
            let bot = (((oh - 1) * ow + x) * 4) as usize;
            assert_eq!(out[bot + 3], 0);
        }
    }

    #[test]
    fn hero_capping_logo_trimming_and_cover_thumb_work() {
        let big = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            2160,
            image::Rgb([40, 80, 120]),
        ));
        let hero = cap_hero_rgb(big, 1920, 1080);
        assert_eq!((hero.width, hero.height, hero.rgba), (1920, 1080, false));
        assert_eq!(hero.bytes.len(), 1920 * 1080 * 3);

        let mut logo = vec![0u8; 40 * 20 * 4];
        for y in 4..14 {
            for x in 10..30 {
                let idx = (y * 40 + x) * 4;
                logo[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let trimmed = trim_logo_rgba(&logo, 40, 20).expect("trimmed logo");
        assert_eq!((trimmed.width, trimmed.height, trimmed.rgba), (20, 10, true));

        let portrait = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            460,
            690,
            image::Rgb([180, 90, 30]),
        ));
        let cover = square_cover_thumb(portrait, 256);
        assert_eq!((cover.width, cover.height, cover.rgba), (256, 256, false));
    }

    fn png_header_with_color(width: u32, height: u32, color_type: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, color_type, 0, 0, 0]);
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes
    }
}

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{Game, GameKind, Trailer};

use super::pixels::image_size;
use super::save_art::extension;
use super::shape::{shot_thumb_path, titles_match};
use super::sources::{collect_xbox, extract_year, get_bytes, json_id, storesearch_items};

pub(super) fn extract_xbox_meta(doc: &Value) -> (Vec<String>, String) {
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

pub(super) fn movie_stream_url(movie: &Value) -> Option<String> {
    for key in ["hls_h264", "dash_h264"] {
        if let Some(url) = movie
            .get(key)
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        {
            return Some(url.to_string());
        }
    }
    let id = json_id(movie.get("id")?).filter(|id| !id.is_empty())?;
    Some(format!(
        "https://cdn.akamai.steamstatic.com/steam/apps/{id}/movie_max.mp4"
    ))
}

pub(super) fn save_trailers(
    id: &str,
    steam_data: Option<&Value>,
    artwork_dir: &Path,
) -> (Vec<Trailer>, bool) {
    let Some(data) = steam_data else {
        return (Vec::new(), false);
    };
    let Some(movies) = data.get("movies").and_then(Value::as_array) else {
        return (Vec::new(), true);
    };
    let mut saved = Vec::new();
    let mut failed = false;
    for (index, movie) in movies.iter().take(2).enumerate() {
        let Some(thumb) = movie
            .get("thumbnail")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        else {
            continue;
        };
        let Some(url) = movie_stream_url(movie) else {
            failed = true;
            continue;
        };
        let Some(poster_bytes) = get_bytes(thumb) else {
            failed = true;
            continue;
        };
        if image_size(&poster_bytes).is_none() {
            failed = true;
            continue;
        }
        let poster_path =
            artwork_dir.join(format!("{id}-trailer-{index}.{}", extension(&poster_bytes)));
        if fs::write(&poster_path, poster_bytes).is_ok() {
            saved.push(Trailer {
                poster: poster_path.to_string_lossy().into_owned(),
                url,
            });
        } else {
            failed = true;
        }
    }
    (saved, !failed)
}

pub(super) fn save_screenshots(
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
                let thumb = shot
                    .get("path_thumbnail")
                    .and_then(Value::as_str)
                    .unwrap_or(full);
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
        if fs::write(&full_path, &full_bytes).is_ok()
            && fs::write(&thumb_path, &thumb_bytes).is_ok()
        {
            saved.push(full_path);
        }
    }
    saved
}

pub(super) fn steam_app_id(game: &Game) -> Option<String> {
    if game.kind == GameKind::Steam
        && game.path.chars().all(|ch| ch.is_ascii_digit())
        && !game.path.is_empty()
    {
        Some(game.path.clone())
    } else {
        None
    }
}

pub(super) fn steam_app_for_title(title: &str) -> Option<String> {
    let items = storesearch_items(title)?;
    for item in items.iter().take(5) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            return item.get("id").and_then(json_id);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::movie_stream_url;

    #[test]
    fn movie_stream_url_prefers_hls_and_falls_back_to_the_mp4() {
        let movie = serde_json::json!({
            "id": 257482185,
            "hls_h264": "https://video.example/hls.m3u8",
            "dash_h264": "https://video.example/dash.mpd"
        });
        assert_eq!(
            movie_stream_url(&movie).as_deref(),
            Some("https://video.example/hls.m3u8")
        );
        let dash = serde_json::json!({"dash_h264": "https://video.example/dash.mpd"});
        assert_eq!(
            movie_stream_url(&dash).as_deref(),
            Some("https://video.example/dash.mpd")
        );
        let old = serde_json::json!({"id": 256892239});
        assert_eq!(
            movie_stream_url(&old).as_deref(),
            Some("https://cdn.akamai.steamstatic.com/steam/apps/256892239/movie_max.mp4")
        );
        assert!(movie_stream_url(&serde_json::json!({"thumbnail": "http://t"})).is_none());
    }
}

use super::format::played_stamp;
use super::{AppSettings, Game, GameSort, LibraryFilter, StartupCategory, StartupGame};

const RECENT_SECS: u64 = 30 * 24 * 60 * 60;

/// Number of built-in filter chips (All, Favorites, RecentlyPlayed, Hidden, Uncategorized).
pub const FIXED_FILTER_COUNT: i32 = 5;

pub fn category_names(games: &[Game]) -> Vec<String> {
    let mut names = Vec::new();
    for game in games {
        for category in &game.categories {
            if !names.iter().any(|known| known == category) {
                names.push(category.clone());
            }
        }
    }
    names.sort();
    names
}

pub fn visible_games<'a>(
    games: &'a [Game],
    filter: &LibraryFilter,
    now_unix: u64,
) -> Vec<&'a Game> {
    let mut rows: Vec<&Game> = games
        .iter()
        .filter(|game| match filter {
            LibraryFilter::Hidden => game.hidden,
            LibraryFilter::Favorites => game.favorite && !game.hidden,
            LibraryFilter::RecentlyPlayed => {
                !game.hidden
                    && played_stamp(&game.last_played)
                        .is_some_and(|stamp| now_unix.saturating_sub(stamp) < RECENT_SECS)
            }
            LibraryFilter::All => !game.hidden,
            LibraryFilter::Uncategorized => !game.hidden && game.categories.is_empty(),
            LibraryFilter::Category(name) => {
                !game.hidden && game.categories.iter().any(|c| c == name)
            }
        })
        .collect();
    if matches!(filter, LibraryFilter::RecentlyPlayed) {
        rows.sort_by(|left, right| {
            let left_at = played_stamp(&left.last_played).unwrap_or(0);
            let right_at = played_stamp(&right.last_played).unwrap_or(0);
            right_at.cmp(&left_at)
        });
    }
    rows
}

pub fn search_games<'a>(games: &'a [Game], query: &str) -> Vec<&'a Game> {
    let needle = fold_search(query.trim());
    if needle.is_empty() {
        return Vec::new();
    }
    games
        .iter()
        .filter(|game| !game.hidden && fold_search(&game.title).contains(&needle))
        .collect()
}

pub fn row_games<'a>(
    games: &'a [Game],
    filter: &LibraryFilter,
    query: &str,
    now_unix: u64,
    sort: GameSort,
) -> Vec<&'a Game> {
    use std::cmp::Reverse;
    let mut row = if query.trim().is_empty() {
        if matches!(filter, LibraryFilter::RecentlyPlayed) {
            return visible_games(games, filter, now_unix);
        }
        visible_games(games, filter, now_unix)
    } else {
        search_games(games, query)
    };
    match sort {
        GameSort::Library => (),
        GameSort::Title => row.sort_by_cached_key(|g| fold_search(&g.title)),
        GameSort::LastPlayed => row.sort_by_cached_key(|g| Reverse(played_stamp(&g.last_played))),
        GameSort::Playtime => row.sort_by_key(|g| Reverse(g.playtime_seconds)),
        GameSort::Year => row.sort_by_key(|g| Reverse(g.release_year.trim().parse::<u16>().ok())),
    }
    row
}

/// Chip index used by the shelf. Hidden stays at 3, so user categories start at `FIXED_FILTER_COUNT`.
pub fn filter_chip_index(filter: &LibraryFilter, categories: &[String]) -> i32 {
    match filter {
        LibraryFilter::All => 0,
        LibraryFilter::Favorites => 1,
        LibraryFilter::RecentlyPlayed => 2,
        LibraryFilter::Hidden => 3,
        LibraryFilter::Uncategorized => 4,
        LibraryFilter::Category(name) => categories
            .iter()
            .position(|known| known == name)
            .map(|pos| FIXED_FILTER_COUNT + pos as i32)
            .unwrap_or(0),
    }
}

/// Inverse of `filter_chip_index`.
pub fn filter_from_chip_index(index: i32, categories: &[String]) -> LibraryFilter {
    match index {
        1 => LibraryFilter::Favorites,
        2 => LibraryFilter::RecentlyPlayed,
        3 => LibraryFilter::Hidden,
        4 => LibraryFilter::Uncategorized,
        n if n >= FIXED_FILTER_COUNT => categories
            .get((n - FIXED_FILTER_COUNT) as usize)
            .cloned()
            .map(LibraryFilter::Category)
            .unwrap_or(LibraryFilter::All),
        _ => LibraryFilter::All,
    }
}

/// Filter and hero index for a fresh process. An empty category stays open.
/// A missing category falls back to All, then the hero rule still applies.
pub fn startup_focus(
    games: &[Game],
    settings: &AppSettings,
    now_unix: u64,
) -> (LibraryFilter, usize) {
    let filter = startup_filter(&settings.startup_category, games);
    let row = row_games(games, &filter, "", now_unix, settings.game_sort);
    if row.is_empty() {
        return (filter, 0);
    }
    let index = match settings.startup_game {
        StartupGame::First => 0,
        StartupGame::LastPlayed => newest_played_index(&row),
        StartupGame::LastSelected => row
            .iter()
            .position(|game| game.id == settings.last_selected_id)
            .unwrap_or(0),
    };
    (filter, index)
}

fn startup_filter(category: &StartupCategory, games: &[Game]) -> LibraryFilter {
    match category {
        StartupCategory::All => LibraryFilter::All,
        StartupCategory::Favorites => LibraryFilter::Favorites,
        StartupCategory::RecentlyPlayed => LibraryFilter::RecentlyPlayed,
        StartupCategory::Uncategorized => LibraryFilter::Uncategorized,
        StartupCategory::Category(name) => {
            if category_names(games).iter().any(|known| known == name) {
                LibraryFilter::Category(name.clone())
            } else {
                LibraryFilter::All
            }
        }
    }
}

/// Lowest index wins when two stamps are equal, so a stable recent row stays put.
fn newest_played_index(row: &[&Game]) -> usize {
    let mut best: Option<(usize, u64)> = None;
    for (index, game) in row.iter().enumerate() {
        let Some(stamp) = played_stamp(&game.last_played) else {
            continue;
        };
        if best.is_none_or(|(_, best_stamp)| stamp > best_stamp) {
            best = Some((index, stamp));
        }
    }
    best.map(|(index, _)| index).unwrap_or(0)
}

fn fold_search(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        for lower in ch.to_lowercase() {
            out.push(fold_latin(lower));
        }
    }
    out
}

fn fold_latin(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
        'ř' => 'r',
        'ś' | 'š' => 's',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ž' | 'ż' => 'z',
        other => other,
    }
}

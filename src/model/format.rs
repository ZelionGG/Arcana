use std::collections::HashSet;

pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.trim().chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            dash = false;
        } else if (ch == '-' || ch.is_whitespace()) && !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    if out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "game".into()
    } else {
        out
    }
}

pub fn unique_id(base: &str, existing: &HashSet<String>) -> String {
    if !existing.contains(base) {
        return base.to_string();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

pub(super) fn played_stamp(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "0" | "False" | "false" | "None" | "none") {
        return None;
    }
    trimmed
        .parse::<u64>()
        .ok()
        .filter(|&secs| secs > 0)
        .or_else(|| parse_iso_unix(trimmed))
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn format_total(seconds: u64) -> String {
    if seconds < 60 {
        return format!("{seconds} s");
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours == 0 {
        format!("{minutes} min")
    } else {
        format!("{hours} h {minutes:02}")
    }
}

pub fn format_session(seconds: u64, live: bool) -> String {
    if seconds == 0 && !live {
        return "—".into();
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours == 0 {
        format!("{minutes}:{secs:02}")
    } else {
        format!("{hours}:{minutes:02}:{secs:02}")
    }
}

pub fn format_last_played(raw: &str, now_unix: u64, lang: &str) -> String {
    let Some(stamp) = played_stamp(raw) else {
        return "—".into();
    };
    let elapsed = now_unix.saturating_sub(stamp);
    let fr = lang == "fr";
    if elapsed < 60 {
        return if fr {
            "À l'instant".into()
        } else {
            "Just now".into()
        };
    }
    if elapsed < 3600 {
        let mins = elapsed / 60;
        return if fr {
            format!("Il y a {mins} min")
        } else {
            format!("{mins}m ago")
        };
    }
    if elapsed < 86_400 {
        let hours = elapsed / 3600;
        return if fr {
            format!("Il y a {hours} h")
        } else {
            format!("{hours}h ago")
        };
    }
    if elapsed < 86_400 * 30 {
        let days = elapsed / 86_400;
        return if fr {
            format!("Il y a {days} j")
        } else {
            format!("{days}d ago")
        };
    }
    if elapsed < 86_400 * 365 {
        let months = (elapsed / (86_400 * 30)).max(1);
        return if fr {
            format!("Il y a {months} mois")
        } else {
            format!("{months}mo ago")
        };
    }
    let years = (elapsed / (86_400 * 365)).max(1);
    if fr {
        format!("Il y a {years} a")
    } else {
        format!("{years}y ago")
    }
}

fn parse_iso_unix(raw: &str) -> Option<u64> {
    let bytes = raw.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = raw.get(0..4)?.parse().ok()?;
    let month: i64 = raw.get(5..7)?.parse().ok()?;
    let day: i64 = raw.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, minute, second) = if bytes.len() >= 19 {
        (
            raw.get(11..13)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
            raw.get(14..16)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
            raw.get(17..19)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
        )
    } else {
        (0, 0, 0)
    };
    let y_adj = year - i64::from(month <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second;
    (secs > 0).then_some(secs as u64)
}

pub fn umu_game_id(gameid: &str) -> String {
    let crc = crc32fast::hash(gameid.as_bytes());
    format!("umu-faugus{crc:08x}")
}

pub fn game_id_from_arguments(arguments: &str) -> Option<String> {
    for token in split_words(arguments) {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        if key == "GAMEID" && !value.is_empty() {
            return Some(value.trim_matches('"').trim_matches('\'').to_string());
        }
    }
    None
}

pub fn split_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(mark) if ch == mark => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub fn game_monogram(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return "?".into();
    }

    let main_part = trimmed
        .split_once(':')
        .map(|(head, _)| head)
        .unwrap_or(trimmed);
    let main_part = [" - ", " – ", " — "]
        .iter()
        .find_map(|sep| main_part.split_once(sep).map(|(head, _)| head))
        .unwrap_or(main_part)
        .trim();
    let source = if main_part.is_empty() {
        trimmed
    } else {
        main_part
    };

    // Normalize apostrophes and strip French elisions / English possessives before tokenizing.
    let normalized = source.replace(['’', '‘', '`'], "'");
    let mut raw_tokens: Vec<String> = Vec::new();
    for piece in normalized.split(|ch: char| !ch.is_alphanumeric() && ch != '\'') {
        let mut word = piece.trim_matches('\'');
        if word.is_empty() {
            continue;
        }
        for prefix in ["l'", "L'", "d'", "D'"] {
            if let Some(rest) = word.strip_prefix(prefix) {
                if !rest.is_empty() {
                    word = rest;
                    break;
                }
            }
        }
        for suffix in ["'s", "'S", "'t", "'T"] {
            if let Some(stem) = word.strip_suffix(suffix) {
                if !stem.is_empty() {
                    word = stem;
                    break;
                }
            }
        }
        for sub in word.split('\'') {
            if !sub.is_empty() {
                split_camel_into(sub, &mut raw_tokens);
            }
        }
    }

    if raw_tokens.is_empty() {
        return trimmed
            .chars()
            .find(|c| !c.is_whitespace())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into());
    }

    // Short all-uppercase acronym (e.g. "EA", "GTA", "UF") stays intact up to 3 chars.
    if raw_tokens.len() == 1 {
        let only = &raw_tokens[0];
        let char_count = only.chars().count();
        let all_upper = only.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
        if all_upper && (2..=3).contains(&char_count) && only.chars().any(|c| c.is_alphabetic()) {
            return only.clone();
        }
        return only
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into());
    }

    const STOP_WORDS: &[&str] = &[
        "the", "a", "an", "of", "and", "in", "on", "to", "for", "at", "by", "le", "la", "les",
        "un", "une", "de", "du", "des", "et", "au", "aux", "en",
    ];
    let filtered: Vec<&str> = raw_tokens
        .iter()
        .map(String::as_str)
        .filter(|tok| !STOP_WORDS.contains(&tok.to_ascii_lowercase().as_str()))
        .collect();
    let tokens: Vec<&str> = if filtered.is_empty() {
        raw_tokens.iter().map(String::as_str).collect()
    } else {
        filtered
    };

    let mut out = String::new();
    for (idx, &tok) in tokens.iter().take(3).enumerate() {
        if idx > 0 {
            if let Some(digit) = sequel_token_char(tok) {
                out.push(digit);
                continue;
            }
        }
        if let Some(ch) = tok.chars().next() {
            for up in ch.to_uppercase() {
                if out.chars().count() < 3 {
                    out.push(up);
                }
            }
        }
        if out.chars().count() >= 3 {
            break;
        }
    }

    if out.is_empty() {
        "?".into()
    } else {
        out
    }
}

fn split_camel_into(word: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = word.chars().collect();
    if chars.is_empty() {
        return;
    }
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let curr = chars[i];
        let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
        let boundary = (prev.is_lowercase() && curr.is_uppercase())
            || (prev.is_alphabetic() && curr.is_ascii_digit())
            || (prev.is_ascii_digit() && curr.is_alphabetic())
            || (prev.is_uppercase() && curr.is_uppercase() && next_is_lower && i > start + 1);
        if boundary {
            out.push(chars[start..i].iter().collect());
            start = i;
        }
    }
    out.push(chars[start..].iter().collect());
}

fn sequel_token_char(tok: &str) -> Option<char> {
    if tok.len() == 1 && tok.as_bytes()[0].is_ascii_digit() {
        return tok.chars().next();
    }
    match tok.to_ascii_uppercase().as_str() {
        "II" => Some('2'),
        "III" => Some('3'),
        "IV" => Some('4'),
        "V" => Some('5'),
        "VI" => Some('6'),
        "VII" => Some('7'),
        "VIII" => Some('8'),
        "IX" => Some('9'),
        _ => None,
    }
}

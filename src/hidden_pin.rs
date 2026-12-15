use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;

use crate::model::HiddenRelock;

pub const HIDDEN_FILTER_INDEX: i32 = 3;
pub const TRY_LIMIT: u8 = 3;
pub const TRY_WINDOW: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PinTries {
    window_start: Option<SystemTime>,
    fails: u8,
}

impl PinTries {
    pub fn from_saved(fails: u8, window_unix: u64) -> Self {
        if window_unix == 0 {
            return Self::default();
        }
        Self {
            window_start: UNIX_EPOCH.checked_add(Duration::from_secs(window_unix)),
            fails,
        }
    }

    pub fn saved(&self) -> (u8, u64) {
        let unix = self
            .window_start
            .and_then(|start| start.duration_since(UNIX_EPOCH).ok())
            .map(|spent| spent.as_secs())
            .unwrap_or(0);
        if unix == 0 {
            (0, 0)
        } else {
            (self.fails, unix)
        }
    }

    pub fn note_fail(&mut self, now: SystemTime) {
        match self.window_start {
            Some(start) if still_in_window(now, start) => {
                self.fails = self.fails.saturating_add(1);
            }
            _ => {
                self.window_start = Some(now);
                self.fails = 1;
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn blocked(&self, now: SystemTime) -> bool {
        self.fails >= TRY_LIMIT && self.wait_remaining(now).is_some()
    }

    pub fn wait_minutes(&self, now: SystemTime) -> i32 {
        let Some(left) = self.wait_remaining(now) else {
            return 0;
        };
        ((left.as_secs() + 59) / 60).max(1) as i32
    }

    fn wait_remaining(&self, now: SystemTime) -> Option<Duration> {
        if self.fails < TRY_LIMIT {
            return None;
        }
        let start = self.window_start?;
        match now.duration_since(start) {
            Ok(spent) if spent < TRY_WINDOW => Some(TRY_WINDOW - spent),
            Ok(_) => None,
            Err(_) => Some(TRY_WINDOW),
        }
    }
}

fn still_in_window(now: SystemTime, start: SystemTime) -> bool {
    match now.duration_since(start) {
        Ok(spent) => spent < TRY_WINDOW,
        Err(_) => true,
    }
}

pub fn is_four_digits(pin: &str) -> bool {
    pin.len() == 4 && pin.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn hash_pin(pin: &str) -> Result<String, String> {
    if !is_four_digits(pin) {
        return Err("pin".into());
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(pin.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| error.to_string())
}

pub fn verify_pin(pin: &str, hash: &str) -> bool {
    if hash.is_empty() || !is_four_digits(pin) {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(pin.as_bytes(), &parsed)
        .is_ok()
}

pub fn timeout(policy: HiddenRelock) -> Option<Duration> {
    match policy {
        HiddenRelock::After5Min => Some(Duration::from_secs(5 * 60)),
        HiddenRelock::After10Min => Some(Duration::from_secs(10 * 60)),
        HiddenRelock::After15Min => Some(Duration::from_secs(15 * 60)),
        HiddenRelock::After1Hour => Some(Duration::from_secs(60 * 60)),
        HiddenRelock::LeaveHidden | HiddenRelock::SessionLock | HiddenRelock::UntilQuit => None,
    }
}

pub fn relock_due(policy: HiddenRelock, unlocked_at: Option<Instant>, now: Instant) -> bool {
    let Some(limit) = timeout(policy) else {
        return false;
    };
    match unlocked_at {
        Some(at) => now
            .checked_duration_since(at)
            .is_some_and(|spent| spent >= limit),
        None => true,
    }
}

pub fn view_locked(
    hash: &str,
    policy: HiddenRelock,
    unlocked: bool,
    unlocked_at: Option<Instant>,
    now: Instant,
) -> bool {
    if hash.is_empty() {
        return false;
    }
    if !unlocked {
        return true;
    }
    relock_due(policy, unlocked_at, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::HiddenRelock;

    #[test]
    fn hidden_filter_index_is_stable() {
        assert_eq!(HIDDEN_FILTER_INDEX, 3);
    }

    #[test]
    fn four_digits_only() {
        assert!(is_four_digits("0000"));
        assert!(is_four_digits("8492"));
        assert!(!is_four_digits("849"));
        assert!(!is_four_digits("84921"));
        assert!(!is_four_digits("84a2"));
        assert!(!is_four_digits(""));
    }

    #[test]
    fn hash_and_verify_roundtrip() {
        let hash = hash_pin("8492").expect("hash");
        assert!(hash.starts_with("$argon2"));
        assert!(verify_pin("8492", &hash));
        assert!(!verify_pin("8493", &hash));
        assert!(!verify_pin("8492", ""));
        assert!(!verify_pin("849", &hash));
    }

    #[test]
    fn empty_hash_leaves_the_view_open() {
        let now = Instant::now();
        assert!(!view_locked(
            "",
            HiddenRelock::LeaveHidden,
            false,
            None,
            now
        ));
    }

    #[test]
    fn set_pin_locks_until_unlock() {
        let now = Instant::now();
        assert!(view_locked(
            "$argon2id$x",
            HiddenRelock::LeaveHidden,
            false,
            None,
            now
        ));
        assert!(!view_locked(
            "$argon2id$x",
            HiddenRelock::UntilQuit,
            true,
            Some(now),
            now,
        ));
    }

    #[test]
    fn relock_due_after_five_minutes() {
        let start = Instant::now();
        assert!(relock_due(
            HiddenRelock::After5Min,
            Some(start),
            start + Duration::from_secs(300),
        ));
        assert!(!relock_due(
            HiddenRelock::After5Min,
            Some(start),
            start + Duration::from_secs(299),
        ));
        assert!(!relock_due(
            HiddenRelock::LeaveHidden,
            Some(start),
            start + Duration::from_secs(10_000),
        ));
        assert!(!relock_due(
            HiddenRelock::UntilQuit,
            Some(start),
            start + Duration::from_secs(10_000),
        ));
        assert!(!relock_due(
            HiddenRelock::SessionLock,
            Some(start),
            start + Duration::from_secs(10_000),
        ));
        assert!(relock_due(HiddenRelock::After5Min, None, start));
    }

    #[test]
    fn three_fails_block_until_the_five_minute_window_ends() {
        let start = SystemTime::now();
        let mut tries = PinTries::default();
        tries.note_fail(start);
        tries.note_fail(start + Duration::from_secs(10));
        assert!(!tries.blocked(start + Duration::from_secs(10)));
        tries.note_fail(start + Duration::from_secs(20));
        assert!(tries.blocked(start + Duration::from_secs(20)));
        assert_eq!(tries.wait_minutes(start + Duration::from_secs(20)), 5);
        assert!(tries.blocked(start + Duration::from_secs(299)));
        assert!(!tries.blocked(start + TRY_WINDOW));
        tries.note_fail(start + TRY_WINDOW);
        assert!(!tries.blocked(start + TRY_WINDOW));
        tries.clear();
        assert!(!tries.blocked(start + Duration::from_secs(20)));
    }

    #[test]
    fn saved_tries_survive_a_reload() {
        let start = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut tries = PinTries::default();
        tries.note_fail(start);
        tries.note_fail(start + Duration::from_secs(1));
        tries.note_fail(start + Duration::from_secs(2));
        let (fails, window) = tries.saved();
        let loaded = PinTries::from_saved(fails, window);
        assert!(loaded.blocked(start + Duration::from_secs(2)));
        assert!(!loaded.blocked(start + TRY_WINDOW));
        assert_eq!(PinTries::from_saved(3, 0), PinTries::default());
    }

    #[test]
    fn clock_back_keeps_a_full_block() {
        let start = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let mut tries = PinTries::default();
        tries.note_fail(start);
        tries.note_fail(start);
        tries.note_fail(start);
        let earlier = start.checked_sub(Duration::from_secs(60)).expect("epoch");
        assert!(tries.blocked(earlier));
        assert_eq!(tries.wait_minutes(earlier), 5);
    }

    #[test]
    fn relock_enum_roundtrips() {
        let json = serde_json::to_string(&HiddenRelock::After10Min).unwrap();
        assert_eq!(json, "\"after_10_min\"");
        let back: HiddenRelock = serde_json::from_str(&json).unwrap();
        assert_eq!(back, HiddenRelock::After10Min);
        let missing: HiddenRelock = serde_json::from_str("null").unwrap_or_default();
        assert_eq!(missing, HiddenRelock::LeaveHidden);
    }

    #[test]
    fn third_failure_near_window_end_survives_settings_reopen() {
        let start = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let at = |secs| start + Duration::from_secs(secs);
        let mut tries = PinTries::default();
        for secs in [0, 120, 290] {
            tries.note_fail(at(secs));
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");
        let (hidden_pin_fails, hidden_pin_window) = tries.saved();
        let settings = crate::model::AppSettings {
            hidden_pin_fails,
            hidden_pin_window,
            ..Default::default()
        };
        crate::import::save_settings(&path, &settings).unwrap();
        let saved = crate::import::load_settings(&path).unwrap();
        let reopened = PinTries::from_saved(saved.hidden_pin_fails, saved.hidden_pin_window);
        assert!(reopened.blocked(at(290)));
        assert!(reopened.blocked(at(299)));
        assert!(!reopened.blocked(at(300)));
    }
}

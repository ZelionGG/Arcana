use crate::epic::{epic_counts_playtime, epic_restores_last_played, EpicSessionEnd};

/// Why a tracked launch stopped. The window and `--launch` both classify into
/// this set, then apply only the part they own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    Exited,
    FailedBeforeStart,
    Cancelled,
    SteamTimedOut,
    Epic(EpicSessionEnd),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionDecision {
    Record,
    RestoreDate,
    Ignore,
}

pub fn session_decision(end: SessionEnd) -> SessionDecision {
    match end {
        SessionEnd::Exited => SessionDecision::Record,
        SessionEnd::FailedBeforeStart | SessionEnd::SteamTimedOut => SessionDecision::RestoreDate,
        // Cancellation already restored the date when requested.
        SessionEnd::Cancelled => SessionDecision::Ignore,
        SessionEnd::Epic(end) if epic_counts_playtime(end) => SessionDecision::Record,
        SessionEnd::Epic(end) if epic_restores_last_played(end) => SessionDecision::RestoreDate,
        SessionEnd::Epic(_) => SessionDecision::Ignore,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_end_has_one_persistence_action() {
        use SessionDecision::{Ignore, Record, RestoreDate};
        use SessionEnd::*;
        for (end, expected) in [
            (Exited, Record),
            (FailedBeforeStart, RestoreDate),
            (SteamTimedOut, RestoreDate),
            (Cancelled, Ignore),
            (Epic(EpicSessionEnd::Exited), Record),
            (Epic(EpicSessionEnd::LauncherClosed), RestoreDate),
            (
                Epic(EpicSessionEnd::Cancelled { seen_game: false }),
                RestoreDate,
            ),
            (Epic(EpicSessionEnd::Cancelled { seen_game: true }), Ignore),
            (Epic(EpicSessionEnd::Aborted), Ignore),
        ] {
            assert_eq!(session_decision(end), expected, "{end:?}");
        }
    }
}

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
pub struct SessionDecision {
    /// Write playtime and keep the launch date.
    pub record: bool,
    /// Put the previous launch date back. A user cancel restores immediately
    /// and must not be written again when the process actually exits.
    pub restore_date: bool,
}

pub fn session_decision(end: SessionEnd) -> SessionDecision {
    match end {
        SessionEnd::Exited => SessionDecision {
            record: true,
            restore_date: false,
        },
        SessionEnd::FailedBeforeStart | SessionEnd::SteamTimedOut => SessionDecision {
            record: false,
            restore_date: true,
        },
        SessionEnd::Cancelled => SessionDecision {
            record: false,
            restore_date: false,
        },
        SessionEnd::Epic(end) => SessionDecision {
            record: epic_counts_playtime(end),
            restore_date: epic_restores_last_played(end),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(end: SessionEnd) -> SessionDecision {
        session_decision(end)
    }

    #[test]
    fn exit_records_and_keeps_the_launch_date() {
        let decision = decision(SessionEnd::Exited);
        assert!(decision.record);
        assert!(!decision.restore_date);
    }

    #[test]
    fn failure_before_start_and_steam_timeout_roll_the_date_back() {
        for end in [SessionEnd::FailedBeforeStart, SessionEnd::SteamTimedOut] {
            let decision = decision(end);
            assert!(!decision.record);
            assert!(decision.restore_date);
        }
    }

    #[test]
    fn cancel_records_nothing_and_leaves_the_immediate_restore_alone() {
        let decision = decision(SessionEnd::Cancelled);
        assert!(!decision.record);
        assert!(!decision.restore_date);
    }

    #[test]
    fn epic_counts_only_a_seen_exit_and_restores_the_other_visible_ends() {
        let exited = decision(SessionEnd::Epic(EpicSessionEnd::Exited));
        assert!(exited.record);
        assert!(!exited.restore_date);

        let closed = decision(SessionEnd::Epic(EpicSessionEnd::LauncherClosed));
        assert!(!closed.record);
        assert!(closed.restore_date);

        let unseen = decision(SessionEnd::Epic(EpicSessionEnd::Cancelled {
            seen_game: false,
        }));
        assert!(!unseen.record);
        assert!(unseen.restore_date);

        let seen = decision(SessionEnd::Epic(EpicSessionEnd::Cancelled {
            seen_game: true,
        }));
        assert!(!seen.record);
        assert!(!seen.restore_date);

        let aborted = decision(SessionEnd::Epic(EpicSessionEnd::Aborted));
        assert!(!aborted.record);
        assert!(!aborted.restore_date);
    }
}

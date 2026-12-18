//! Crash recovery decisions (ADR 0019): what to restore after Drift didn't exit cleanly, and
//! when to stop restarting a WebView2 browser process that keeps dying. Pure.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::models::Startup;

/// More restarts than this within [`RESTART_WINDOW`] mean the engine can't run: Drift stops.
pub const MAX_ENGINE_RESTARTS: usize = 3;
pub const RESTART_WINDOW: Duration = Duration::from_secs(120);

/// The recent engine restarts.
#[derive(Debug, Default)]
pub struct RestartBudget {
    recent: VecDeque<Instant>,
}

impl RestartBudget {
    /// The engine died at `now`: may it be restarted? Counts the restart if so.
    pub fn try_restart(&mut self, now: Instant) -> bool {
        while self
            .recent
            .front()
            .is_some_and(|&t| now.saturating_duration_since(t) >= RESTART_WINDOW)
        {
            self.recent.pop_front();
        }
        if self.recent.len() >= MAX_ENGINE_RESTARTS {
            return false;
        }
        self.recent.push_back(now);
        true
    }
}

/// The note under the address pill after an unclean exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashNotice {
    /// The tabs were restored (startup setting "Restore").
    Restored,
    /// The tabs weren't restored (startup setting "New tab"); offer to.
    OfferRestore,
}

/// What to do at startup: restore the saved tabs, and which note to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupPlan {
    pub restore: bool,
    pub notice: Option<CrashNotice>,
}

/// `crashed`: the last run didn't exit cleanly. `saved_tabs`: the saved session has tabs.
pub fn startup_plan(startup: Startup, crashed: bool, saved_tabs: bool) -> StartupPlan {
    let restore = startup == Startup::Restore;
    let notice = match (crashed && saved_tabs, restore) {
        (false, _) => None,
        (true, true) => Some(CrashNotice::Restored),
        (true, false) => Some(CrashNotice::OfferRestore),
    };
    StartupPlan { restore, notice }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_after_too_many_restarts_in_the_window() {
        let mut budget = RestartBudget::default();
        let t0 = Instant::now();
        for i in 0..MAX_ENGINE_RESTARTS {
            assert!(budget.try_restart(t0 + Duration::from_secs(i as u64)));
        }
        assert!(!budget.try_restart(t0 + Duration::from_secs(10)));
        // Restarts older than the window no longer count.
        assert!(budget.try_restart(t0 + RESTART_WINDOW + Duration::from_secs(1)));
    }

    #[test]
    fn restarts_spread_out_are_always_allowed() {
        let mut budget = RestartBudget::default();
        let t0 = Instant::now();
        for i in 0..10u32 {
            assert!(budget.try_restart(t0 + RESTART_WINDOW * i));
        }
    }

    #[test]
    fn plan_follows_the_startup_setting() {
        let plan = |s, crashed, tabs| startup_plan(s, crashed, tabs);
        assert_eq!(
            plan(Startup::Restore, false, true),
            StartupPlan {
                restore: true,
                notice: None
            }
        );
        assert_eq!(
            plan(Startup::NewTab, false, true),
            StartupPlan {
                restore: false,
                notice: None
            }
        );
        assert_eq!(
            plan(Startup::Restore, true, true).notice,
            Some(CrashNotice::Restored)
        );
        assert_eq!(
            plan(Startup::NewTab, true, true),
            StartupPlan {
                restore: false,
                notice: Some(CrashNotice::OfferRestore)
            }
        );
        // Nothing to restore: no note.
        assert_eq!(plan(Startup::NewTab, true, false).notice, None);
        assert_eq!(plan(Startup::Restore, true, false).notice, None);
    }
}

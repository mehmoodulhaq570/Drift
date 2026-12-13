//! Decides what should happen to each tab. Returns decisions, never touches the engine.
//!
//! Tiers (cheapest to undo first), measured in Spike B (docs/benchmarks/spike-b.md):
//! `ReduceMemory` (~165 → ~50 MB, no undo cost) → `Suspend` (~15 MB, resumes in ms)
//! → `Discard` (0 MB, 2–3 s reload, page state lost).
//!
//! All durations below are initial values to be tuned by benchmarks in MVP 0.4.

use std::time::Duration;

use super::pressure::MemoryPressure;
use crate::models::{ResourceMode, ResourcePreferences, TabId};

/// The strongest action the policy allows for a tab right now. Ordered by cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TabAction {
    KeepAlive,
    /// WebView2 `MemoryUsageTargetLevel::Low`; scripts keep running.
    ReduceMemory,
    /// WebView2 `TrySuspend` on a hidden view; state kept, timers paused.
    Suspend,
    /// Close the controller; only the tab record remains and the page reloads on return.
    Discard,
}

/// What the policy needs to know about one tab. Built by the tab manager each tick.
#[derive(Clone, Debug)]
pub struct TabResourceInfo {
    pub id: TabId,
    /// The engine holds a view for the tab. A tab without one (not created yet, or discarded)
    /// uses no page memory, so there is nothing to free.
    pub has_view: bool,
    pub is_active: bool,
    pub is_pinned: bool,
    pub is_audible: bool,
    /// Camera, microphone or screen capture in use.
    pub is_capturing: bool,
    /// A download started by the tab is running or paused (ADR 0014).
    pub is_downloading: bool,
    /// How long the page's current load has been running; `None` when it isn't loading.
    pub loading_for: Option<Duration>,
    /// Best-effort signal (e.g. a form with typed text); suspension keeps it, discarding loses it.
    pub has_unsaved_input: bool,
    /// Drift has enough saved state (at least the URL) to recreate the tab.
    pub can_restore: bool,
    pub inactive_for: Duration,
    /// Lower-case host of the tab's page (empty if none), for the never-sleep list.
    pub host: String,
}

/// Per-mode timings. `None` means "never, at this pressure level".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeTimings {
    pub reduce_after: Duration,
    pub suspend_after_normal: Option<Duration>,
    pub suspend_after_elevated: Duration,
    /// Under High pressure, tabs inactive at least this long may be discarded.
    pub discard_min_inactive: Duration,
    /// Upper bound on discards per tick, so pressure is re-measured before closing more.
    pub max_discards_per_tick: usize,
}

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// How long a load in progress protects a tab from the policy.
pub const LOADING_PROTECTION: Duration = secs(30);

const fn mins(m: u64) -> Duration {
    Duration::from_secs(m * 60)
}

impl ModeTimings {
    /// `low_ram`: the machine has ≤ 8 GB of physical memory.
    pub fn for_mode(mode: ResourceMode, low_ram: bool) -> Self {
        match mode {
            ResourceMode::Performance => Self {
                reduce_after: mins(10),
                suspend_after_normal: None,
                suspend_after_elevated: mins(5),
                discard_min_inactive: mins(30),
                max_discards_per_tick: 1,
            },
            ResourceMode::Balanced => Self {
                reduce_after: secs(30),
                suspend_after_normal: Some(if low_ram { mins(5) } else { mins(10) }),
                suspend_after_elevated: mins(1),
                discard_min_inactive: mins(1),
                max_discards_per_tick: 1,
            },
            ResourceMode::MemorySaver => Self {
                reduce_after: secs(10),
                suspend_after_normal: Some(mins(2)),
                suspend_after_elevated: secs(30),
                discard_min_inactive: secs(30),
                max_discards_per_tick: 2,
            },
        }
    }
}

/// The strongest action allowed for one tab, ignoring the per-tick discard budget.
pub fn decide(
    prefs: &ResourcePreferences,
    timings: &ModeTimings,
    pressure: MemoryPressure,
    tab: &TabResourceInfo,
) -> TabAction {
    // No view, nothing to free. Without this, a discarded tab (always the longest idle) would
    // take the discard budget on every tick and no other tab would ever be discarded.
    if !tab.has_view {
        return TabAction::KeepAlive;
    }
    // Hard protections: the user is looking at it, or interrupting it would break something.
    // A load protects the tab only for a while: some pages never report that they finished
    // loading while hidden (seen with github.com), and must not stay protected for ever.
    let loading = tab.loading_for.is_some_and(|d| d < LOADING_PROTECTION);
    if tab.is_active || loading || tab.is_capturing || tab.is_downloading {
        return TabAction::KeepAlive;
    }
    if (prefs.protect_pinned_tabs && tab.is_pinned) || (prefs.protect_audio_tabs && tab.is_audible)
    {
        return TabAction::KeepAlive;
    }

    let idle = tab.inactive_for;
    let mut action = TabAction::KeepAlive;
    if idle >= timings.reduce_after {
        action = TabAction::ReduceMemory;
    }
    let suspend_after = match pressure {
        MemoryPressure::Normal => timings.suspend_after_normal,
        MemoryPressure::Elevated | MemoryPressure::High => Some(timings.suspend_after_elevated),
    };
    if suspend_after.is_some_and(|after| idle >= after) {
        action = TabAction::Suspend;
    }
    if pressure == MemoryPressure::High && idle >= timings.discard_min_inactive {
        action = TabAction::Discard;
    }

    // Soft limits: cap rather than skip, so the cheaper tiers still apply.
    if !prefs.automatic_tab_suspension {
        action = action.min(TabAction::ReduceMemory);
    }
    if !tab.can_restore || tab.has_unsaved_input {
        action = action.min(TabAction::Suspend);
    }
    // The user asked for this site to keep running; the low memory target doesn't stop it.
    if prefs.never_sleeps(&tab.host) {
        action = action.min(TabAction::ReduceMemory);
    }
    action
}

/// Decisions for all tabs this tick. Discards go to the least recently used candidates first,
/// limited by `max_discards_per_tick`; the rest of the discard candidates are suspended.
/// `KeepAlive` tabs are omitted.
pub fn plan(
    prefs: &ResourcePreferences,
    timings: &ModeTimings,
    pressure: MemoryPressure,
    tabs: &[TabResourceInfo],
) -> Vec<(TabId, TabAction)> {
    let mut decisions: Vec<(&TabResourceInfo, TabAction)> = tabs
        .iter()
        .map(|tab| (tab, decide(prefs, timings, pressure, tab)))
        .filter(|(_, action)| *action != TabAction::KeepAlive)
        .collect();
    // Longest-idle first, so the discard budget goes to the least recently used tabs.
    decisions.sort_by_key(|(tab, _)| std::cmp::Reverse(tab.inactive_for));
    let mut discards = 0;
    decisions
        .into_iter()
        .map(|(tab, action)| {
            let action = if action == TabAction::Discard {
                discards += 1;
                if discards > timings.max_discards_per_tick {
                    TabAction::Suspend
                } else {
                    TabAction::Discard
                }
            } else {
                action
            };
            (tab.id, action)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u64, idle: Duration) -> TabResourceInfo {
        TabResourceInfo {
            id: TabId(id),
            has_view: true,
            is_active: false,
            is_pinned: false,
            is_audible: false,
            is_capturing: false,
            is_downloading: false,
            loading_for: None,
            has_unsaved_input: false,
            can_restore: true,
            inactive_for: idle,
            host: "example.com".to_owned(),
        }
    }

    fn decide_with(mode: ResourceMode, pressure: MemoryPressure, t: &TabResourceInfo) -> TabAction {
        let prefs = ResourcePreferences {
            mode,
            ..ResourcePreferences::default()
        };
        decide(&prefs, &ModeTimings::for_mode(mode, false), pressure, t)
    }

    fn balanced(pressure: MemoryPressure, t: &TabResourceInfo) -> TabAction {
        decide_with(ResourceMode::Balanced, pressure, t)
    }

    #[test]
    fn balanced_tiers_under_normal_pressure() {
        assert_eq!(
            balanced(MemoryPressure::Normal, &tab(1, secs(5))),
            TabAction::KeepAlive
        );
        assert_eq!(
            balanced(MemoryPressure::Normal, &tab(1, secs(45))),
            TabAction::ReduceMemory
        );
        assert_eq!(
            balanced(MemoryPressure::Normal, &tab(1, mins(11))),
            TabAction::Suspend
        );
    }

    #[test]
    fn balanced_suspends_sooner_on_low_ram_machines() {
        let prefs = ResourcePreferences::default();
        let low = ModeTimings::for_mode(ResourceMode::Balanced, true);
        let normal = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let t = tab(1, mins(6));
        assert_eq!(
            decide(&prefs, &low, MemoryPressure::Normal, &t),
            TabAction::Suspend
        );
        assert_eq!(
            decide(&prefs, &normal, MemoryPressure::Normal, &t),
            TabAction::ReduceMemory
        );
    }

    #[test]
    fn pressure_escalates_balanced() {
        let t = tab(1, mins(2));
        assert_eq!(
            balanced(MemoryPressure::Normal, &t),
            TabAction::ReduceMemory
        );
        assert_eq!(balanced(MemoryPressure::Elevated, &t), TabAction::Suspend);
        assert_eq!(balanced(MemoryPressure::High, &t), TabAction::Discard);
    }

    #[test]
    fn performance_mode_keeps_tabs_running_and_discards_last() {
        let t = tab(1, mins(20));
        let perf = |p| decide_with(ResourceMode::Performance, p, &t);
        assert_eq!(perf(MemoryPressure::Normal), TabAction::ReduceMemory);
        assert_eq!(perf(MemoryPressure::Elevated), TabAction::Suspend);
        assert_eq!(perf(MemoryPressure::High), TabAction::Suspend);
        let old = tab(2, mins(45));
        assert_eq!(
            decide_with(ResourceMode::Performance, MemoryPressure::High, &old),
            TabAction::Discard
        );
    }

    #[test]
    fn memory_saver_suspends_soonest() {
        let t = tab(1, mins(3));
        assert_eq!(
            decide_with(ResourceMode::MemorySaver, MemoryPressure::Normal, &t),
            TabAction::Suspend
        );
        assert_eq!(
            balanced(MemoryPressure::Normal, &t),
            TabAction::ReduceMemory
        );
    }

    #[test]
    fn protected_tabs_are_never_touched() {
        let mut active = tab(1, mins(60));
        active.is_active = true;
        let mut audible = tab(2, mins(60));
        audible.is_audible = true;
        let mut pinned = tab(3, mins(60));
        pinned.is_pinned = true;
        let mut capturing = tab(4, mins(60));
        capturing.is_capturing = true;
        let mut loading = tab(5, mins(60));
        loading.loading_for = Some(secs(5));
        let mut downloading = tab(6, mins(60));
        downloading.is_downloading = true;
        for t in [active, audible, pinned, capturing, loading, downloading] {
            assert_eq!(
                balanced(MemoryPressure::High, &t),
                TabAction::KeepAlive,
                "{:?}",
                t.id
            );
        }
    }

    #[test]
    fn never_sleep_sites_keep_running_under_any_pressure() {
        let mut music = tab(1, mins(60));
        music.host = "music.youtube.com".to_owned();
        let other = tab(2, mins(60));
        let prefs = ResourcePreferences {
            never_sleep_sites: vec!["youtube.com".to_owned()],
            ..ResourcePreferences::default()
        };
        for mode in [
            ResourceMode::Performance,
            ResourceMode::Balanced,
            ResourceMode::MemorySaver,
        ] {
            let timings = ModeTimings::for_mode(mode, false);
            for pressure in [
                MemoryPressure::Normal,
                MemoryPressure::Elevated,
                MemoryPressure::High,
            ] {
                // Capped at the free, invisible tier.
                assert_eq!(
                    decide(&prefs, &timings, pressure, &music),
                    TabAction::ReduceMemory,
                    "{mode:?} {pressure:?}"
                );
            }
            assert_eq!(
                decide(&prefs, &timings, MemoryPressure::High, &other),
                TabAction::Discard,
                "{mode:?}: other sites are unaffected"
            );
        }
        // Not idle long enough for the low memory target: left alone entirely.
        let mut fresh = tab(3, Duration::from_secs(1));
        fresh.host = "www.youtube.com".to_owned();
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        assert_eq!(
            decide(&prefs, &timings, MemoryPressure::High, &fresh),
            TabAction::KeepAlive
        );
    }

    #[test]
    fn never_sleep_tabs_do_not_use_the_discard_budget() {
        let mut kept = tab(1, mins(90));
        kept.host = "youtube.com".to_owned();
        let other = tab(2, mins(60));
        let prefs = ResourcePreferences {
            never_sleep_sites: vec!["youtube.com".to_owned()],
            ..ResourcePreferences::default()
        };
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let plan = plan(&prefs, &timings, MemoryPressure::High, &[kept, other]);
        assert_eq!(
            plan,
            vec![
                (TabId(1), TabAction::ReduceMemory),
                (TabId(2), TabAction::Discard)
            ]
        );
    }

    #[test]
    fn protections_follow_preferences() {
        let mut pinned = tab(1, mins(60));
        pinned.is_pinned = true;
        let prefs = ResourcePreferences {
            protect_pinned_tabs: false,
            ..ResourcePreferences::default()
        };
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        assert_eq!(
            decide(&prefs, &timings, MemoryPressure::High, &pinned),
            TabAction::Discard
        );
    }

    #[test]
    fn unsaved_input_or_missing_restore_data_caps_at_suspend() {
        let mut typing = tab(1, mins(60));
        typing.has_unsaved_input = true;
        let mut unrestorable = tab(2, mins(60));
        unrestorable.can_restore = false;
        assert_eq!(balanced(MemoryPressure::High, &typing), TabAction::Suspend);
        assert_eq!(
            balanced(MemoryPressure::High, &unrestorable),
            TabAction::Suspend
        );
    }

    #[test]
    fn disabling_automatic_suspension_keeps_only_the_free_tier() {
        let prefs = ResourcePreferences {
            automatic_tab_suspension: false,
            ..ResourcePreferences::default()
        };
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let t = tab(1, mins(60));
        assert_eq!(
            decide(&prefs, &timings, MemoryPressure::High, &t),
            TabAction::ReduceMemory
        );
    }

    #[test]
    fn plan_discards_least_recently_used_within_budget() {
        let prefs = ResourcePreferences::default();
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let mut active = tab(9, mins(0));
        active.is_active = true;
        let tabs = [tab(1, mins(5)), tab(2, mins(50)), tab(3, mins(20)), active];
        let plan = plan(&prefs, &timings, MemoryPressure::High, &tabs);
        assert_eq!(
            plan,
            vec![
                (TabId(2), TabAction::Discard),
                (TabId(3), TabAction::Suspend),
                (TabId(1), TabAction::Suspend),
            ]
        );
    }

    #[test]
    fn tabs_without_a_view_do_not_use_the_discard_budget() {
        // Seen in the 2026-11-08 stress test: the discarded tab, idle longest, was "discarded"
        // again on every tick, so no other tab was discarded during two minutes of High pressure.
        let prefs = ResourcePreferences::default();
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let mut discarded = tab(1, mins(60));
        discarded.has_view = false;
        let tabs = [discarded, tab(2, mins(30)), tab(3, mins(20))];
        assert_eq!(
            plan(&prefs, &timings, MemoryPressure::High, &tabs),
            vec![
                (TabId(2), TabAction::Discard),
                (TabId(3), TabAction::Suspend)
            ]
        );
    }

    #[test]
    fn plan_omits_tabs_that_stay_alive() {
        let prefs = ResourcePreferences::default();
        let timings = ModeTimings::for_mode(ResourceMode::Balanced, false);
        let tabs = [tab(1, secs(1)), tab(2, secs(2))];
        assert!(plan(&prefs, &timings, MemoryPressure::Normal, &tabs).is_empty());
    }

    #[test]
    fn a_load_that_never_finishes_stops_protecting_the_tab() {
        let mut stuck = tab(1, mins(60));
        stuck.loading_for = Some(LOADING_PROTECTION - secs(1));
        assert_eq!(balanced(MemoryPressure::High, &stuck), TabAction::KeepAlive);
        stuck.loading_for = Some(LOADING_PROTECTION);
        assert_eq!(balanced(MemoryPressure::High, &stuck), TabAction::Discard);
    }
}

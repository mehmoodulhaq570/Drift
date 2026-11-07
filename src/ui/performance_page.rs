//! The `drift://performance` page: tab states, the process group's memory and memory pressure.
//! The page is static (written to `%LOCALAPPDATA%\Drift\pages` like the new-tab page); the app
//! sends it a [`Report`] as JSON on every memory reading while it is the active tab.
//! Building the report is pure.

use std::{
    collections::HashMap,
    io,
    path::Path,
    time::{Duration, Instant},
};

use serde::Serialize;

use super::new_tab_page::write_if_changed;
use crate::{
    models::{ProcessKind, ResourceMode, ResourcePreferences, TabId, url_host},
    performance::{
        group_memory::GroupMemory,
        memory_monitor::SystemMemory,
        policy::{LOADING_PROTECTION, TabAction},
        pressure::{MemoryPressure, MemorySample, Thresholds},
    },
    tabs::{lifecycle::Lifecycle, manager::BrowserTab},
};

const PAGE: &str = include_str!("../../assets/pages/performance.html");
pub const FILE_NAME: &str = "performance.html";

/// Writes the page into `folder` unless it is already up to date.
pub fn install(folder: &Path) -> io::Result<()> {
    write_if_changed(folder, FILE_NAME, PAGE)
}

/// Identifies one loaded document of the performance page: the tab and its navigation.
pub type PageLoad = (TabId, Option<u64>);

/// The performance page that should receive reports: the active tab, if it shows the page and
/// has finished loading (its message listener exists only then). Background performance tabs
/// get nothing, so they can sleep like any other tab.
pub fn feed_target(active: Option<&BrowserTab>) -> Option<PageLoad> {
    active
        .filter(|t| t.is_performance_page() && t.lifecycle == Lifecycle::Active && !t.loading)
        .map(|t| (t.id, t.navigation))
}

/// Everything one report is built from: the latest memory reading and the tabs right now.
pub struct ReportInput<'a> {
    /// Mode and the never-sleep list.
    pub preferences: &'a ResourcePreferences,
    pub pressure: MemoryPressure,
    pub thresholds: Thresholds,
    pub system: &'a SystemMemory,
    /// The pressure classifier's view of the reading (includes the group's budget share).
    pub sample: MemorySample,
    pub group: &'a GroupMemory,
    pub sample_cost: Duration,
    pub interval: Duration,
    pub tabs: Vec<&'a BrowserTab>,
    /// The policy's decisions from the latest reading; tabs not listed are kept as they are.
    pub actions: &'a [(TabId, TabAction)],
    pub now: Instant,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub mode: &'static str,
    pub pressure: &'static str,
    /// Why pressure is where it is, in words; empty when memory is fine.
    pub reasons: Vec<String>,
    pub sample_interval_ms: u64,
    pub sample_cost_us: u64,
    pub system: SystemRow,
    pub group: GroupRow,
    /// Present process kinds, largest RAM first.
    pub processes: Vec<KindRow>,
    pub tabs: Vec<TabRow>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemRow {
    pub total_mb: u64,
    pub available_mb: u64,
    pub load_percent: u32,
    pub commit_percent: u32,
    pub low_memory_signal: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRow {
    pub ram_mb: u64,
    pub commit_mb: u64,
    pub processes: u32,
    pub budget_mb: u64,
    pub budget_percent: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindRow {
    pub kind: &'static str,
    pub ram_mb: u64,
    pub commit_mb: u64,
    pub count: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabRow {
    pub title: String,
    pub url: String,
    pub state: &'static str,
    /// Seconds since the tab was last active; `None` for the active tab or one never shown.
    pub idle_seconds: Option<u64>,
    pub protections: Vec<&'static str>,
    /// The strongest step the policy allows for this tab right now.
    pub policy: &'static str,
}

const fn mb(bytes: u64) -> u64 {
    bytes >> 20
}

pub fn report(input: &ReportInput) -> Report {
    let actions: HashMap<TabId, TabAction> = input.actions.iter().copied().collect();
    let mut processes: Vec<KindRow> = input
        .group
        .by_kind
        .iter()
        .map(|(&kind, totals)| KindRow {
            kind: kind_label(kind),
            ram_mb: mb(totals.ram),
            commit_mb: mb(totals.commit),
            count: totals.processes,
        })
        .collect();
    processes.sort_by(|a, b| b.ram_mb.cmp(&a.ram_mb).then(a.kind.cmp(b.kind)));
    Report {
        mode: mode_label(input.preferences.mode),
        pressure: pressure_label(input.pressure),
        reasons: reasons(&input.sample, &input.thresholds, input.pressure),
        sample_interval_ms: input.interval.as_millis() as u64,
        sample_cost_us: input.sample_cost.as_micros() as u64,
        system: SystemRow {
            total_mb: mb(input.system.total_physical),
            available_mb: mb(input.system.available_physical),
            load_percent: input.system.load_percent,
            commit_percent: input.system.commit_percent(),
            low_memory_signal: input.system.low_memory_signal,
        },
        group: GroupRow {
            ram_mb: mb(input.group.total.ram),
            commit_mb: mb(input.group.total.commit),
            processes: input.group.total.processes,
            budget_mb: mb(input.system.group_budget()),
            budget_percent: input.sample.budget_percent,
        },
        processes,
        tabs: input
            .tabs
            .iter()
            .map(|tab| {
                let never_sleep = input.preferences.never_sleeps(&url_host(&tab.url));
                tab_row(tab, actions.get(&tab.id).copied(), never_sleep, input.now)
            })
            .collect(),
    }
}

fn tab_row(tab: &BrowserTab, action: Option<TabAction>, never_sleep: bool, now: Instant) -> TabRow {
    let active = tab.lifecycle == Lifecycle::Active;
    let mut protections = Vec::new();
    if active {
        protections.push("Active");
    }
    if tab.pinned {
        protections.push("Pinned");
    }
    if tab.audible {
        protections.push("Playing audio");
    }
    let load_running = tab
        .load_started
        .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
    if tab.loading && load_running < LOADING_PROTECTION {
        protections.push("Loading");
    }
    if never_sleep {
        protections.push("Never sleep");
    }
    TabRow {
        title: tab.display_title().to_owned(),
        url: tab.display_url().to_owned(),
        state: state_label(tab.lifecycle),
        idle_seconds: if active {
            None
        } else {
            tab.last_active
                .map(|since| now.saturating_duration_since(since).as_secs())
        },
        protections,
        policy: if active {
            "Never touched"
        } else {
            action_label(action.unwrap_or(TabAction::KeepAlive))
        },
    }
}

/// Why pressure is at its level. A level is entered at one threshold and left only below a
/// lower one (hysteresis), so a reading between the two keeps the current level; say so
/// rather than naming the lower level the reading would enter from scratch.
fn reasons(s: &MemorySample, t: &Thresholds, pressure: MemoryPressure) -> Vec<String> {
    let high = pressure == MemoryPressure::High;
    let raised = pressure >= MemoryPressure::Elevated;
    let mut reasons = Vec::new();
    if s.low_memory_signal {
        reasons.push("Windows reports low memory".to_owned());
    }
    let load = s.load_percent;
    if load >= t.high_enter {
        reasons.push(format!(
            "Memory load {load} % (High from {} %)",
            t.high_enter
        ));
    } else if high && load >= t.high_exit {
        reasons.push(format!(
            "Memory load {load} %: stays High until below {} %",
            t.high_exit
        ));
    } else if load >= t.elevated_enter {
        reasons.push(format!(
            "Memory load {load} % (Elevated from {} %)",
            t.elevated_enter
        ));
    } else if raised && load >= t.elevated_exit {
        reasons.push(format!(
            "Memory load {load} %: stays Elevated until below {} %",
            t.elevated_exit
        ));
    }
    let commit = s.commit_percent;
    if commit >= t.commit_high_enter {
        reasons.push(format!(
            "Commit charge {commit} % of the limit (High from {} %)",
            t.commit_high_enter
        ));
    } else if high && commit >= t.commit_high_exit {
        reasons.push(format!(
            "Commit charge {commit} % of the limit: stays High until below {} %",
            t.commit_high_exit
        ));
    }
    let budget = s.budget_percent;
    if budget >= t.budget_enter {
        reasons.push(format!("Drift uses {budget} % of its memory budget"));
    } else if raised && budget >= t.budget_exit {
        reasons.push(format!(
            "Drift uses {budget} % of its memory budget: stays Elevated until below {} %",
            t.budget_exit
        ));
    }
    if reasons.is_empty() && pressure != MemoryPressure::Normal {
        reasons.push("Easing off: the level drops after two calm readings".to_owned());
    }
    reasons
}

fn mode_label(mode: ResourceMode) -> &'static str {
    match mode {
        ResourceMode::Performance => "Performance",
        ResourceMode::Balanced => "Balanced",
        ResourceMode::MemorySaver => "Memory Saver",
    }
}

fn pressure_label(pressure: MemoryPressure) -> &'static str {
    match pressure {
        MemoryPressure::Normal => "Normal",
        MemoryPressure::Elevated => "Elevated",
        MemoryPressure::High => "High",
    }
}

fn kind_label(kind: ProcessKind) -> &'static str {
    match kind {
        ProcessKind::Host => "Drift app (window and tabs)",
        ProcessKind::Browser => "Engine main process",
        ProcessKind::Renderer => "Web pages",
        ProcessKind::Gpu => "Graphics (GPU)",
        ProcessKind::Utility => "Network, audio and storage",
        ProcessKind::Other => "Other",
    }
}

fn state_label(lifecycle: Lifecycle) -> &'static str {
    match lifecycle {
        Lifecycle::NotCreated => "Not loaded yet",
        Lifecycle::Creating => "Starting",
        Lifecycle::Active => "Active",
        Lifecycle::Background { reduced: false } => "Running in background",
        Lifecycle::Background { reduced: true } => "Low memory",
        Lifecycle::Sleeping => "Asleep",
        Lifecycle::Discarded => "Discarded",
    }
}

fn action_label(action: TabAction) -> &'static str {
    match action {
        TabAction::KeepAlive => "Keep running",
        TabAction::ReduceMemory => "Low memory",
        TabAction::Suspend => "Sleep",
        TabAction::Discard => "Discard",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{performance::group_memory::MemoryTotals, tabs::manager::TabManager};

    const MB: u64 = 1 << 20;

    fn system(load: u32) -> SystemMemory {
        SystemMemory {
            total_physical: 16 << 30,
            available_physical: 6 << 30,
            load_percent: load,
            commit_used: 10 << 30,
            commit_limit: 20 << 30,
            low_memory_signal: false,
        }
    }

    fn group() -> GroupMemory {
        let mut by_kind = HashMap::new();
        let t = |ram, commit, processes| MemoryTotals {
            ram: ram * MB,
            commit: commit * MB,
            processes,
        };
        by_kind.insert(ProcessKind::Renderer, t(900, 1100, 8));
        by_kind.insert(ProcessKind::Gpu, t(140, 300, 1));
        by_kind.insert(ProcessKind::Host, t(15, 20, 1));
        GroupMemory {
            total: t(1055, 1420, 10),
            by_kind,
        }
    }

    /// Tab 1 active, tab 2 pinned in the background (idle 90 s, low memory), tab 3 asleep.
    fn tabs(now: Instant) -> TabManager {
        let mut tabs = TabManager::new();
        let ids: Vec<TabId> = ["https://a.test/", "https://b.test/", "https://c.test/"]
            .into_iter()
            .map(|url| tabs.open(url.to_owned()))
            .collect();
        let set = |tabs: &mut TabManager, id, lifecycle, idle: Option<u64>, pinned| {
            let tab = tabs.get_mut(id).unwrap();
            tab.lifecycle = lifecycle;
            tab.last_active = idle.map(|s| now - Duration::from_secs(s));
            tab.pinned = pinned;
        };
        set(&mut tabs, ids[0], Lifecycle::Active, None, false);
        set(
            &mut tabs,
            ids[1],
            Lifecycle::Background { reduced: true },
            Some(90),
            true,
        );
        set(&mut tabs, ids[2], Lifecycle::Sleeping, Some(900), false);
        tabs
    }

    fn build(load: u32, pressure: MemoryPressure, actions: &[(TabId, TabAction)]) -> Report {
        build_with(&ResourcePreferences::default(), load, pressure, actions)
    }

    fn build_with(
        preferences: &ResourcePreferences,
        load: u32,
        pressure: MemoryPressure,
        actions: &[(TabId, TabAction)],
    ) -> Report {
        let now = Instant::now();
        let manager = tabs(now);
        let sys = system(load);
        let group = group();
        report(&ReportInput {
            preferences,
            pressure,
            thresholds: Thresholds::default(),
            system: &sys,
            sample: sys.sample(group.total.ram),
            group: &group,
            sample_cost: Duration::from_micros(250),
            interval: Duration::from_secs(5),
            tabs: manager.iter().collect(),
            actions,
            now,
        })
    }

    #[test]
    fn marks_tabs_on_the_never_sleep_list() {
        let preferences = ResourcePreferences {
            never_sleep_sites: vec!["c.test".to_owned()],
            ..ResourcePreferences::default()
        };
        let r = build_with(&preferences, 50, MemoryPressure::Normal, &[]);
        assert_eq!(r.tabs[2].protections, vec!["Never sleep"]);
        assert!(!r.tabs[1].protections.contains(&"Never sleep"));
    }

    #[test]
    fn summarises_system_group_and_process_kinds() {
        let r = build(50, MemoryPressure::Normal, &[]);
        assert_eq!((r.mode, r.pressure), ("Balanced", "Normal"));
        assert!(r.reasons.is_empty());
        assert_eq!(r.sample_interval_ms, 5000);
        assert_eq!(r.sample_cost_us, 250);
        assert_eq!(r.system.commit_percent, 50);
        assert_eq!(
            r.group,
            GroupRow {
                ram_mb: 1055,
                commit_mb: 1420,
                processes: 10,
                budget_mb: 4096,
                budget_percent: 25,
            }
        );
        let kinds: Vec<_> = r.processes.iter().map(|k| (k.kind, k.ram_mb)).collect();
        assert_eq!(
            kinds,
            vec![
                ("Web pages", 900),
                ("Graphics (GPU)", 140),
                ("Drift app (window and tabs)", 15),
            ]
        );
    }

    #[test]
    fn describes_each_tab_state_idle_time_and_protection() {
        let tab2 = TabId(2);
        let r = build(50, MemoryPressure::Normal, &[(tab2, TabAction::Suspend)]);
        let rows: Vec<_> = r
            .tabs
            .iter()
            .map(|t| (t.state, t.idle_seconds, t.policy))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Active", None, "Never touched"),
                ("Low memory", Some(90), "Sleep"),
                ("Asleep", Some(900), "Keep running"),
            ]
        );
        assert_eq!(r.tabs[0].protections, vec!["Active"]);
        assert_eq!(r.tabs[1].protections, vec!["Pinned"]);
        assert_eq!(r.tabs[1].url, "https://b.test/");
    }

    #[test]
    fn explains_why_pressure_is_up() {
        let r = build(88, MemoryPressure::High, &[]);
        assert_eq!(r.reasons, vec!["Memory load 88 % (High from 85 %)"]);
        let r = build(72, MemoryPressure::Elevated, &[]);
        assert_eq!(r.reasons, vec!["Memory load 72 % (Elevated from 70 %)"]);
        // Below Elevated's entry (70) but above its exit (65): held by hysteresis.
        let r = build(67, MemoryPressure::Elevated, &[]);
        assert_eq!(
            r.reasons,
            vec!["Memory load 67 %: stays Elevated until below 65 %"]
        );
        // Below every exit threshold: the level is about to drop.
        let r = build(60, MemoryPressure::Elevated, &[]);
        assert_eq!(r.reasons.len(), 1);
        assert!(r.reasons[0].starts_with("Easing off"));
    }

    #[test]
    fn high_held_by_hysteresis_says_so_instead_of_naming_elevated() {
        // Seen live: load 83 % while High showed "Elevated from 70 %".
        let r = build(83, MemoryPressure::High, &[]);
        assert_eq!(
            r.reasons,
            vec!["Memory load 83 %: stays High until below 80 %"]
        );
        // Once High has been left, the same reading explains Elevated.
        let r = build(75, MemoryPressure::Elevated, &[]);
        assert_eq!(r.reasons, vec!["Memory load 75 % (Elevated from 70 %)"]);
    }

    #[test]
    fn only_a_loaded_active_performance_page_is_fed() {
        let mut tabs = TabManager::new();
        let page = tabs.open(crate::tabs::manager::PERFORMANCE_URL.to_owned());
        let other = tabs.open("https://a.test/".to_owned());
        let set = |tabs: &mut TabManager, id, lifecycle, loading| {
            let tab = tabs.get_mut(id).unwrap();
            tab.lifecycle = lifecycle;
            tab.loading = loading;
            tab.navigation = Some(7);
        };
        set(&mut tabs, page, Lifecycle::Active, false);
        assert_eq!(feed_target(tabs.get(page)), Some((page, Some(7))));
        set(&mut tabs, page, Lifecycle::Active, true);
        assert_eq!(feed_target(tabs.get(page)), None, "still loading");
        set(
            &mut tabs,
            page,
            Lifecycle::Background { reduced: false },
            false,
        );
        assert_eq!(feed_target(tabs.get(page)), None, "not the active tab");
        set(&mut tabs, other, Lifecycle::Active, false);
        assert_eq!(
            feed_target(tabs.get(other)),
            None,
            "not the performance page"
        );
        assert_eq!(feed_target(None), None);
    }

    #[test]
    fn report_serialises_to_camel_case_json() {
        let json = serde_json::to_string(&build(50, MemoryPressure::Normal, &[])).unwrap();
        assert!(json.contains(r#""sampleCostUs":250"#));
        assert!(json.contains(r#""idleSeconds":null"#));
        assert!(json.contains(r#""budgetPercent":25"#));
    }
}

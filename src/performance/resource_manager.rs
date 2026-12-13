//! Coordinates one resource-management tick: classify pressure, then plan per-tab actions.
//! Executing the actions (hide, TrySuspend, close controller) is the app's job via the engine.

use super::{
    memory_monitor::SystemMemory,
    policy::{self, ModeTimings, TabAction, TabResourceInfo},
    pressure::{MemoryPressure, PressureClassifier, Thresholds},
};
use crate::models::{ResourcePreferences, TabId};

pub struct ResourceManager {
    prefs: ResourcePreferences,
    classifier: PressureClassifier,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    /// Set when the pressure level changed this tick.
    pub pressure_changed: Option<MemoryPressure>,
    pub actions: Vec<(TabId, TabAction)>,
}

impl ResourceManager {
    pub fn new(prefs: ResourcePreferences) -> Self {
        Self {
            prefs,
            classifier: PressureClassifier::new(Thresholds::default()),
        }
    }

    pub fn preferences(&self) -> &ResourcePreferences {
        &self.prefs
    }

    /// Settings changed; the next tick plans with these.
    pub fn set_preferences(&mut self, prefs: ResourcePreferences) {
        self.prefs = prefs;
    }

    pub fn pressure(&self) -> MemoryPressure {
        self.classifier.level()
    }

    /// `group_ram`: private working set of Drift's whole process group, in bytes.
    pub fn tick(
        &mut self,
        memory: &SystemMemory,
        group_ram: u64,
        tabs: &[TabResourceInfo],
    ) -> Tick {
        let pressure_changed = self.classifier.update(memory.sample(group_ram));
        let timings = ModeTimings::for_mode(self.prefs.mode, memory.is_low_ram());
        Tick {
            pressure_changed,
            actions: policy::plan(&self.prefs, &timings, self.classifier.level(), tabs),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn memory(load: u32) -> SystemMemory {
        SystemMemory {
            total_physical: 16 << 30,
            available_physical: 4 << 30,
            load_percent: load,
            commit_used: 10 << 30,
            commit_limit: 20 << 30,
            low_memory_signal: false,
        }
    }

    /// 1.5 GB: about 10 tabs running, well under a 16 GB machine's 4 GB budget.
    const GROUP: u64 = 1536 << 20;

    #[test]
    fn a_group_over_budget_shortens_the_sleep_timer() {
        let mut rm = ResourceManager::new(ResourcePreferences::default());
        // Idle 3 min: at Normal pressure Balanced only lowers its memory target.
        let tabs = [idle_tab(1, 3)];
        let over = 5 << 30;
        rm.tick(&memory(50), over, &tabs);
        let tick = rm.tick(&memory(50), over, &tabs);
        assert_eq!(tick.pressure_changed, Some(MemoryPressure::Elevated));
        assert_eq!(tick.actions, vec![(TabId(1), TabAction::Suspend)]);
    }

    #[test]
    fn budget_is_a_quarter_of_physical_memory() {
        let m = memory(50);
        assert_eq!(m.group_budget(), 4 << 30);
        assert_eq!(m.sample(2 << 30).budget_percent, 50);
        assert_eq!(m.sample(5 << 30).budget_percent, 125);
    }

    fn idle_tab(id: u64, minutes: u64) -> TabResourceInfo {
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
            inactive_for: Duration::from_secs(minutes * 60),
            host: String::new(),
        }
    }

    #[test]
    fn rising_pressure_escalates_actions_after_confirmation() {
        let mut rm = ResourceManager::new(ResourcePreferences::default());
        let tabs = [idle_tab(1, 3)];
        let calm = rm.tick(&memory(50), GROUP, &tabs);
        assert_eq!(calm.actions, vec![(TabId(1), TabAction::ReduceMemory)]);

        assert_eq!(rm.tick(&memory(90), GROUP, &tabs).pressure_changed, None);
        let high = rm.tick(&memory(90), GROUP, &tabs);
        assert_eq!(high.pressure_changed, Some(MemoryPressure::High));
        assert_eq!(high.actions, vec![(TabId(1), TabAction::Discard)]);
    }
}

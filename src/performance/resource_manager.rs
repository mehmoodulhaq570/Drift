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

    pub fn pressure(&self) -> MemoryPressure {
        self.classifier.level()
    }

    pub fn tick(&mut self, memory: &SystemMemory, tabs: &[TabResourceInfo]) -> Tick {
        let pressure_changed = self.classifier.update(memory.sample());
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

    fn idle_tab(id: u64, minutes: u64) -> TabResourceInfo {
        TabResourceInfo {
            id: TabId(id),
            is_active: false,
            is_pinned: false,
            is_audible: false,
            is_capturing: false,
            is_loading: false,
            has_unsaved_input: false,
            can_restore: true,
            inactive_for: Duration::from_secs(minutes * 60),
        }
    }

    #[test]
    fn rising_pressure_escalates_actions_after_confirmation() {
        let mut rm = ResourceManager::new(ResourcePreferences::default());
        let tabs = [idle_tab(1, 3)];
        let calm = rm.tick(&memory(50), &tabs);
        assert_eq!(calm.actions, vec![(TabId(1), TabAction::ReduceMemory)]);

        assert_eq!(rm.tick(&memory(90), &tabs).pressure_changed, None);
        let high = rm.tick(&memory(90), &tabs);
        assert_eq!(high.pressure_changed, Some(MemoryPressure::High));
        assert_eq!(high.actions, vec![(TabId(1), TabAction::Discard)]);
    }
}

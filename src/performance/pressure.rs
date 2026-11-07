//! System memory pressure with hysteresis, so tabs are not suspended and resumed
//! repeatedly while memory hovers around a threshold.

/// Objective system state; the user's `ResourceMode` decides how to react to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryPressure {
    Normal,
    Elevated,
    High,
}

/// One reading of system memory, reduced to what classification needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySample {
    /// Physical memory in use, 0–100 (Windows "memory load").
    pub load_percent: u32,
    /// Commit charge as a share of the commit limit, 0–100.
    pub commit_percent: u32,
    /// Windows' own low-memory notification is signalled.
    pub low_memory_signal: bool,
    /// Drift's process group (RAM) as a share of its soft budget, 0–100+.
    pub budget_percent: u32,
}

/// Enter/exit thresholds in percent. Exit is lower than enter (hysteresis).
/// Initial values from ADR 0004; tuned in MVP 0.4.
#[derive(Clone, Copy, Debug)]
pub struct Thresholds {
    pub elevated_enter: u32,
    pub elevated_exit: u32,
    pub high_enter: u32,
    pub high_exit: u32,
    pub commit_high_enter: u32,
    pub commit_high_exit: u32,
    /// Group RAM vs. its soft budget (ARCHITECTURE.md §9.2): over it means Elevated.
    pub budget_enter: u32,
    pub budget_exit: u32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            elevated_enter: 70,
            elevated_exit: 65,
            high_enter: 85,
            high_exit: 80,
            commit_high_enter: 90,
            commit_high_exit: 85,
            budget_enter: 100,
            budget_exit: 95,
        }
    }
}

/// Consecutive samples that must agree before the level changes (5 s apart → 10 s).
const CONFIRMATIONS: u8 = 2;

pub struct PressureClassifier {
    thresholds: Thresholds,
    level: MemoryPressure,
    candidate: Option<(MemoryPressure, u8)>,
}

impl PressureClassifier {
    pub fn new(thresholds: Thresholds) -> Self {
        Self {
            thresholds,
            level: MemoryPressure::Normal,
            candidate: None,
        }
    }

    pub fn level(&self) -> MemoryPressure {
        self.level
    }

    /// Feeds one sample; returns the new level if it changed.
    pub fn update(&mut self, sample: MemorySample) -> Option<MemoryPressure> {
        let target = self.target_for(sample);
        if target == self.level {
            self.candidate = None;
            return None;
        }
        // Windows saying memory is low is authoritative: no confirmation needed.
        let immediate = sample.low_memory_signal && target == MemoryPressure::High;
        let seen = match self.candidate {
            Some((level, n)) if level == target => n + 1,
            _ => 1,
        };
        if immediate || seen >= CONFIRMATIONS {
            self.level = target;
            self.candidate = None;
            Some(target)
        } else {
            self.candidate = Some((target, seen));
            None
        }
    }

    /// The level this sample points to, given where we are now (sticky on the way down).
    fn target_for(&self, s: MemorySample) -> MemoryPressure {
        let t = &self.thresholds;
        let in_high = self.level == MemoryPressure::High;
        let in_elevated_or_high = self.level >= MemoryPressure::Elevated;
        let high = s.low_memory_signal
            || s.load_percent >= t.high_enter
            || s.commit_percent >= t.commit_high_enter
            || (in_high
                && (s.load_percent >= t.high_exit || s.commit_percent >= t.commit_high_exit));
        if high {
            MemoryPressure::High
        } else if s.load_percent >= t.elevated_enter
            || s.budget_percent >= t.budget_enter
            || (in_elevated_or_high
                && (s.load_percent >= t.elevated_exit || s.budget_percent >= t.budget_exit))
        {
            MemoryPressure::Elevated
        } else {
            MemoryPressure::Normal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(load: u32, commit: u32) -> MemorySample {
        with_budget(load, commit, 30)
    }

    fn with_budget(load: u32, commit: u32, budget: u32) -> MemorySample {
        MemorySample {
            load_percent: load,
            commit_percent: commit,
            low_memory_signal: false,
            budget_percent: budget,
        }
    }

    fn classifier() -> PressureClassifier {
        PressureClassifier::new(Thresholds::default())
    }

    #[test]
    fn needs_two_agreeing_samples_to_change() {
        let mut c = classifier();
        assert_eq!(c.update(s(75, 40)), None);
        assert_eq!(c.update(s(75, 40)), Some(MemoryPressure::Elevated));
        assert_eq!(c.level(), MemoryPressure::Elevated);
    }

    #[test]
    fn a_single_spike_is_ignored() {
        let mut c = classifier();
        assert_eq!(c.update(s(90, 40)), None);
        assert_eq!(c.update(s(50, 40)), None);
        assert_eq!(c.update(s(90, 40)), None);
        assert_eq!(c.level(), MemoryPressure::Normal);
    }

    #[test]
    fn hysteresis_holds_level_between_exit_and_enter() {
        let mut c = classifier();
        c.update(s(88, 40));
        c.update(s(88, 40));
        assert_eq!(c.level(), MemoryPressure::High);
        // 82 % is below High's entry (85) but above its exit (80): stay High.
        assert_eq!(c.update(s(82, 40)), None);
        assert_eq!(c.update(s(82, 40)), None);
        assert_eq!(c.level(), MemoryPressure::High);
        // 68 %: leaves High, but stays Elevated (above Elevated's exit of 65).
        c.update(s(68, 40));
        assert_eq!(c.update(s(68, 40)), Some(MemoryPressure::Elevated));
        c.update(s(60, 40));
        assert_eq!(c.update(s(60, 40)), Some(MemoryPressure::Normal));
    }

    #[test]
    fn commit_pressure_alone_means_high() {
        let mut c = classifier();
        c.update(s(50, 92));
        assert_eq!(c.update(s(50, 92)), Some(MemoryPressure::High));
    }

    #[test]
    fn windows_low_memory_signal_is_immediate() {
        let mut c = classifier();
        let signal = MemorySample {
            load_percent: 60,
            commit_percent: 50,
            low_memory_signal: true,
            budget_percent: 30,
        };
        assert_eq!(c.update(signal), Some(MemoryPressure::High));
    }

    #[test]
    fn group_over_its_budget_means_elevated_even_with_free_system_memory() {
        let mut c = classifier();
        c.update(with_budget(40, 40, 105));
        assert_eq!(
            c.update(with_budget(40, 40, 105)),
            Some(MemoryPressure::Elevated)
        );
        // 97 % of the budget: under entry, over exit, so it stays Elevated.
        c.update(with_budget(40, 40, 97));
        assert_eq!(c.update(with_budget(40, 40, 97)), None);
        assert_eq!(c.level(), MemoryPressure::Elevated);
        c.update(with_budget(40, 40, 90));
        assert_eq!(
            c.update(with_budget(40, 40, 90)),
            Some(MemoryPressure::Normal)
        );
    }

    #[test]
    fn group_budget_never_raises_pressure_to_high() {
        let mut c = classifier();
        c.update(with_budget(40, 40, 300));
        c.update(with_budget(40, 40, 300));
        assert_eq!(c.level(), MemoryPressure::Elevated);
    }

    #[test]
    fn leaving_high_with_the_group_over_budget_lands_on_elevated() {
        let mut c = classifier();
        c.update(with_budget(90, 40, 100));
        c.update(with_budget(90, 40, 100));
        assert_eq!(c.level(), MemoryPressure::High);
        c.update(with_budget(50, 40, 96));
        assert_eq!(
            c.update(with_budget(50, 40, 96)),
            Some(MemoryPressure::Elevated)
        );
    }
}

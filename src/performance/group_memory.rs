//! Memory of Drift's whole process group (ARCHITECTURE.md §5.3, §9.1): `drift.exe` plus every
//! engine process. Pure bookkeeping; the readings come from `sampler`.

use std::{collections::HashMap, time::Duration};

use super::pressure::MemoryPressure;
use crate::{
    models::{EngineProcess, ProcessKind},
    platform::process::ProcessMemory,
};

/// Sampling interval: every 5 s normally, every second once memory is tight, so the pressure
/// level (two agreeing samples) reacts within seconds.
pub fn sample_interval(pressure: MemoryPressure) -> Duration {
    match pressure {
        MemoryPressure::Normal => Duration::from_secs(5),
        MemoryPressure::Elevated | MemoryPressure::High => Duration::from_secs(1),
    }
}

/// Totals for the group or one kind of process, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryTotals {
    /// Sum of private working sets ("RAM" in the benchmarks).
    pub ram: u64,
    /// Sum of private bytes ("commit" in the benchmarks).
    pub commit: u64,
    pub processes: u32,
}

impl MemoryTotals {
    fn add(&mut self, memory: ProcessMemory) {
        self.ram += memory.private_working_set;
        self.commit += memory.private_bytes;
        self.processes += 1;
    }
}

/// One reading of the whole group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupMemory {
    pub total: MemoryTotals,
    pub by_kind: HashMap<ProcessKind, MemoryTotals>,
}

impl GroupMemory {
    pub fn sum(readings: impl IntoIterator<Item = (ProcessKind, ProcessMemory)>) -> Self {
        let mut group = Self::default();
        for (kind, memory) in readings {
            group.total.add(memory);
            group.by_kind.entry(kind).or_default().add(memory);
        }
        group
    }

    pub fn kind(&self, kind: ProcessKind) -> MemoryTotals {
        self.by_kind.get(&kind).copied().unwrap_or_default()
    }
}

/// Brings the set of tracked processes in line with `wanted`: keeps what is still there, opens
/// what is new (skipping processes that can't be opened, e.g. already exited) and drops the rest.
pub fn reconcile<H>(
    tracked: &mut HashMap<EngineProcess, H>,
    wanted: &[EngineProcess],
    mut open: impl FnMut(u32) -> Option<H>,
) {
    tracked.retain(|process, _| wanted.contains(process));
    for process in wanted {
        if !tracked.contains_key(process)
            && let Some(handle) = open(process.pid)
        {
            tracked.insert(*process, handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn mem(ram_mb: u64, commit_mb: u64) -> ProcessMemory {
        ProcessMemory {
            private_working_set: ram_mb * MB,
            private_bytes: commit_mb * MB,
        }
    }

    fn process(pid: u32, kind: ProcessKind) -> EngineProcess {
        EngineProcess { pid, kind }
    }

    #[test]
    fn sums_the_group_and_each_kind() {
        let group = GroupMemory::sum([
            (ProcessKind::Host, mem(15, 20)),
            (ProcessKind::Browser, mem(100, 120)),
            (ProcessKind::Renderer, mem(200, 250)),
            (ProcessKind::Renderer, mem(50, 60)),
            (ProcessKind::Gpu, mem(140, 300)),
        ]);
        assert_eq!(
            group.total,
            MemoryTotals {
                ram: 505 * MB,
                commit: 750 * MB,
                processes: 5,
            }
        );
        assert_eq!(group.kind(ProcessKind::Renderer).ram, 250 * MB);
        assert_eq!(group.kind(ProcessKind::Renderer).processes, 2);
        assert_eq!(group.kind(ProcessKind::Gpu).commit, 300 * MB);
        assert_eq!(group.kind(ProcessKind::Utility), MemoryTotals::default());
    }

    #[test]
    fn samples_faster_under_pressure() {
        assert_eq!(
            sample_interval(MemoryPressure::Normal),
            Duration::from_secs(5)
        );
        assert_eq!(
            sample_interval(MemoryPressure::Elevated),
            Duration::from_secs(1)
        );
        assert_eq!(
            sample_interval(MemoryPressure::High),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn reconcile_keeps_existing_opens_new_and_drops_gone() {
        let mut tracked = HashMap::new();
        let mut opened = Vec::new();
        let mut open = |pid: u32| {
            opened.push(pid);
            Some(pid * 10)
        };
        let first = [
            process(1, ProcessKind::Browser),
            process(2, ProcessKind::Renderer),
        ];
        reconcile(&mut tracked, &first, &mut open);
        let second = [
            process(1, ProcessKind::Browser),
            process(3, ProcessKind::Gpu),
        ];
        reconcile(&mut tracked, &second, &mut open);
        assert_eq!(opened, vec![1, 2, 3], "process 1 is not reopened");
        assert_eq!(tracked.len(), 2);
        assert!(!tracked.contains_key(&process(2, ProcessKind::Renderer)));
        assert_eq!(tracked[&process(3, ProcessKind::Gpu)], 30);
    }

    #[test]
    fn reconcile_skips_processes_that_cannot_be_opened() {
        let mut tracked: HashMap<EngineProcess, u32> = HashMap::new();
        reconcile(&mut tracked, &[process(7, ProcessKind::Renderer)], |_| None);
        assert!(tracked.is_empty());
    }
}

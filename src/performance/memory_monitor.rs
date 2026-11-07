//! Reads system memory state from Windows (stage 3 of the resource-preference plan).

use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        Memory::{
            CreateMemoryResourceNotification, LowMemoryResourceNotification,
            QueryMemoryResourceNotification,
        },
        ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
};

use super::pressure::MemorySample;

const GIB: u64 = 1024 * 1024 * 1024;

/// One reading of system-wide memory.
#[derive(Clone, Copy, Debug)]
pub struct SystemMemory {
    pub total_physical: u64,
    pub available_physical: u64,
    pub load_percent: u32,
    pub commit_used: u64,
    pub commit_limit: u64,
    pub low_memory_signal: bool,
}

impl SystemMemory {
    /// Machines with ≤ 8 GB of RAM get shorter sleep timers (ADR 0004).
    pub fn is_low_ram(&self) -> bool {
        self.total_physical <= 8 * GIB + GIB / 2
    }

    pub fn commit_percent(&self) -> u32 {
        if self.commit_limit == 0 {
            return 0;
        }
        (self.commit_used.saturating_mul(100) / self.commit_limit) as u32
    }

    /// Soft budget for Drift's whole process group: a quarter of physical memory
    /// (ARCHITECTURE.md §9.2; initial value, tuned by the 0.4 stress test).
    pub fn group_budget(&self) -> u64 {
        self.total_physical / 4
    }

    /// `group_ram`: private working set of Drift's process group, in bytes.
    pub fn sample(&self, group_ram: u64) -> MemorySample {
        let budget_percent = group_ram
            .saturating_mul(100)
            .checked_div(self.group_budget())
            .map_or(0, |p| u32::try_from(p).unwrap_or(u32::MAX));
        MemorySample {
            load_percent: self.load_percent,
            commit_percent: self.commit_percent(),
            low_memory_signal: self.low_memory_signal,
            budget_percent,
        }
    }
}

/// Holds the Windows low-memory notification handle for the life of the monitor.
pub struct MemoryMonitor {
    low_memory: Option<HANDLE>,
}

impl MemoryMonitor {
    pub fn new() -> Self {
        // SAFETY: creates a kernel notification object owned by self and closed on drop.
        let low_memory =
            unsafe { CreateMemoryResourceNotification(LowMemoryResourceNotification) }.ok();
        Self { low_memory }
    }

    pub fn read(&self) -> windows::core::Result<SystemMemory> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let mut perf = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        // SAFETY: both structs are correctly sized and initialised with their size fields.
        unsafe {
            GlobalMemoryStatusEx(&mut status)?;
            GetPerformanceInfo(&mut perf, perf.cb)?;
        }
        let page = perf.PageSize as u64;
        Ok(SystemMemory {
            total_physical: status.ullTotalPhys,
            available_physical: status.ullAvailPhys,
            load_percent: status.dwMemoryLoad,
            commit_used: perf.CommitTotal as u64 * page,
            commit_limit: perf.CommitLimit as u64 * page,
            low_memory_signal: self.low_memory_signalled(),
        })
    }

    fn low_memory_signalled(&self) -> bool {
        let Some(handle) = self.low_memory else {
            return false;
        };
        let mut state = windows::core::BOOL::default();
        // SAFETY: handle is a live memory-resource notification owned by self.
        unsafe { QueryMemoryResourceNotification(handle, &mut state) }.is_ok() && state.as_bool()
    }
}

impl Drop for MemoryMonitor {
    fn drop(&mut self) {
        if let Some(handle) = self.low_memory {
            // SAFETY: the handle was created by this monitor and is closed exactly once.
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}

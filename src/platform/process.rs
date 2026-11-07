//! Memory counters of other processes (the engine's process group) and of Drift itself.

use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
            PROCESS_MEMORY_COUNTERS_EX2,
        },
        Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

/// One process's memory, in bytes. Same counters as the benchmark scripts:
/// `private_working_set` is "RAM", `private_bytes` is "commit".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemory {
    /// Private pages resident in RAM. On Windows builds without
    /// `PROCESS_MEMORY_COUNTERS_EX2` this is the whole working set, shared pages included.
    pub private_working_set: u64,
    /// Private committed memory (counts against the system commit limit).
    pub private_bytes: u64,
}

/// An open handle to a process, kept for as long as the process is in the group so a reused
/// process id can never be mistaken for it. Closed on drop.
pub struct ProcessHandle {
    handle: HANDLE,
    /// The pseudo handle of the current process must not be closed.
    owned: bool,
}

// SAFETY: a process handle is a kernel object reference, usable from any thread.
unsafe impl Send for ProcessHandle {}

impl ProcessHandle {
    pub fn open(pid: u32) -> windows::core::Result<Self> {
        // SAFETY: plain query-only open; the handle is owned by the result and closed on drop.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
        Ok(Self {
            handle,
            owned: true,
        })
    }

    /// Drift's own process.
    pub fn current() -> Self {
        Self {
            // SAFETY: returns a pseudo handle that is always valid and needs no closing.
            handle: unsafe { GetCurrentProcess() },
            owned: false,
        }
    }

    pub fn memory(&self) -> windows::core::Result<ProcessMemory> {
        let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // SAFETY: the struct is correctly sized and starts with PROCESS_MEMORY_COUNTERS;
        // the handle has PROCESS_QUERY_LIMITED_INFORMATION access.
        let read = unsafe {
            GetProcessMemoryInfo(
                self.handle,
                (&raw mut ex2).cast::<PROCESS_MEMORY_COUNTERS>(),
                ex2.cb,
            )
        };
        if read.is_ok() {
            return Ok(ProcessMemory {
                private_working_set: ex2.PrivateWorkingSetSize as u64,
                private_bytes: ex2.PrivateUsage as u64,
            });
        }
        // Older Windows 10 builds only know the EX layout.
        let mut ex = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: as above, with the smaller EX layout.
        unsafe {
            GetProcessMemoryInfo(
                self.handle,
                (&raw mut ex).cast::<PROCESS_MEMORY_COUNTERS>(),
                ex.cb,
            )?;
        }
        Ok(ProcessMemory {
            private_working_set: ex.WorkingSetSize as u64,
            private_bytes: ex.PrivateUsage as u64,
        })
    }
}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: the handle came from OpenProcess and is closed exactly once.
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_memory_through_both_handle_kinds() {
        let current = ProcessHandle::current()
            .memory()
            .expect("own process is readable");
        assert!(current.private_working_set > 0 && current.private_bytes > 0);
        let opened = ProcessHandle::open(std::process::id())
            .and_then(|h| h.memory())
            .expect("own process can be opened");
        assert!(opened.private_bytes > 0);
    }
}

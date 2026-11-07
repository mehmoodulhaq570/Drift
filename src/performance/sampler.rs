//! The monitor thread (ADR 0003, ARCHITECTURE.md §5.1): samples system memory and the process
//! group's memory off the UI thread, keeps the latest reading and wakes the UI thread to read it.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use tracing::{debug, warn};

use super::{
    group_memory::{self, GroupMemory},
    memory_monitor::{MemoryMonitor, SystemMemory},
};
use crate::{
    models::{EngineProcess, ProcessKind},
    platform::process::ProcessHandle,
};

/// One reading, taken on the monitor thread.
#[derive(Clone, Debug)]
pub struct MemorySnapshot {
    pub system: SystemMemory,
    pub group: GroupMemory,
    /// How long taking this reading took (monitor overhead, target < 0.1 % CPU).
    pub took: Duration,
}

enum Control {
    /// The engine's current processes; `drift.exe` is always included by the sampler.
    Processes(Vec<EngineProcess>),
    Interval(Duration),
}

type Latest = Arc<Mutex<Option<MemorySnapshot>>>;

/// Handle to the monitor thread; stops and joins it on drop.
pub struct Sampler {
    control: Option<Sender<Control>>,
    latest: Latest,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    /// Starts sampling every `interval`; `notify` runs on the monitor thread after each reading.
    pub fn start(interval: Duration, notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (control, receiver) = mpsc::channel();
        let latest = Latest::default();
        let slot = latest.clone();
        let thread = thread::Builder::new()
            .name("drift-monitor".into())
            .spawn(move || run(receiver, interval, &slot, notify))?;
        Ok(Self {
            control: Some(control),
            latest,
            thread: Some(thread),
        })
    }

    pub fn set_processes(&self, processes: Vec<EngineProcess>) {
        self.send(Control::Processes(processes));
    }

    pub fn set_interval(&self, interval: Duration) {
        self.send(Control::Interval(interval));
    }

    /// The newest reading not taken yet.
    pub fn take(&self) -> Option<MemorySnapshot> {
        lock(&self.latest).take()
    }

    fn send(&self, message: Control) {
        if let Some(control) = &self.control
            && control.send(message).is_err()
        {
            warn!("memory monitor thread is gone");
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // Disconnecting the channel ends the thread's loop.
        self.control = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            warn!("memory monitor thread panicked");
        }
    }
}

/// A poisoned slot only means a reading was being written when a thread panicked; the value
/// is still a whole `Option`, so keep using it.
fn lock(latest: &Latest) -> std::sync::MutexGuard<'_, Option<MemorySnapshot>> {
    latest.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(
    receiver: mpsc::Receiver<Control>,
    mut interval: Duration,
    latest: &Latest,
    notify: impl Fn(),
) {
    let monitor = MemoryMonitor::new();
    let host = ProcessHandle::current();
    let mut tracked: HashMap<EngineProcess, ProcessHandle> = HashMap::new();
    let mut next = Instant::now() + interval;
    loop {
        match receiver.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Control::Processes(processes)) => {
                group_memory::reconcile(&mut tracked, &processes, |pid| {
                    ProcessHandle::open(pid)
                        .inspect_err(|e| debug!(pid, error = %e, "can't open engine process"))
                        .ok()
                });
                continue;
            }
            Ok(Control::Interval(new)) => {
                // Shorter: take the next reading sooner. Longer: from the next reading on.
                next = next.min(Instant::now() + new);
                interval = new;
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let started = Instant::now();
        match monitor.read() {
            Ok(system) => {
                let readings = std::iter::once((ProcessKind::Host, &host))
                    .chain(tracked.iter().map(|(p, h)| (p.kind, h)))
                    // A process that exited since the last update is simply left out.
                    .filter_map(|(kind, handle)| handle.memory().ok().map(|m| (kind, m)));
                let group = GroupMemory::sum(readings);
                *lock(latest) = Some(MemorySnapshot {
                    system,
                    group,
                    took: started.elapsed(),
                });
                notify();
            }
            Err(e) => warn!(error = %e, "system memory sample failed"),
        }
        next = Instant::now() + interval;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn samples_the_host_and_wakes_the_caller() {
        let (woke, wakes) = channel();
        let sampler = Sampler::start(Duration::from_millis(10), move || {
            let _ = woke.send(());
        })
        .expect("monitor thread starts");
        wakes
            .recv_timeout(Duration::from_secs(5))
            .expect("a reading arrives");
        let snapshot = sampler.take().expect("the reading is kept");
        assert_eq!(snapshot.group.kind(ProcessKind::Host).processes, 1);
        assert!(snapshot.group.total.ram > 0);
        assert!(snapshot.system.total_physical > 0);
    }

    #[test]
    fn tracks_engine_processes_it_is_given() {
        let (woke, wakes) = channel();
        let sampler = Sampler::start(Duration::from_millis(10), move || {
            let _ = woke.send(());
        })
        .expect("monitor thread starts");
        // Our own process stands in for an engine process.
        sampler.set_processes(vec![EngineProcess {
            pid: std::process::id(),
            kind: ProcessKind::Renderer,
        }]);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            wakes
                .recv_timeout(Duration::from_secs(5))
                .expect("readings keep arriving");
            if let Some(s) = sampler.take()
                && s.group.kind(ProcessKind::Renderer).processes == 1
            {
                assert_eq!(s.group.total.processes, 2);
                break;
            }
            assert!(Instant::now() < deadline, "renderer never sampled");
        }
    }
}

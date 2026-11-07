//! Adaptive resource management (ARCHITECTURE.md §9, ADR 0004, ADR 0005).
//!
//! `pressure`, `policy` and `group_memory` are pure and unit-tested; `memory_monitor` reads
//! system memory; `sampler` runs the monitor thread that reads it together with the process
//! group's memory; `resource_manager` ties them together once per reading.

pub mod group_memory;
pub mod memory_monitor;
pub mod policy;
pub mod pressure;
pub mod resource_manager;
pub mod sampler;

//! Adaptive resource management (ARCHITECTURE.md §9, ADR 0004, ADR 0005).
//!
//! `pressure` and `policy` are pure and unit-tested; `memory_monitor` reads Windows;
//! `resource_manager` ties them together once per sampling tick.

pub mod memory_monitor;
pub mod policy;
pub mod pressure;
pub mod resource_manager;

//! Drift browser entry point.
//!
//! MVP 0 is in progress: the custom-frame prototype lives in `examples/spike_a_frame.rs`
//! (`cargo run --example spike_a_frame`). The real application window lands in MVP 0.1.

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Drift starting");
    tracing::info!("No application window yet — run `cargo run --example spike_a_frame`.");
}

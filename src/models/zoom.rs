//! Page zoom in whole percents: the steps Ctrl+Plus and Ctrl+Minus go through, and conversion
//! from the engine's zoom factor.

/// Pages start at this zoom.
pub const DEFAULT_PERCENT: u16 = 100;
/// The steps, as in Chrome and Edge.
const STEPS: [u16; 17] = [
    25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400, 500,
];
pub const MIN_PERCENT: u16 = STEPS[0];
pub const MAX_PERCENT: u16 = STEPS[STEPS.len() - 1];

/// The next step up from `percent` (which may lie between steps, after Ctrl+wheel).
pub fn zoom_in(percent: u16) -> u16 {
    STEPS
        .iter()
        .copied()
        .find(|&s| s > percent)
        .unwrap_or(MAX_PERCENT)
}

/// The next step down from `percent`.
pub fn zoom_out(percent: u16) -> u16 {
    STEPS
        .iter()
        .rev()
        .copied()
        .find(|&s| s < percent)
        .unwrap_or(MIN_PERCENT)
}

/// The engine's zoom factor (1.0 = 100 %) in whole percents, within the supported range.
pub fn percent_from_factor(factor: f64) -> u16 {
    if !factor.is_finite() {
        return DEFAULT_PERCENT;
    }
    // Clamped first, so the cast can't overflow or go negative.
    (factor * 100.0)
        .round()
        .clamp(f64::from(MIN_PERCENT), f64::from(MAX_PERCENT)) as u16
}

pub fn factor_from_percent(percent: u16) -> f64 {
    f64::from(percent.clamp(MIN_PERCENT, MAX_PERCENT)) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_up_and_down_and_stop_at_the_ends() {
        assert_eq!(zoom_in(100), 110);
        assert_eq!(zoom_out(100), 90);
        assert_eq!(zoom_in(500), 500);
        assert_eq!(zoom_out(25), 25);
        // Between steps (Ctrl+wheel): the next step in that direction.
        assert_eq!(zoom_in(115), 125);
        assert_eq!(zoom_out(115), 110);
    }

    #[test]
    fn factors_round_to_percents_within_range() {
        assert_eq!(percent_from_factor(1.0), 100);
        assert_eq!(percent_from_factor(1.249_999), 125);
        assert_eq!(percent_from_factor(0.1), MIN_PERCENT);
        assert_eq!(percent_from_factor(9.0), MAX_PERCENT);
        assert_eq!(percent_from_factor(f64::NAN), DEFAULT_PERCENT);
        assert_eq!(factor_from_percent(125), 1.25);
        assert_eq!(factor_from_percent(1_000), 5.0);
    }
}

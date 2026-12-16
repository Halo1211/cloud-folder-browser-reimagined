//! Resizable file panes: split maths, keyboard steps and persistence.

pub const FILE_PANE_MIN_PX: f32 = 300.0;
const DEFAULT_SPLIT_PERCENT: f32 = 50.0;
const KEY_STEP_PERCENT: f32 = 2.0;
const KEY_STEP_LARGE_PERCENT: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitRange {
    pub min: f32,
    pub max: f32,
}

/// Valid percentage range for the left pane at a given available width.
pub fn split_range_percent(available_px: f32) -> SplitRange {
    if !available_px.is_finite() || available_px <= FILE_PANE_MIN_PX * 2.0 {
        return SplitRange {
            min: DEFAULT_SPLIT_PERCENT,
            max: DEFAULT_SPLIT_PERCENT,
        };
    }
    let min = FILE_PANE_MIN_PX / available_px * 100.0;
    SplitRange {
        min,
        max: 100.0 - min,
    }
}

/// Clamps a split percentage so both panes keep at least the minimum width.
pub fn clamp_split_percent(percent: f32, available_px: f32) -> f32 {
    if !percent.is_finite() {
        return DEFAULT_SPLIT_PERCENT;
    }
    let range = split_range_percent(available_px);
    percent.clamp(range.min, range.max)
}

/// New split for a separator key press, or `None` when the key does not
/// resize. Arrows step 2% (Shift: 10%), PageUp/PageDown like the arrows,
/// Home/End jump to the valid extremes.
pub fn split_percent_for_keyboard(
    current_percent: f32,
    key: &str,
    available_px: f32,
    shift: bool,
) -> Option<f32> {
    let step = if shift {
        KEY_STEP_LARGE_PERCENT
    } else {
        KEY_STEP_PERCENT
    };
    let range = split_range_percent(available_px);
    match key {
        "ArrowRight" | "ArrowUp" | "PageUp" => {
            Some(clamp_split_percent(current_percent + step, available_px))
        }
        "ArrowLeft" | "ArrowDown" | "PageDown" => {
            Some(clamp_split_percent(current_percent - step, available_px))
        }
        "Home" => Some(range.min),
        "End" => Some(range.max),
        _ => None,
    }
}

/// Normalizes a stored split: values outside (0, 100) fall back to 50.
pub fn normalize_split_percent(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 && value < 100.0 {
        value
    } else {
        DEFAULT_SPLIT_PERCENT
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FILE_PANE_MIN_PX, clamp_split_percent, normalize_split_percent, split_percent_for_keyboard,
        split_range_percent,
    };

    // Available pane width (window width minus workspace padding and the
    // separator track) at the F1 sizes.
    const AVAILABLE_AT_MINIMUM: f32 = 900.0 - 24.0 - 10.0;
    const AVAILABLE_AT_DEFAULT: f32 = 1000.0 - 24.0 - 10.0;
    const AVAILABLE_AT_WIDE: f32 = 2560.0 - 40.0 - 16.0;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} != {b}");
    }

    #[test]
    fn keeps_both_panes_at_or_above_the_minimum_at_the_minimum_window_size() {
        let range = split_range_percent(AVAILABLE_AT_MINIMUM);
        close(range.min, FILE_PANE_MIN_PX / AVAILABLE_AT_MINIMUM * 100.0);
        close(range.max, 100.0 - range.min);
        close(clamp_split_percent(98.0, AVAILABLE_AT_MINIMUM), range.max);
        close(clamp_split_percent(2.0, AVAILABLE_AT_MINIMUM), range.min);
        assert_eq!(clamp_split_percent(50.0, AVAILABLE_AT_MINIMUM), 50.0);
    }

    #[test]
    fn re_clamps_a_wide_screen_split_when_the_window_shrinks() {
        let effective = clamp_split_percent(90.0, AVAILABLE_AT_DEFAULT);
        assert!(effective < 90.0);
        assert!(effective * AVAILABLE_AT_DEFAULT / 100.0 >= FILE_PANE_MIN_PX - 0.001);
        assert!((100.0 - effective) * AVAILABLE_AT_DEFAULT / 100.0 >= FILE_PANE_MIN_PX - 0.001);
    }

    #[test]
    fn allows_a_wide_range_on_a_wide_screen() {
        let range = split_range_percent(AVAILABLE_AT_WIDE);
        assert!(range.min < 20.0);
        assert!(range.max > 80.0);
        assert_eq!(clamp_split_percent(85.0, AVAILABLE_AT_WIDE), 85.0);
    }

    #[test]
    fn falls_back_to_an_even_split_when_there_is_no_room() {
        assert_eq!(
            split_range_percent(400.0),
            super::SplitRange {
                min: 50.0,
                max: 50.0
            }
        );
        assert_eq!(clamp_split_percent(80.0, 400.0), 50.0);
        assert_eq!(clamp_split_percent(f32::NAN, AVAILABLE_AT_DEFAULT), 50.0);
    }

    #[test]
    fn moves_the_split_with_arrows_and_bigger_steps_with_shift() {
        close(
            split_percent_for_keyboard(50.0, "ArrowRight", AVAILABLE_AT_DEFAULT, false)
                .unwrap_or(0.0),
            52.0,
        );
        close(
            split_percent_for_keyboard(50.0, "ArrowLeft", AVAILABLE_AT_DEFAULT, false)
                .unwrap_or(0.0),
            48.0,
        );
        close(
            split_percent_for_keyboard(50.0, "ArrowRight", AVAILABLE_AT_DEFAULT, true)
                .unwrap_or(0.0),
            60.0,
        );
        close(
            split_percent_for_keyboard(50.0, "ArrowDown", AVAILABLE_AT_DEFAULT, false)
                .unwrap_or(0.0),
            48.0,
        );
    }

    #[test]
    fn jumps_to_the_valid_extremes_with_home_and_end() {
        let range = split_range_percent(AVAILABLE_AT_MINIMUM);
        close(
            split_percent_for_keyboard(50.0, "Home", AVAILABLE_AT_MINIMUM, false).unwrap_or(0.0),
            range.min,
        );
        close(
            split_percent_for_keyboard(50.0, "End", AVAILABLE_AT_MINIMUM, false).unwrap_or(0.0),
            range.max,
        );
    }

    #[test]
    fn ignores_unrelated_keys() {
        assert_eq!(
            split_percent_for_keyboard(50.0, "Tab", AVAILABLE_AT_DEFAULT, false),
            None
        );
        assert_eq!(
            split_percent_for_keyboard(50.0, "a", AVAILABLE_AT_DEFAULT, false),
            None
        );
    }

    #[test]
    fn falls_back_to_50_for_missing_or_corrupt_values() {
        assert_eq!(normalize_split_percent(63.5), 63.5);
        assert_eq!(normalize_split_percent(f32::NAN), 50.0);
        assert_eq!(normalize_split_percent(150.0), 50.0);
        assert_eq!(normalize_split_percent(0.0), 50.0);
    }
}

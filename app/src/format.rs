//! Display formatting used by the WinForms grids/labels.

/// TreeViewAdv size cells are plain byte counts in the original model; the
/// status label converts to MB with two decimals.
pub fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // Promote when the rounded display would read 1024.00, not only when the
    // raw value reaches 1024 (1024 * 1024 - 1 bytes is "1.00 MiB").
    while value >= 1023.995 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", units[unit])
}

/// `Selected: 0 MB | 0 files` — the designer text of checkedFiles_label.
pub fn format_selected(bytes: u64, files: usize) -> String {
    let mb = (bytes as f64 / 1_048_576.0 * 100.0).round() / 100.0;
    format!("Selected: {} MB | {files} files", js_number(mb))
}

/// Renders a number the way JavaScript's template literal does: no trailing
/// zeros and no decimal point for whole numbers.
fn js_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

pub fn format_count(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn parse_timestamp(iso: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|value| value.with_timezone(&chrono::Local))
}

/// DateTimePicker / grid "g" style: short local date + time.
pub fn format_date_time(iso: &str) -> String {
    match parse_timestamp(iso) {
        Some(value) => value.format("%d/%m/%Y, %H:%M").to_string(),
        None => iso.to_owned(),
    }
}

/// Tree date cells: C# `ColumnNode` uses `ToShortDateString()` (date only).
pub fn format_short_date(iso: &str) -> String {
    match parse_timestamp(iso) {
        Some(value) => value.format("%d/%m/%Y").to_string(),
        None => iso.to_owned(),
    }
}

/// ETA seconds -> "1:53" / "2:05:09" style remaining time.
pub fn format_eta(total_seconds: u64) -> String {
    if total_seconds == 0 {
        return "—".into();
    }
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Bytes/second -> "5.60 MB/s" style speed readout.
pub fn format_speed(bytes_per_second: u64) -> String {
    // C# `FormatRate`: one decimal for MB/s, whole KB/s below that.
    if bytes_per_second >= 1024 * 1024 {
        format!("{:.1} MB/s", bytes_per_second as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB/s", bytes_per_second / 1024)
    }
}

pub fn progress_percent(downloaded: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
}

/// Parses the filter bar's `yyyy-MM-dd` text into a canonical date, or "" when
/// the text is malformed or names a day that does not exist.
pub fn parse_iso_date(value: &str) -> String {
    let trimmed = value.trim();
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts
            .iter()
            .all(|part| part.chars().all(|character| character.is_ascii_digit()))
    {
        return String::new();
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        parts[0].parse::<i32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return String::new();
    };
    match chrono::NaiveDate::from_ymd_opt(year, month, day) {
        Some(_) => trimmed.to_owned(),
        None => String::new(),
    }
}

/// `Path.GetDirectoryName(...)` for both separator styles.
pub fn parent_directory(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches(['\\', '/']);
    if trimmed.len() != path.len() {
        // A trailing separator names a directory: its parent is the
        // directory itself without the separator (`GetDirectoryName`).
        return if is_path_root(trimmed) {
            String::new()
        } else {
            trimmed.to_owned()
        };
    }
    let Some(index) = trimmed.rfind(['\\', '/']) else {
        return String::new();
    };
    if index == 0 {
        return trimmed.chars().take(1).collect();
    }
    let parent = &trimmed[..index];
    if is_path_root(parent) {
        let separator = trimmed.as_bytes().get(index).copied().unwrap_or(b'\\') as char;
        format!("{parent}{separator}")
    } else {
        parent.to_owned()
    }
}

fn is_path_root(path: &str) -> bool {
    if path == "\\" || path == "/" {
        return true;
    }
    let mut chars = path.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic()
    )
}

#[cfg(test)]
mod tests {
    use super::{
        format_eta, format_selected, format_size, parent_directory, parse_iso_date,
        progress_percent,
    };

    #[test]
    fn parse_iso_date_accepts_real_calendar_dates() {
        assert_eq!(parse_iso_date("2024-02-29"), "2024-02-29");
        assert_eq!(parse_iso_date("2012-01-01"), "2012-01-01");
    }

    #[test]
    fn parse_iso_date_rejects_days_that_do_not_exist() {
        assert_eq!(parse_iso_date("2024-02-31"), "");
        assert_eq!(parse_iso_date("2024-04-31"), "");
        assert_eq!(parse_iso_date("2023-02-29"), "");
        assert_eq!(parse_iso_date("2024-13-01"), "");
    }

    #[test]
    fn parse_iso_date_trims_and_rejects_malformed_text() {
        assert_eq!(parse_iso_date("  2024-06-02 "), "2024-06-02");
        assert_eq!(parse_iso_date(""), "");
        assert_eq!(parse_iso_date("2024-6-2"), "");
        assert_eq!(parse_iso_date("02/06/2024"), "");
    }

    #[test]
    fn selected_label_matches_the_designer_text() {
        assert_eq!(format_selected(0, 0), "Selected: 0 MB | 0 files");
        assert_eq!(format_selected(1_572_864, 3), "Selected: 1.5 MB | 3 files");
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(format_size(0), "");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.50 KiB");
        assert_eq!(format_size(5_872_025), "5.60 MiB");
    }

    #[test]
    fn size_rounding_never_prints_1024_of_a_smaller_unit() {
        assert_eq!(format_size(1024 * 1024 - 1), "1.00 MiB");
        assert_eq!(format_size(1024 * 1024 * 1024 - 1), "1.00 GiB");
        // Just below the rounding boundary the smaller unit is still right.
        assert_eq!(format_size(1023 * 1024), "1023.00 KiB");
    }

    #[test]
    fn eta_switches_to_hours() {
        assert_eq!(format_eta(0), "—");
        assert_eq!(format_eta(113), "1:53");
        assert_eq!(format_eta(7509), "2:05:09");
    }

    #[test]
    fn percent_is_clamped() {
        assert_eq!(progress_percent(5, 0), 0.0);
        assert_eq!(progress_percent(5, 10), 50.0);
        assert_eq!(progress_percent(20, 10), 100.0);
    }

    #[test]
    fn parent_directory_handles_both_separators() {
        assert_eq!(parent_directory(r"C:\folder\file.txt"), r"C:\folder");
        assert_eq!(parent_directory("C:/folder/file.txt"), "C:/folder");
        assert_eq!(parent_directory(r"C:\file.txt"), r"C:\");
        assert_eq!(parent_directory("file.txt"), "");
        // .NET returns the directory itself for a trailing separator.
        assert_eq!(parent_directory(r"C:\folder\"), r"C:\folder");
        assert_eq!(parent_directory("C:/folder/"), "C:/folder");
        assert_eq!(parent_directory(r"C:\"), "");
        assert_eq!(parent_directory("C:/file.txt"), "C:/");
        assert_eq!(parent_directory("/file.txt"), "/");
        assert_eq!(
            parent_directory(r"\\server\share\file.txt"),
            r"\\server\share"
        );
    }
}

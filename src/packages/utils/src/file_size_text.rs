//! File sizes written for people: `840 KB`, `1.3 GB`.

/// `bytes` in the largest decimal unit it reaches: `5 B`, `840 KB`, `1.3 GB`.
pub fn format_file_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut amount = bytes as f64;
    let mut unit = 0;
    // Rounded as shown before picking the unit, so `999_999` shows `1.0 MB`, not `1000 KB`.
    while unit + 1 < UNITS.len() && rounded(amount) >= 1000.0 {
        amount /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{amount:.*} {}", decimals(amount), UNITS[unit])
    }
}

/// How many decimals `amount` is shown with: one below 10, none above.
fn decimals(amount: f64) -> usize {
    if amount < 9.95 { 1 } else { 0 }
}

/// `amount` rounded to its [`decimals`].
fn rounded(amount: f64) -> f64 {
    let scale = 10f64.powi(decimals(amount) as i32);
    (amount * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_takes_the_largest_unit_it_reaches() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(999), "999 B");
        assert_eq!(format_file_size(1_000), "1.0 KB");
        assert_eq!(format_file_size(840_000), "840 KB");
        assert_eq!(format_file_size(52_400_000), "52 MB");
        assert_eq!(format_file_size(1_340_000_000), "1.3 GB");
        assert_eq!(format_file_size(5_000_000_000_000_000), "5000 TB");
    }

    #[test]
    fn a_size_rounding_up_to_the_next_unit_shows_in_it() {
        assert_eq!(format_file_size(999_999), "1.0 MB");
        assert_eq!(format_file_size(9_960), "10 KB");
    }
}

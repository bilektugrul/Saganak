const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
const BIT_UNITS: [&str; 5] = ["bit", "Kbit", "Mbit", "Gbit", "Tbit"];

/// The words for time units, in the interface's language.
#[derive(Clone, Copy, Debug)]
pub struct DurationUnits<'a> {
    pub day: &'a str,
    pub hour: &'a str,
    pub minute: &'a str,
    pub second: &'a str,
}

/// `1,50 MB` with `decimal = ','`; sizes under 1 KB in whole bytes.
#[allow(clippy::cast_precision_loss)]
pub fn bytes(value: u64, decimal: char) -> String {
    if value < 1024 {
        return format!("{value} B");
    }
    let mut v = value as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    let number = if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    format!("{} {}", with_decimal(&number, decimal), UNITS[unit])
}

/// Bytes per second, or bits per second in powers of 1000 when `bits`.
#[allow(clippy::cast_precision_loss)]
pub fn speed(bytes_per_sec: u64, bits: bool, decimal: char) -> String {
    if !bits {
        return format!("{}/s", bytes(bytes_per_sec, decimal));
    }
    let mut v = bytes_per_sec as f64 * 8.0;
    let mut unit = 0;
    while v >= 1000.0 && unit < BIT_UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    let number = if v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    };
    format!("{} {}/s", with_decimal(&number, decimal), BIT_UNITS[unit])
}

/// `3725` → `1 h 2 min`, `75` → `1 min 15 s`; days past 99 hours.
pub fn duration(seconds: u64, units: DurationUnits<'_>) -> String {
    let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if h > 99 {
        format!("{} {}", h / 24, units.day)
    } else if h > 0 {
        format!("{h} {} {m} {}", units.hour, units.minute)
    } else if m > 0 {
        format!("{m} {} {s} {}", units.minute, units.second)
    } else {
        format!("{s} {}", units.second)
    }
}

/// A duration for a narrow column: without the seconds once there are minutes.
pub fn short_duration(seconds: u64, units: DurationUnits<'_>) -> String {
    if (60..3600).contains(&seconds) {
        format!("{} {}", seconds / 60, units.minute)
    } else {
        duration(seconds, units)
    }
}

fn with_decimal(number: &str, decimal: char) -> String {
    if decimal == '.' {
        number.to_owned()
    } else {
        number.replace('.', &decimal.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TR: DurationUnits<'static> = DurationUnits {
        day: "g",
        hour: "sa",
        minute: "dk",
        second: "sn",
    };

    #[test]
    fn sizes_and_speeds() {
        assert_eq!(bytes(512, ','), "512 B");
        assert_eq!(bytes(1536, ','), "1,50 KB");
        assert_eq!(bytes(15 * 1024 * 1024, '.'), "15.0 MB");
        assert_eq!(bytes(300 * 1024 * 1024 * 1024, ','), "300 GB");
        assert_eq!(speed(1536, false, ','), "1,50 KB/s");
        assert_eq!(speed(125_000, true, '.'), "1.0 Mbit/s");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(3725, TR), "1 sa 2 dk");
        assert_eq!(duration(75, TR), "1 dk 15 sn");
        assert_eq!(duration(9, TR), "9 sn");
        assert_eq!(duration(100 * 3600, TR), "4 g");
        assert_eq!(short_duration(59, TR), "59 sn");
        assert_eq!(short_duration(1080, TR), "18 dk");
        assert_eq!(short_duration(3725, TR), "1 sa 2 dk");
    }
}

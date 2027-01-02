//! Speed limits in the form the engine takes.

use std::num::NonZeroU32;

/// Peers are asked for a whole 16 KiB block at once, so nothing gets through a lower limit.
pub const LOWEST_LIMIT: u64 = 16 * 1024;

/// 0 is no limit.
pub fn limit(bytes_per_second: u64) -> Option<NonZeroU32> {
    if bytes_per_second == 0 {
        return None;
    }
    NonZeroU32::new(u32::try_from(bytes_per_second.max(LOWEST_LIMIT)).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_never_go_below_a_block() {
        let table = [
            (0, None),
            (1, Some(16_384)),
            (16_384, Some(16_384)),
            (50_000, Some(50_000)),
            (u64::MAX, Some(u32::MAX)),
        ];
        for (bps, expected) in table {
            assert_eq!(limit(bps).map(NonZeroU32::get), expected, "{bps}");
        }
    }
}

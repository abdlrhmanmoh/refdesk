//! How long an automatic save waits after the one before it.
use std::time::Duration;

const LEAST: Duration = Duration::from_secs(1);
/// What a crash can cost at most, on top of the save itself.
const MOST: Duration = Duration::from_secs(10);

/// The pause after a save that took `took`. One that `copied` the whole board,
/// because the file system cannot clone files, is not followed by another at
/// once: a hundred quick changes to a 100 MB board would write 10 GB.
pub(super) fn pause_after(copied: bool, took: Duration) -> Duration {
    match copied {
        true => took.clamp(LEAST, MOST),
        false => Duration::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_followed_by_a_pause_as_long_as_it_took_within_limits() {
        let pause = |ms| pause_after(true, Duration::from_millis(ms)).as_millis();
        assert_eq!([0, 40, 1_000].map(pause), [1_000; 3]);
        assert_eq!(pause(3_500), 3_500);
        assert_eq!([10_000, 90_000].map(pause), [10_000; 2]);
    }

    #[test]
    fn a_save_that_copied_nothing_is_followed_by_none() {
        assert_eq!(pause_after(false, Duration::from_secs(90)), Duration::ZERO);
    }
}

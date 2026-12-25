//! When a part of the computer is too hot. This is the only number about it that is worth a warning: a processor or a
//! graphics card that is busy does what it was bought for.

/// Where most parts begin to slow themselves down, for those that do not say it. In degrees.
const USUAL: f64 = 95.0;
/// This close to the limit it is worth to know.
const CLOSE: f64 = 5.0;

/// From how many degrees on something with this limit is too hot.
pub fn hot(limit: Option<f64>) -> f64 {
    limit.unwrap_or(USUAL) - CLOSE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_has_its_own_limit() {
        assert_eq!((hot(None), hot(Some(110.0))), (90.0, 105.0));
    }
}

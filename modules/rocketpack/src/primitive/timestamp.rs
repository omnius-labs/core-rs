use jiff::Timestamp;

use crate::{RocketPackDecoder, RocketPackDecoderError, RocketPackEncoder, RocketPackEncoderError, RocketPackStruct};

const NANOS_PER_SECOND: i128 = 1_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp64 {
    pub seconds: i64,
}

impl Timestamp64 {
    pub fn new(seconds: i64) -> Self {
        Timestamp64 { seconds }
    }

    pub fn to_date_time(&self) -> Option<Timestamp> {
        Timestamp::from_second(self.seconds).ok()
    }
}

impl From<Timestamp> for Timestamp64 {
    fn from(value: Timestamp) -> Self {
        // RocketPack seconds round down, including before the Unix epoch.
        Self::new(value.as_nanosecond().div_euclid(NANOS_PER_SECOND) as i64)
    }
}

impl RocketPackStruct for Timestamp64 {
    fn pack(encoder: &mut impl RocketPackEncoder, value: &Self) -> std::result::Result<(), RocketPackEncoderError> {
        encoder.write_i64(value.seconds)?;

        Ok(())
    }

    fn unpack(decoder: &mut impl RocketPackDecoder) -> std::result::Result<Self, RocketPackDecoderError>
    where
        Self: Sized,
    {
        let value = decoder.read_i64()?;

        Ok(Self::new(value))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp96 {
    pub seconds: i64,
    pub nanos: u32,
}

impl Timestamp96 {
    pub fn new(seconds: i64, nanos: u32) -> Self {
        Timestamp96 { seconds, nanos }
    }

    pub fn to_date_time(&self) -> Option<Timestamp> {
        if i128::from(self.nanos) >= NANOS_PER_SECOND {
            return None;
        }
        Timestamp::from_nanosecond(i128::from(self.seconds) * NANOS_PER_SECOND + i128::from(self.nanos)).ok()
    }
}

impl From<Timestamp> for Timestamp96 {
    fn from(value: Timestamp) -> Self {
        let nanos = value.as_nanosecond().rem_euclid(NANOS_PER_SECOND) as u32;
        Self::new(Timestamp64::from(value).seconds, nanos)
    }
}

impl RocketPackStruct for Timestamp96 {
    fn pack(encoder: &mut impl RocketPackEncoder, value: &Self) -> std::result::Result<(), RocketPackEncoderError> {
        encoder.write_map(2)?;

        encoder.write_u64(0)?;
        encoder.write_i64(value.seconds)?;

        encoder.write_u64(1)?;
        encoder.write_u32(value.nanos)?;

        Ok(())
    }

    fn unpack(decoder: &mut impl RocketPackDecoder) -> std::result::Result<Self, RocketPackDecoderError>
    where
        Self: Sized,
    {
        let count = decoder.read_map()?;

        let mut seconds: Option<i64> = None;
        let mut nanos: Option<u32> = None;

        for _ in 0..count {
            match decoder.read_u64()? {
                0 => seconds = Some(decoder.read_i64()?),
                1 => nanos = Some(decoder.read_u32()?),
                _ => decoder.skip_field()?,
            }
        }

        let seconds = seconds.unwrap_or(0);
        let nanos = nanos.unwrap_or(0);

        Ok(Self::new(seconds, nanos))
    }
}

#[cfg(test)]
mod tests {
    use testresult::TestResult;

    use super::*;

    #[test]
    fn generated_container_traits_are_available() {
        fn assert_traits<T: std::fmt::Debug + Clone + PartialEq + Eq + PartialOrd + Ord>() {}

        assert_traits::<Timestamp64>();
        assert_traits::<Timestamp96>();
        let _: std::collections::BTreeMap<Timestamp64, Timestamp96> = std::collections::BTreeMap::new();
    }

    #[test]
    fn normal_timestamp64_test() -> TestResult {
        let example_time: Timestamp = "2000-01-01T01:01:01Z".parse()?;
        let t = Timestamp64::from(example_time);
        let t2 = t.to_date_time().unwrap();
        assert_eq!(example_time, t2);

        Ok(())
    }

    #[test]
    fn normal_timestamp96_test() -> TestResult {
        let example_time: Timestamp = "2000-01-01T01:01:01.001Z".parse()?;
        let t = Timestamp96::from(example_time);
        let t2 = t.to_date_time().unwrap();
        assert_eq!(example_time, t2);

        Ok(())
    }

    #[test]
    fn pre_epoch_timestamp_uses_floor_seconds_and_positive_nanos() -> TestResult {
        let timestamp: Timestamp = "1969-12-31T23:59:59.500000001Z".parse()?;
        let timestamp64 = Timestamp64::from(timestamp);
        let timestamp96 = Timestamp96::from(timestamp);

        assert_eq!(timestamp64, Timestamp64::new(-1));
        assert_eq!(timestamp64.to_date_time(), Some(Timestamp::from_second(-1)?));
        assert_eq!(timestamp96, Timestamp96::new(-1, 500_000_001));
        assert_eq!(timestamp96.to_date_time(), Some(timestamp));
        Ok(())
    }

    #[test]
    fn invalid_timestamp_components_return_none() {
        assert_eq!(Timestamp64::new(i64::MAX).to_date_time(), None);
        assert_eq!(Timestamp96::new(i64::MIN, 0).to_date_time(), None);
        assert_eq!(Timestamp96::new(0, 1_000_000_000).to_date_time(), None);
    }
}

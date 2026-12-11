// Timestamped sortable ID

use std::fmt::Display;

use jiff::Timestamp;

use crate::clock::Clock;

pub trait TsidProvider {
    fn create(&mut self) -> Tsid;
}

pub struct TsidProviderImpl<TClock, TRng>
where
    TClock: Clock,
    TRng: rand::Rng,
{
    clock: TClock,
    rng: TRng,
    random_byte_count: usize,
}

pub struct Tsid {
    pub timestamp: Timestamp,
    pub random_bytes: Vec<u8>,
}

impl<TSystemClock, TRng> TsidProviderImpl<TSystemClock, TRng>
where
    TSystemClock: Clock,
    TRng: rand::Rng,
{
    pub fn new(clock: TSystemClock, rng: TRng, random_byte_count: usize) -> Self {
        Self { clock, rng, random_byte_count }
    }
}

impl<TSystemClock, TRng> TsidProvider for TsidProviderImpl<TSystemClock, TRng>
where
    TSystemClock: Clock,
    TRng: rand::Rng,
{
    fn create(&mut self) -> Tsid {
        let timestamp = self.clock.now();
        let mut random_bytes = vec![0; self.random_byte_count];
        self.rng.fill_bytes(&mut random_bytes);
        Tsid { timestamp, random_bytes }
    }
}

impl Display for Tsid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The ID format uses floor seconds with a nonnegative nanosecond field.
        let total_nanos = self.timestamp.as_nanosecond();
        let seconds = total_nanos.div_euclid(1_000_000_000);
        let nanos = total_nanos.rem_euclid(1_000_000_000);
        let random_bytes_str = hex::encode(&self.random_bytes);
        write!(f, "{seconds}.{nanos:09}.{random_bytes_str}")
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng as _, rngs::ChaCha20Rng};
    use testresult::TestResult;

    use crate::clock::FakeClockUtc;

    use super::*;

    #[test]
    fn formats_a_pre_epoch_timestamp() -> TestResult {
        let timestamp = "1969-12-31T23:59:59.500000001Z".parse()?;
        let clock = FakeClockUtc::new(timestamp);
        let mut tsid_provider = TsidProviderImpl::new(clock, ChaCha20Rng::seed_from_u64(0), 16);
        let tsid = tsid_provider.create();

        assert_eq!(tsid.timestamp, timestamp);
        assert_eq!(tsid.to_string(), format!("-1.500000001.{}", hex::encode(&tsid.random_bytes)));
        Ok(())
    }
}

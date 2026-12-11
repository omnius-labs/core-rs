use std::time::Duration;

use jiff::Timestamp;
use parking_lot::Mutex;

pub trait Clock {
    fn now(&self) -> Timestamp;
}

pub struct ClockUtc;

impl Clock for ClockUtc {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

pub struct FakeClockUtc {
    current_time: Mutex<Timestamp>,
}

impl Clock for FakeClockUtc {
    fn now(&self) -> Timestamp {
        *self.current_time.lock()
    }
}

impl FakeClockUtc {
    pub fn new(current_time: Timestamp) -> Self {
        Self {
            current_time: Mutex::new(current_time),
        }
    }

    pub fn set(&self, current_time: Timestamp) {
        *self.current_time.lock() = current_time;
    }

    pub fn advance(&self, duration: Duration) {
        let mut current_time = self.current_time.lock();
        *current_time += duration;
    }
}

#[cfg(test)]
mod tests {
    use testresult::TestResult;

    use super::*;

    #[test]
    fn fake_clock_sets_and_advances_time() -> TestResult {
        let clock = FakeClockUtc::new("1969-12-31T23:59:59.999999999Z".parse()?);
        let clock_ref: &dyn Clock = &clock;
        clock.advance(Duration::from_nanos(1));
        assert_eq!(clock_ref.now(), Timestamp::UNIX_EPOCH);

        let time = "2000-01-01T00:00:00.123Z".parse()?;
        clock.set(time);
        assert_eq!(clock_ref.now(), time);
        Ok(())
    }

    #[test]
    fn timestamp_serde_uses_utc_and_trims_fraction() -> TestResult {
        let timestamp: Timestamp = serde_json::from_str(r#""2000-01-01T01:00:00.120+01:00""#)?;
        assert_eq!(serde_json::to_string(&timestamp)?, r#""2000-01-01T00:00:00.12Z""#);
        assert_eq!(serde_json::from_str::<Timestamp>(r#""2000-01-01T00:00:00.120Z""#)?, timestamp);
        Ok(())
    }
}

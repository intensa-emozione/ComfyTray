use std::time::{Duration, Instant};

pub const TEMPERATURE: Duration = Duration::from_secs(2);

// Keep the start times on a fixed cadence. After suspend or a slow driver,
// skip missed samples instead of sending a burst of requests.
fn next(start: Instant, period: Duration, now: Instant) -> Instant {
    let deadline = start + period;
    if deadline <= now {
        now + period
    } else {
        deadline
    }
}

pub fn run(period: Duration, mut sample: impl FnMut() -> bool) {
    let mut start = Instant::now();
    while sample() {
        start = next(start, period, Instant::now());
        std::thread::sleep(start.saturating_duration_since(Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn polling_cost_does_not_accumulate() {
        let start = Instant::now();
        let mut tick = start;
        for _ in 0..1800 {
            tick = next(tick, TEMPERATURE, tick + Duration::from_millis(37));
        }
        assert_eq!(tick - start, Duration::from_secs(3600));
    }
    #[test]
    fn resume_skips_missed_ticks() {
        let before = Instant::now();
        let now = before + Duration::from_secs(7200);
        assert_eq!(next(before, TEMPERATURE, now) - now, TEMPERATURE);
    }
}

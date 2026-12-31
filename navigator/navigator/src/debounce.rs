//! Coalesce rebuild events.
//!
//! Events within the window become one rebuild. Events that arrive while a
//! rebuild is running are ignored until it finishes, and then one more
//! rebuild runs.

use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Debounce {
    window: Duration,
    armed_at: Option<Instant>,
    running: bool,
    again: bool,
}

impl Debounce {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            armed_at: None,
            running: false,
            again: false,
        }
    }

    pub fn push(&mut self, now: Instant) {
        if self.running {
            self.again = true;
            return;
        }
        self.armed_at = Some(now);
    }

    /// True when the quiet window has elapsed and a rebuild should start.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.running {
            return false;
        }
        let Some(armed) = self.armed_at else {
            return false;
        };
        if now.saturating_duration_since(armed) >= self.window {
            self.armed_at = None;
            self.running = true;
            true
        } else {
            false
        }
    }

    /// Call after a rebuild finishes. True means another rebuild should
    /// start immediately because an event arrived during the last one.
    pub fn finish(&mut self) -> bool {
        self.running = false;
        if self.again {
            self.again = false;
            self.running = true;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_inside_the_window_are_one_rebuild() {
        let start = Instant::now();
        let mut debounce = Debounce::new(Duration::from_secs(5));
        debounce.push(start);
        debounce.push(start + Duration::from_secs(4));
        assert!(!debounce.due(start + Duration::from_secs(8)));
        assert!(debounce.due(start + Duration::from_secs(9)));
        assert!(!debounce.due(start + Duration::from_secs(20)));
    }

    #[test]
    fn an_event_during_a_run_schedules_one_more() {
        let start = Instant::now();
        let mut debounce = Debounce::new(Duration::from_secs(5));
        debounce.push(start);
        assert!(debounce.due(start + Duration::from_secs(5)));
        debounce.push(start + Duration::from_secs(6));
        debounce.push(start + Duration::from_secs(7));
        assert!(debounce.finish());
        assert!(!debounce.finish());
    }
}

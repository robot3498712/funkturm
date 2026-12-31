use std::time::Instant;

#[derive(Default)]
pub struct Idle {
    since: Option<Instant>,
    played: bool,
    pub staying: bool,
}

impl Idle {
    /// Seconds to display, with zero meaning the broadcast should end now.
    pub fn tick(
        &mut self,
        now: Instant,
        connected: Option<Instant>,
        deck: bool,
        jingle: bool,
        mic: bool,
    ) -> Option<u64> {
        let connected = connected?;
        if deck || jingle || mic {
            self.played = true;
            self.staying = false;
            self.since = None;
            return None;
        }
        if self.staying {
            return None;
        }
        // A reconnect starts a fresh idle period even if the UI missed the drop.
        let since = if self.played {
            (*self.since.get_or_insert(now)).max(connected)
        } else {
            connected
        };
        let elapsed = now.duration_since(since).as_secs();
        let (warn, limit): (u64, u64) = if self.played { (8, 15) } else { (45, 60) };
        (elapsed >= warn).then(|| limit.saturating_sub(elapsed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn first_minute() {
        let mut idle = Idle::default();
        let start = Instant::now();
        let mut tick = |s| {
            idle.tick(
                start + Duration::from_secs(s),
                Some(start),
                false,
                false,
                false,
            )
        };
        assert_eq!(tick(0), None);
        assert_eq!(tick(44), None);
        assert_eq!(tick(45), Some(15));
        assert_eq!(tick(59), Some(1));
        assert_eq!(tick(60), Some(0));
    }

    #[test]
    fn each_source_cancels_and_rearms_after_staying() {
        for (deck, jingle, mic) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut idle = Idle::default();
            let start = Instant::now();
            let at = |s| start + Duration::from_millis(s);
            let quiet = |idle: &mut Idle, ms| idle.tick(at(ms), Some(start), false, false, false);
            assert_eq!(quiet(&mut idle, 0), None);
            assert_eq!(quiet(&mut idle, 59000), Some(1));
            assert_eq!(idle.tick(at(60000), Some(start), deck, jingle, mic), None);
            assert_eq!(quiet(&mut idle, 61000), None);
            assert_eq!(quiet(&mut idle, 69000), Some(7));
            idle.staying = true;
            assert_eq!(quiet(&mut idle, 90000), None);
            assert_eq!(idle.tick(at(91000), Some(start), deck, jingle, mic), None);
            assert_eq!(quiet(&mut idle, 92000), None);
            assert_eq!(quiet(&mut idle, 99999), None);
            assert_eq!(quiet(&mut idle, 100000), Some(7));
            assert_eq!(quiet(&mut idle, 106999), Some(1));
            assert_eq!(quiet(&mut idle, 107000), Some(0));
        }
    }

    #[test]
    fn reconnect_resets_only_the_idle_period() {
        let mut idle = Idle::default();
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        idle.tick(start, Some(start), true, false, false);
        let mut tick = |s, connection| idle.tick(at(s), connection, false, false, false);
        assert_eq!(tick(1, Some(start)), None);
        assert_eq!(tick(15, Some(start)), Some(1));
        assert_eq!(tick(20, None), None);
        assert_eq!(tick(30, Some(at(30))), None);
        assert_eq!(tick(38, Some(at(30))), Some(7));
        assert_eq!(tick(45, Some(at(30))), Some(0));
    }
}

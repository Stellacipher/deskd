//! Tells a press from the repeats of a held key.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a key still counts as held after its press opened another menu. That
/// menu may never see the release. Longer than the delay before keys repeat.
const CARRY: Duration = Duration::from_millis(800);

/// The keys that are down, and until when to assume so. None: until released.
#[derive(Clone, Debug, Default)]
pub struct Held(HashMap<u32, Option<Instant>>);

impl Held {
    /// Note that a key is down. Returns whether it already was.
    pub fn press(&mut self, key: u32, now: Instant) -> bool {
        let until = match self.0.get(&key) {
            Some(None) => return true,
            Some(Some(until)) if now < *until => Some(now + CARRY),
            _ => None,
        };
        self.0.insert(key, until);
        until.is_some()
    }

    pub fn release(&mut self, key: u32) {
        self.0.remove(&key);
    }

    /// The keys that count as held in a menu that opens now.
    pub fn carry(&self, now: Instant) -> Self {
        Self(self.0.keys().map(|key| (*key, Some(now + CARRY))).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_is_noticed() {
        let (mut held, now) = (Held::default(), Instant::now());
        assert!(!held.press(1, now));
        assert!(held.press(1, now + Duration::from_secs(9)));
        assert!(!held.press(2, now));
        held.release(1);
        assert!(!held.press(1, now));
    }

    #[test]
    fn carried_key_expires_after_800ms() {
        let (mut held, now) = (Held::default(), Instant::now());
        held.press(1, now);
        let carried = held.carry(now);
        assert!(carried.clone().press(1, now + Duration::from_millis(700)));
        assert!(!carried.clone().press(1, now + Duration::from_millis(900)));
        // Each repeat shows that it is still down.
        let mut repeating = carried;
        for step in 1..5 {
            assert!(repeating.press(1, now + step * Duration::from_millis(700)));
        }
    }
}

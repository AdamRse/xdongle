//! Force-feedback effects of one controller, mixed into the two main motor
//! levels of the GIP RUMBLE packet.
//!
//! The virtual gamepad forwards the raw requests of the games (upload,
//! erase, play, gain): timing and mixing are done here, like the kernel
//! `ff-memless` layer that xone relies on (`input_ff_create_memless`):
//! each play runs `count` cycles of `delay` (off) then `length` (on),
//! `length` 0 = until stopped; the magnitudes of the playing effects add up
//! (saturated), scaled by the gain. Strong → left motor, weak → right
//! (xone `gip_gamepad_queue_rumble`, xow `inputFeedbackReceived`),
//! × 100 / 0xffff. Trigger motors are not driven (as xone). See
//! `.docs/PROTOCOL.md` §5 « RUMBLE ».

use std::time::{Duration, Instant};

/// Effects a gamepad can hold (uinput `ff_effects_max`).
pub const MAX_EFFECTS: usize = 16;
/// Highest motor level of the RUMBLE packet.
pub const MAX_LEVEL: u8 = 100;

/// A rumble effect as uploaded by a game.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effect {
    /// Heavy (left) motor, 0..=0xffff.
    pub strong: u16,
    /// Light (right) motor, 0..=0xffff.
    pub weak: u16,
    /// Duration of one play in ms, 0 = until stopped.
    pub length_ms: u16,
    /// Delay before each play in ms.
    pub delay_ms: u16,
}

/// A force-feedback request of a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfEvent {
    /// Effect `id` created or updated.
    Upload {
        /// Effect slot.
        id: u8,
        /// Its parameters.
        effect: Effect,
    },
    /// Effect `id` deleted (stops it).
    Erase {
        /// Effect slot.
        id: u8,
    },
    /// Effect `id` started `count` times (0 = stop).
    Play {
        /// Effect slot.
        id: u8,
        /// Number of plays.
        count: u32,
    },
    /// Global gain, 0..=0xffff.
    Gain(u16),
}

#[derive(Debug, Clone, Copy)]
struct Playing {
    since: Instant,
    count: u32,
}

/// Effects of one controller and what plays.
#[derive(Debug, Clone, Copy)]
pub struct Mixer {
    effects: [Option<Effect>; MAX_EFFECTS],
    playing: [Option<Playing>; MAX_EFFECTS],
    gain: u16,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

fn ms(v: u16) -> Duration {
    Duration::from_millis(u64::from(v))
}

impl Mixer {
    /// No effect, full gain.
    pub fn new() -> Self {
        Self {
            effects: [None; MAX_EFFECTS],
            playing: [None; MAX_EFFECTS],
            gain: u16::MAX,
        }
    }

    /// Apply a request received at `now`. Unknown ids are ignored.
    pub fn apply(&mut self, event: FfEvent, now: Instant) {
        match event {
            FfEvent::Upload { id, effect } => {
                // An update keeps the effect playing (ff-memless).
                if let Some(e) = self.effects.get_mut(usize::from(id)) {
                    *e = Some(effect);
                }
            }
            FfEvent::Erase { id } => {
                let i = usize::from(id);
                if let (Some(e), Some(p)) = (self.effects.get_mut(i), self.playing.get_mut(i)) {
                    *e = None;
                    *p = None;
                }
            }
            FfEvent::Play { id, count } => {
                let i = usize::from(id);
                if let (Some(Some(_)), Some(p)) = (self.effects.get(i), self.playing.get_mut(i)) {
                    *p = (count > 0).then_some(Playing { since: now, count });
                }
            }
            FfEvent::Gain(g) => self.gain = g,
        }
    }

    /// Where effect `i` stands at `now`: `(on, next change)`; `None` once
    /// finished.
    fn state(&self, i: usize, now: Instant) -> Option<(bool, Option<Instant>)> {
        let e = self.effects.get(i).copied().flatten()?;
        let p = self.playing.get(i).copied().flatten()?;
        let delay = ms(e.delay_ms);
        let elapsed = now.saturating_duration_since(p.since);
        if e.length_ms == 0 {
            return Some(if elapsed >= delay {
                (true, None)
            } else {
                (false, Some(p.since + delay))
            });
        }
        let cycle = delay + ms(e.length_ms);
        let n = elapsed.as_nanos() / cycle.as_nanos();
        if n >= u128::from(p.count) {
            return None;
        }
        // n < count ≤ u32::MAX.
        let start = p.since + cycle * n as u32;
        let on_at = start + delay;
        Some(if now >= on_at {
            (true, Some(start + cycle))
        } else {
            (false, Some(on_at))
        })
    }

    /// Forget the effects whose plays are over.
    pub fn expire(&mut self, now: Instant) {
        for i in 0..MAX_EFFECTS {
            if self.state(i, now).is_none()
                && let Some(p) = self.playing.get_mut(i)
            {
                *p = None;
            }
        }
    }

    /// Motor levels `(left, right)` at `now`, 0..=[`MAX_LEVEL`].
    pub fn levels(&self, now: Instant) -> (u8, u8) {
        let (mut strong, mut weak) = (0u32, 0u32);
        for (i, e) in self.effects.iter().enumerate() {
            if let Some(e) = e
                && matches!(self.state(i, now), Some((true, _)))
            {
                strong += u32::from(e.strong);
                weak += u32::from(e.weak);
            }
        }
        let level = |m: u32| {
            let m = u64::from(m.min(0xffff)) * u64::from(self.gain) / 0xffff;
            // ≤ 100.
            (m * u64::from(MAX_LEVEL) / 0xffff) as u8
        };
        (level(strong), level(weak))
    }

    /// Next time the levels may change by themselves (an effect starts or
    /// ends), after `now`.
    pub fn next_change(&self, now: Instant) -> Option<Instant> {
        (0..MAX_EFFECTS)
            .filter_map(|i| self.state(i, now).and_then(|(_, at)| at))
            .min()
    }
}

#[cfg(test)]
mod tests;

//! Host side of the GIP handshake, run by the event loop.
//!
//! Sequence of xone (`bus/protocol.c` `gip_handle_pkt_announce`,
//! `bus/bus.c` `gip_register_client`, `driver/gamepad.c`
//! `gip_gamepad_probe` / `gip_gamepad_init_rumble`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>:
//! ANNOUNCE → IDENTIFY request; IDENTIFY received → 700 ms → POWER on,
//! LED, rumble stop. If IDENTIFY never comes, the init is sent anyway after
//! [`IDENTIFY_TIMEOUT`], as xow does (it never asks for IDENTIFY).
//! Authentication is not done (step 12). See `.docs/PROTOCOL.md` §5.
//!
//! Rumble: the force-feedback requests of each client are mixed
//! ([`Mixer`]) once it is ready; a RUMBLE packet goes out when the motor
//! levels change, at most every [`RUMBLE_INTERVAL`] (controller firmware
//! bug, xone `GIP_GP_RUMBLE_DELAY`): only the latest levels are sent.

use std::time::{Duration, Instant};

use super::profile::Paddles;
use super::report::Announce;
use super::rumble::{FfEvent, Mixer};
use super::{OutPacket, Sequence, power};
use crate::mt76::client::MAX_WCID;

/// Delay between IDENTIFY and POWER on (xone `gip_register_client`:
/// "gamepads unresponsive after wakeup").
pub const POWER_ON_DELAY: Duration = Duration::from_millis(700);
/// Give up waiting for IDENTIFY after this long and init anyway (xow).
pub const IDENTIFY_TIMEOUT: Duration = Duration::from_secs(2);

/// Minimum time between two RUMBLE packets to a controller.
pub const RUMBLE_INTERVAL: Duration = Duration::from_millis(10);

/// What the reader thread reports to the host about a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
    /// Packet to send (acknowledgment).
    Send(OutPacket),
    /// ANNOUNCE received.
    Announce(Announce),
    /// IDENTIFY descriptor received and valid.
    Identified,
    /// STATUS says the controller went away (powered off).
    PoweredOff,
    /// Force-feedback request of a game.
    Ff(FfEvent),
}

/// Where the handshake of a client is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// IDENTIFY requested; init forced at the deadline.
    Identifying {
        /// Fallback deadline.
        until: Instant,
    },
    /// Identified; init sent at `at`.
    PoweringOn {
        /// When.
        at: Instant,
    },
    /// Init sent: the controller sends its inputs.
    Ready,
}

/// Rumble state of a client.
#[derive(Debug, Clone, Copy, Default)]
struct Rumble {
    mixer: Mixer,
    /// Levels last sent.
    sent: (u8, u8),
    /// When.
    last: Option<Instant>,
    /// When [`Host::tick`] must look again.
    wake: Option<Instant>,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    assoc_id: u32,
    announce: Announce,
    phase: Phase,
    rumble: Rumble,
}

/// Send the rumble levels of client `wcid` if they changed and the
/// interval allows it; plan the next look.
fn rumble_step(
    s: &mut Slot,
    wcid: u8,
    seq: &mut Sequence,
    now: Instant,
    send: &mut impl FnMut(u8, OutPacket),
) {
    let r = &mut s.rumble;
    if s.phase != Phase::Ready {
        r.wake = None;
        return;
    }
    r.mixer.expire(now);
    let want = r.mixer.levels(now);
    let mut wake = r.mixer.next_change(now);
    if want != r.sent {
        let allowed = r.last.map_or(now, |t| t + RUMBLE_INTERVAL);
        if now >= allowed {
            log::debug!("client {wcid}: rumble {}/{}", want.0, want.1);
            send(wcid, OutPacket::rumble(CLIENT, seq.take(), want.0, want.1));
            r.sent = want;
            r.last = Some(now);
        } else {
            wake = Some(wake.map_or(allowed, |w| w.min(allowed)));
        }
    }
    r.wake = wake;
}

/// Handshake state of every client.
#[derive(Debug)]
pub struct Host {
    seq: Sequence,
    slots: [Option<Slot>; MAX_WCID as usize],
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

/// Client id of the controller itself.
const CLIENT: u8 = 0;

impl Host {
    /// No client.
    pub fn new() -> Self {
        Self {
            seq: Sequence::new(),
            slots: [None; MAX_WCID as usize],
        }
    }

    fn slot(&mut self, wcid: u8) -> Option<&mut Option<Slot>> {
        self.slots.get_mut(usize::from(wcid).checked_sub(1)?)
    }

    /// Phase of `wcid`, if announced.
    pub fn phase(&self, wcid: u8) -> Option<Phase> {
        let i = usize::from(wcid).checked_sub(1)?;
        self.slots.get(i)?.as_ref().map(|s| s.phase)
    }

    /// Identity of `wcid`, if announced.
    pub fn announce(&self, wcid: u8) -> Option<Announce> {
        let i = usize::from(wcid).checked_sub(1)?;
        self.slots.get(i)?.as_ref().map(|s| s.announce)
    }

    /// Run an event of client `wcid` (association `assoc_id`). `send`
    /// gets the packets to transmit.
    pub fn handle(
        &mut self,
        wcid: u8,
        assoc_id: u32,
        event: HostEvent,
        now: Instant,
        send: &mut impl FnMut(u8, OutPacket),
    ) {
        match event {
            HostEvent::Send(p) => send(wcid, p),
            HostEvent::Announce(announce) => {
                let seq = self.seq.take();
                let Some(slot) = self.slot(wcid) else { return };
                // Same controller announcing again: its gamepad stays, so
                // do the effects uploaded by the games.
                let mixer = match slot {
                    Some(s) => {
                        log::debug!("client {wcid} announced again: restarting the handshake");
                        if s.assoc_id == assoc_id {
                            s.rumble.mixer
                        } else {
                            Mixer::new()
                        }
                    }
                    None => Mixer::new(),
                };
                *slot = Some(Slot {
                    assoc_id,
                    announce,
                    phase: Phase::Identifying {
                        until: now + IDENTIFY_TIMEOUT,
                    },
                    rumble: Rumble {
                        mixer,
                        ..Rumble::default()
                    },
                });
                send(wcid, OutPacket::identify(CLIENT, seq));
            }
            HostEvent::Identified => {
                if let Some(Some(s)) = self.slot(wcid)
                    && s.assoc_id == assoc_id
                    && matches!(s.phase, Phase::Identifying { .. })
                {
                    s.phase = Phase::PoweringOn {
                        at: now + POWER_ON_DELAY,
                    };
                }
            }
            HostEvent::PoweredOff => {
                if let Some(slot) = self.slot(wcid)
                    && slot.is_some_and(|s| s.assoc_id == assoc_id)
                {
                    *slot = None;
                }
            }
            HostEvent::Ff(ev) => {
                let seq = &mut self.seq;
                if let Some(s) = usize::from(wcid)
                    .checked_sub(1)
                    .and_then(|i| self.slots.get_mut(i))
                    .and_then(Option::as_mut)
                    && s.assoc_id == assoc_id
                {
                    s.rumble.mixer.apply(ev, now);
                    rumble_step(s, wcid, seq, now, send);
                }
            }
        }
    }

    /// Forget client `wcid` (left, removed).
    pub fn remove(&mut self, wcid: u8) {
        if let Some(slot) = self.slot(wcid) {
            *slot = None;
        }
    }

    /// Keep only the clients for which `keep(wcid, assoc_id)` holds (drop
    /// those that left the dongle).
    pub fn retain(&mut self, mut keep: impl FnMut(u8, u32) -> bool) {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            // Below MAX_WCID.
            if slot.is_some_and(|s| !keep((i + 1) as u8, s.assoc_id)) {
                *slot = None;
            }
        }
    }

    /// Next time [`Host::tick`] has something to do.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.slots
            .iter()
            .flatten()
            .filter_map(|s| match s.phase {
                Phase::Identifying { until } => Some(until),
                Phase::PoweringOn { at } => Some(at),
                Phase::Ready => s.rumble.wake,
            })
            .min()
    }

    /// Send the init of the clients that are due and the rumble updates.
    /// Returns how many were initialised.
    pub fn tick(&mut self, now: Instant, send: &mut impl FnMut(u8, OutPacket)) -> usize {
        let mut count = 0;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let Some(s) = slot else { continue };
            // Below MAX_WCID.
            let wcid = (i + 1) as u8;
            if s.phase == Phase::Ready {
                if s.rumble.wake.is_some_and(|w| now >= w) {
                    rumble_step(s, wcid, &mut self.seq, now, send);
                }
                continue;
            }
            let due = match s.phase {
                Phase::Identifying { until } => {
                    let late = now >= until;
                    if late {
                        log::warn!(
                            "client {}: no IDENTIFY within {} s, starting it anyway",
                            i + 1,
                            IDENTIFY_TIMEOUT.as_secs()
                        );
                    }
                    late
                }
                Phase::PoweringOn { at } => now >= at,
                Phase::Ready => false,
            };
            if !due {
                continue;
            }
            send(wcid, OutPacket::power(CLIENT, self.seq.take(), power::ON));
            // Right after power on, as xone `gip_gamepad_probe`.
            if Paddles::of(&s.announce).needs_extra_data() {
                send(wcid, OutPacket::extra_data(CLIENT, self.seq.take()));
            }
            send(wcid, OutPacket::led_on(CLIENT, self.seq.take()));
            send(wcid, OutPacket::rumble_init(CLIENT, self.seq.take()));
            s.phase = Phase::Ready;
            s.rumble.sent = (0, 0);
            s.rumble.last = Some(now);
            // Effects played before the controller was ready.
            rumble_step(s, wcid, &mut self.seq, now, send);
            count += 1;
        }
        count
    }

    /// Turn every announced controller off (service stop). Returns how
    /// many were asked; the clients are forgotten.
    pub fn power_off_all(&mut self, send: &mut impl FnMut(u8, OutPacket)) -> usize {
        let mut count = 0;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if slot.take().is_some() {
                // Below MAX_WCID.
                send(
                    (i + 1) as u8,
                    OutPacket::power(CLIENT, self.seq.take(), power::OFF),
                );
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests;

//! GIP reception of every client, run by the WLAN reader thread.
//!
//! Decodes the packets ([`Receiver`]), logs what controllers do and hands
//! what needs an answer or a timer to the event loop as [`HostEvent`]s
//! (sent there by [`xdongle_core::gip::Host`]). Each announced controller
//! gets a virtual gamepad ([`Gamepad`]), removed when it turns off or leaves.
//! The gamepad is created once IDENTIFY tells its buttons (Share), as xone;
//! without IDENTIFY, at its first input (the host starts it after 2 s).
//! All buffers are allocated once, when the reader starts (the gamepad when
//! the controller is identified): input reports never allocate.
//! Rumble requests are read by the [`crate::ff`] thread through
//! [`Controllers::ff_fds`] / [`Controllers::ff_read`].

use std::os::fd::OwnedFd;

use crate::ff::Waker;
use crate::gamepad::{self, Backend, Gamepad};
use xdongle_core::gip::report::Buttons;
use xdongle_core::gip::rumble::FfEvent;
use xdongle_core::gip::{
    Announce, Battery, HostEvent, Identify, InputReport, Notice, Profile, ReceiveError, Receiver,
};
use xdongle_core::mt76::client::MAX_WCID;
use xdongle_core::mt76::radio::MacFmt;

/// Reception state of one client.
struct Slot<P> {
    assoc_id: u32,
    rx: Receiver,
    input: InputReport,
    guide: bool,
    battery: Option<Battery>,
    /// Last ANNOUNCE of the controller (`None` once it turned off).
    announce: Option<Announce>,
    profile: Profile,
    pad: Option<Gamepad<P>>,
}

/// Create the gamepad of client `wcid` if it has none yet and announced
/// itself. Returns whether one was created.
fn create<B: Backend>(
    backend: &mut B,
    wcid: u8,
    announce: Option<&Announce>,
    profile: &Profile,
    pad: &mut Option<Gamepad<B::Pad>>,
) -> bool {
    let Some(a) = announce else { return false };
    if pad.is_some() {
        return false;
    }
    match backend.create(a, profile) {
        Ok(p) => {
            *pad = Some(Gamepad::new(p));
            log::info!(
                "client {wcid}: gamepad \"{}\" created{}{}",
                gamepad::name(a),
                if profile.has_share() { ", Share" } else { "" },
                if profile.paddles.any() {
                    ", paddles"
                } else {
                    ""
                },
            );
            true
        }
        Err(e) => {
            log::warn!(
                "client {wcid}: cannot create the gamepad: {e} \
                 (is /dev/uinput writable? run as root)"
            );
            false
        }
    }
}

/// Write `input` to the gamepad; on failure the gamepad is removed (returns
/// `true`).
fn forward<P: gamepad::Pad>(wcid: u8, pad: &mut Option<Gamepad<P>>, input: &InputReport) -> bool {
    if let Some(p) = pad
        && let Err(e) = p.input(input)
    {
        log::warn!("client {wcid}: gamepad write failed, removed: {e}");
        *pad = None;
        return true;
    }
    false
}

/// Reception state of every client.
pub struct Controllers<B: Backend> {
    slots: Vec<Slot<B::Pad>>,
    backend: B,
    waker: Option<Waker>,
}

impl<B: Backend> Controllers<B> {
    /// Allocate the state of every client; gamepads come from `backend`.
    pub fn new(backend: B) -> Self {
        Self {
            slots: (0..MAX_WCID)
                .map(|_| Slot {
                    assoc_id: 0,
                    rx: Receiver::new(),
                    input: InputReport::default(),
                    guide: false,
                    battery: None,
                    announce: None,
                    profile: Profile::default(),
                    pad: None,
                })
                .collect(),
            backend,
            waker: None,
        }
    }

    /// Tell `waker` whenever a gamepad is created or removed.
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    fn changed(&self) {
        if let Some(w) = &self.waker {
            w.wake();
        }
    }

    /// Add the descriptors to watch for rumble requests to `out`, as
    /// `(wcid, duplicate)`.
    pub fn ff_fds(&self, out: &mut Vec<(u8, OwnedFd)>) {
        for (wcid, slot) in (1..=MAX_WCID).zip(&self.slots) {
            if let Some(fd) = slot.pad.as_ref().and_then(Gamepad::ff_fd) {
                match fd.try_clone_to_owned() {
                    Ok(fd) => out.push((wcid, fd)),
                    Err(e) => log::warn!("client {wcid}: rumble unavailable: {e}"),
                }
            }
        }
    }

    /// Read the pending rumble requests of client `wcid`; `emit` gets
    /// them with the association id. A failing gamepad is removed.
    pub fn ff_read(&mut self, wcid: u8, emit: &mut impl FnMut(u32, FfEvent)) {
        let Some(slot) = usize::from(wcid)
            .checked_sub(1)
            .and_then(|i| self.slots.get_mut(i))
        else {
            return;
        };
        let assoc_id = slot.assoc_id;
        let Some(pad) = &mut slot.pad else { return };
        if let Err(e) = pad.ff_read(&mut |ev| {
            log::trace!("client {wcid}: {ev:?}");
            emit(assoc_id, ev);
        }) {
            log::warn!("client {wcid}: gamepad read failed, removed: {e}");
            slot.pad = None;
            self.changed();
        }
    }

    /// Remove the gamepads of the clients that left: `current(wcid)` is the
    /// association id of client `wcid` now (0 if none).
    pub fn retain(&mut self, current: impl Fn(u8) -> u32) {
        let mut changed = false;
        for (wcid, slot) in (1..=MAX_WCID).zip(&mut self.slots) {
            if slot.pad.is_some() && current(wcid) != slot.assoc_id {
                slot.pad = None;
                changed = true;
                log::info!("client {wcid}: gone, gamepad removed");
            }
        }
        if changed {
            self.changed();
        }
    }

    /// Gamepad of client `wcid`, mutable.
    #[cfg(test)]
    pub fn pad_mut(&mut self, wcid: u8) -> Option<&mut B::Pad> {
        let slot = self.slots.get_mut(usize::from(wcid).checked_sub(1)?)?;
        slot.pad.as_mut().map(Gamepad::pad_mut)
    }

    /// Whether client `wcid` has a gamepad.
    #[cfg(test)]
    pub fn pad(&self, wcid: u8) -> Option<&B::Pad> {
        let slot = self.slots.get(usize::from(wcid).checked_sub(1)?)?;
        slot.pad.as_ref().map(Gamepad::pad)
    }

    /// Process a data frame body of client `wcid` (association
    /// `assoc_id`). `emit` gets the events for the event loop. Returns the
    /// number of valid packets.
    pub fn process(
        &mut self,
        wcid: u8,
        assoc_id: u32,
        payload: &[u8],
        emit: &mut impl FnMut(HostEvent),
    ) -> Result<usize, ReceiveError> {
        let Self {
            slots,
            backend,
            waker,
        } = self;
        let mut changed = false;
        let Some(slot) = usize::from(wcid)
            .checked_sub(1)
            .and_then(|i| slots.get_mut(i))
        else {
            return Ok(0);
        };
        if slot.assoc_id != assoc_id {
            // New controller in this slot: start afresh.
            slot.assoc_id = assoc_id;
            slot.rx.reset();
            slot.input = InputReport::default();
            slot.guide = false;
            slot.battery = None;
            slot.announce = None;
            slot.profile = Profile::default();
            if slot.pad.take().is_some() {
                changed = true;
                log::info!("client {wcid}: replaced, gamepad removed");
            }
        }
        let Slot {
            rx,
            input,
            guide,
            battery,
            announce,
            profile,
            pad,
            ..
        } = slot;
        let result = rx.process(payload, &mut |n| match n {
            Notice::Send(p) => emit(HostEvent::Send(p)),
            Notice::Announce(a) => {
                log::info!(
                    "client {wcid}: {} {} ({:04x}:{:04x}), firmware {}.{}.{}.{}",
                    a.model(),
                    MacFmt(&a.address),
                    a.vendor_id,
                    a.product_id,
                    a.firmware[0],
                    a.firmware[1],
                    a.firmware[2],
                    a.firmware[3]
                );
                // The gamepad waits for IDENTIFY (its buttons); one that
                // exists already (same controller announcing again) stays.
                *announce = Some(a);
                if pad.is_none() {
                    *profile = Profile::new(&a, None);
                }
                emit(HostEvent::Announce(a));
            }
            Notice::Identify(d) => match Identify::parse(d) {
                Some(id) => {
                    for c in id.classes() {
                        log::debug!("client {wcid}: class {}", String::from_utf8_lossy(c));
                    }
                    log::debug!(
                        "client {wcid}: identified, {} interfaces",
                        id.interfaces().count()
                    );
                    if pad.is_none()
                        && let Some(a) = announce
                    {
                        *profile = Profile::new(a, Some(&id));
                    }
                    changed |= create(backend, wcid, announce.as_ref(), profile, pad);
                    emit(HostEvent::Identified);
                }
                None => {
                    log::warn!("client {wcid}: invalid IDENTIFY ({} bytes)", d.len());
                    changed |= create(backend, wcid, announce.as_ref(), profile, pad);
                }
            },
            Notice::Status(s) => {
                if !s.connected {
                    log::info!("client {wcid}: controller turned off");
                    *announce = None;
                    if pad.take().is_some() {
                        changed = true;
                        log::info!("client {wcid}: gamepad removed");
                    }
                    emit(HostEvent::PoweredOff);
                } else if *battery != Some(s.battery) {
                    *battery = Some(s.battery);
                    log::info!("client {wcid}: {}", s.battery);
                }
            }
            Notice::Guide(down) => {
                changed |= create(backend, wcid, announce.as_ref(), profile, pad);
                if let Some(p) = pad
                    && let Err(e) = p.guide(down)
                {
                    log::warn!("client {wcid}: gamepad write failed, removed: {e}");
                    *pad = None;
                    changed = true;
                }
                if *guide != down {
                    *guide = down;
                    log::debug!(
                        "client {wcid}: Guide {}",
                        if down { "pressed" } else { "released" }
                    );
                }
            }
            Notice::Input { report, data } => {
                // No IDENTIFY: created now, without the Share button.
                changed |= create(backend, wcid, announce.as_ref(), profile, pad);
                let r = InputReport {
                    extra: profile.input_extra(data, input.extra),
                    ..report
                };
                if r.buttons != input.buttons || r.extra != input.extra {
                    log::debug!(
                        "client {wcid}: buttons {} extra {:#04x}",
                        Buttons(r.buttons),
                        r.extra
                    );
                }
                log::trace!("client {wcid}: {r:?}");
                *input = r;
                changed |= forward(wcid, pad, input);
            }
            Notice::Firmware(d) => match profile.firmware_extra(d, input.extra) {
                Some(e) => {
                    if e != input.extra {
                        log::debug!("client {wcid}: paddles {e:#04x}");
                    }
                    input.extra = e;
                    changed |= forward(wcid, pad, input);
                }
                None => log::debug!("client {wcid}: FIRMWARE packet ({} bytes) ignored", d.len()),
            },
            Notice::Other { header, data } => log::debug!(
                "client {wcid}: GIP command {:#04x} options {:#04x} ({} bytes) ignored",
                header.command,
                header.options,
                data.len()
            ),
        });
        if changed && let Some(w) = waker {
            w.wake();
        }
        result
    }
}

#[cfg(test)]
mod tests;

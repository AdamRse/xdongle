//! GIP reception of every client, run by the WLAN reader thread.
//!
//! Decodes the packets ([`Receiver`]), logs what controllers do and hands
//! what needs an answer or a timer to the event loop as [`HostEvent`]s
//! (sent there by [`xdongle_core::gip::Host`]). All buffers are allocated
//! once, when the reader starts: input reports never allocate.

use xdongle_core::gip::report::Buttons;
use xdongle_core::gip::{
    Battery, HostEvent, Identify, InputReport, Notice, ReceiveError, Receiver,
};
use xdongle_core::mt76::client::MAX_WCID;
use xdongle_core::mt76::radio::MacFmt;

/// Reception state of one client.
struct Slot {
    assoc_id: u32,
    rx: Receiver,
    input: InputReport,
    guide: bool,
    battery: Option<Battery>,
}

/// Reception state of every client.
pub struct Controllers {
    slots: Vec<Slot>,
}

impl Default for Controllers {
    fn default() -> Self {
        Self::new()
    }
}

impl Controllers {
    /// Allocate the state of every client.
    pub fn new() -> Self {
        Self {
            slots: (0..MAX_WCID)
                .map(|_| Slot {
                    assoc_id: 0,
                    rx: Receiver::new(),
                    input: InputReport::default(),
                    guide: false,
                    battery: None,
                })
                .collect(),
        }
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
        let Some(slot) = usize::from(wcid)
            .checked_sub(1)
            .and_then(|i| self.slots.get_mut(i))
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
        }
        let Slot {
            rx,
            input,
            guide,
            battery,
            ..
        } = slot;
        rx.process(payload, &mut |n| match n {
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
                    emit(HostEvent::Identified);
                }
                None => log::warn!("client {wcid}: invalid IDENTIFY ({} bytes)", d.len()),
            },
            Notice::Status(s) => {
                if !s.connected {
                    log::info!("client {wcid}: controller turned off");
                    emit(HostEvent::PoweredOff);
                } else if *battery != Some(s.battery) {
                    *battery = Some(s.battery);
                    log::info!("client {wcid}: {}", s.battery);
                }
            }
            Notice::Guide(down) => {
                if *guide != down {
                    *guide = down;
                    log::debug!(
                        "client {wcid}: Guide {}",
                        if down { "pressed" } else { "released" }
                    );
                }
            }
            Notice::Input(r) => {
                if r.buttons != input.buttons {
                    log::debug!("client {wcid}: buttons {}", Buttons(r.buttons));
                }
                log::trace!("client {wcid}: {r:?}");
                *input = r;
            }
            Notice::Other { header, data } => log::debug!(
                "client {wcid}: GIP command {:#04x} options {:#04x} ({} bytes) ignored",
                header.command,
                header.options,
                data.len()
            ),
        })
    }
}

#[cfg(test)]
mod tests;

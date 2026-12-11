//! Running dongle: pairing, association and removal of controllers.
//!
//! Split in two halves, like xone (`transport/dongle.c`, GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>):
//! - [`RxHandler`]: used by the threads reading the IN endpoints. Decodes
//!   each message without allocating, hands command responses to the MCU
//!   layer, filters controller data and turns everything else into an
//!   [`Event`];
//! - [`Dongle`]: owns the MT76 driver, runs the events one at a time (xone's
//!   ordered `event_wq`) and the timers (pairing timeout, channel scan,
//!   handshake guard).
//!
//! The client table is shared. Never hold its lock while sending a command:
//! commands wait for responses delivered by the reader threads.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::clients::ClientTable;
use super::rx::{Frame, Message, RxError, client_cmd, fc, parse_message};
use super::{MacAddr, is_valid_unicast};
use crate::mt76::radio::MacFmt;
use crate::mt76::{LedMode, Mt76, ResponseSignal, Result, message::event};
use crate::usb::UsbTransport;

/// Pairing stops by itself after this long (xone).
pub const PAIRING_TIMEOUT: Duration = Duration::from_secs(60);
/// While pairing with nothing heard, try the next channel this often
/// (xone `XONE_DONGLE_PAIR_SCAN_INTERVAL`).
pub const PAIR_SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// A client that sends nothing this long after associating is dropped
/// (xone `XONE_DONGLE_HANDSHAKE_TIMEOUT`).
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// A silent client associating again is dropped only past this age
/// (xone `XONE_DONGLE_REASSOC_MIN_AGE`).
pub const REASSOC_MIN_AGE: Duration = Duration::from_secs(1);

/// Something for [`Dongle::handle`] to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Dongle button pressed: start pairing.
    Button,
    /// Pairing asked by the user (command line, signal).
    PairCommand,
    /// A controller asks to associate.
    Associate {
        /// Controller address.
        address: MacAddr,
    },
    /// A client left (disassociation or loss reported by the chip).
    Disassociate {
        /// Its WCID.
        wcid: u8,
        /// Association it belonged to (ignored if the slot changed since).
        assoc_id: u32,
    },
    /// A controller asks to pair.
    PairClient {
        /// Controller address.
        address: MacAddr,
    },
}

/// What a received message turned into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rx<'a> {
    /// Nothing more to do.
    Done,
    /// To run by [`Dongle::handle`].
    Event(Event),
    /// Data (GIP packets) from an associated client.
    Data {
        /// Client WCID.
        wcid: u8,
        /// Frame body.
        payload: &'a [u8],
    },
}

/// State shared between [`Dongle`] and the [`RxHandler`]s.
#[derive(Debug)]
struct Shared {
    address: MacAddr,
    clients: Mutex<ClientTable>,
    responses: Arc<ResponseSignal>,
    pairing: AtomicBool,
    /// Last sign of a controller nearby while pairing (scan pauses).
    last_rx: Mutex<Instant>,
}

impl Shared {
    fn clients(&self) -> MutexGuard<'_, ClientTable> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn touch(&self) {
        if self.pairing.load(Ordering::Relaxed) {
            self.set_last_rx(Instant::now());
        }
    }

    fn set_last_rx(&self, at: Instant) {
        *self.last_rx.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }

    fn last_rx(&self) -> Instant {
        *self.last_rx.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Decoder used by the reader threads (cheap to clone).
#[derive(Debug, Clone)]
pub struct RxHandler {
    shared: Arc<Shared>,
}

impl RxHandler {
    /// Process one IN transfer (xone `xone_dongle_process_message`).
    pub fn handle<'a>(&self, data: &'a [u8]) -> std::result::Result<Rx<'a>, RxError> {
        let s = &self.shared;
        let rx = match parse_message(data)? {
            Message::CommandResponse { seq, evt } => {
                if evt != event::CMD_DONE {
                    log::debug!("MCU response {seq}: event {evt}");
                }
                s.responses.notify(seq);
                Rx::Done
            }
            Message::Button => {
                s.touch();
                Rx::Event(Event::Button)
            }
            Message::ClientLost { wcid } => {
                log::debug!("chip lost client {wcid}");
                self.disassociate(wcid, None)
            }
            Message::Frame(frame) => self.frame(frame),
            Message::Event { evt } => {
                if evt == event::COREDUMP {
                    log::warn!("dongle firmware reported a core dump");
                } else {
                    log::trace!("MCU event {evt:#04x} ignored");
                }
                Rx::Done
            }
            Message::Ignored => Rx::Done,
        };
        Ok(rx)
    }

    /// xone `xone_dongle_process_frame`.
    fn frame<'a>(&self, frame: Frame<'a>) -> Rx<'a> {
        let s = &self.shared;
        match frame {
            Frame::Data {
                wcid,
                source,
                payload,
            } => {
                let Some(first) = s.clients().accept_data(wcid, &source) else {
                    if s.pairing.load(Ordering::Relaxed) {
                        log::debug!(
                            "pairing: data from unknown {} (wcid {wcid}, {} bytes)",
                            MacFmt(&source),
                            payload.len()
                        );
                    }
                    return Rx::Done;
                };
                if first {
                    log::info!("controller {} (client {wcid}) is talking", MacFmt(&source));
                }
                // Traffic: we are on the right channel, do not scan away.
                s.touch();
                Rx::Data { wcid, payload }
            }
            Frame::AssociationRequest {
                destination,
                source,
            } => {
                // Spurious requests from the scan, or for another adapter.
                if !is_valid_unicast(&source) || destination != s.address {
                    log::debug!(
                        "association request from {} to {} ignored",
                        MacFmt(&source),
                        MacFmt(&destination)
                    );
                    return Rx::Done;
                }
                log::debug!("association request from {}", MacFmt(&source));
                s.touch();
                Rx::Event(Event::Associate { address: source })
            }
            Frame::Disassociation { wcid, source } => self.disassociate(wcid, Some(&source)),
            Frame::ClientCommand {
                wcid,
                source,
                command,
                ..
            } => match command {
                client_cmd::PAIR_REQ => {
                    log::debug!("pairing request from {} (wcid {wcid})", MacFmt(&source));
                    s.touch();
                    Rx::Event(Event::PairClient { address: source })
                }
                client_cmd::ENABLE_ENCRYPTION => {
                    log::debug!(
                        "client {wcid} ({}) asks for encryption: not supported yet",
                        MacFmt(&source)
                    );
                    Rx::Done
                }
                other => {
                    log::debug!(
                        "client command {other:#04x} from {} ignored",
                        MacFmt(&source)
                    );
                    Rx::Done
                }
            },
            Frame::Management {
                frame_control,
                destination,
                source,
            } => {
                // Pairing diagnostics: what a controller may send before
                // asking to pair. Beacons of nearby networks are skipped.
                if frame_control & fc::TYPE_MASK != fc::BEACON && s.pairing.load(Ordering::Relaxed)
                {
                    log::debug!(
                        "pairing: management frame {frame_control:#06x} from {} to {}",
                        MacFmt(&source),
                        MacFmt(&destination)
                    );
                }
                Rx::Done
            }
            Frame::Other { .. } => Rx::Done,
        }
    }

    fn disassociate<'a>(&self, wcid: u8, source: Option<&MacAddr>) -> Rx<'a> {
        let assoc_id = self.shared.clients().assoc_id(wcid, source);
        if assoc_id == 0 {
            return Rx::Done;
        }
        Rx::Event(Event::Disassociate { wcid, assoc_id })
    }
}

/// The running dongle.
pub struct Dongle<T: UsbTransport> {
    mt: Mt76<T>,
    shared: Arc<Shared>,
    pairing: bool,
    pairing_until: Option<Instant>,
    next_scan: Option<Instant>,
    scan_index: usize,
    /// Rotate channels while pairing (xone); can be turned off.
    channel_scan: bool,
}

impl<T: UsbTransport> Dongle<T> {
    /// Take over an initialised driver. From now on the event endpoint must
    /// be read continuously, through [`Dongle::rx_handler`].
    pub fn new(mut mt: Mt76<T>) -> Self {
        let responses = Arc::new(ResponseSignal::new());
        mt.attach_responses(Arc::clone(&responses));
        let shared = Arc::new(Shared {
            address: mt.address(),
            clients: Mutex::new(ClientTable::new()),
            responses,
            pairing: AtomicBool::new(false),
            last_rx: Mutex::new(Instant::now()),
        });
        Self {
            mt,
            shared,
            pairing: false,
            pairing_until: None,
            next_scan: None,
            scan_index: 0,
            channel_scan: true,
        }
    }

    /// Enable or disable the channel rotation while pairing (on by default).
    pub fn set_channel_scan(&mut self, enable: bool) {
        self.channel_scan = enable;
    }

    /// Decoder for the reader threads.
    pub fn rx_handler(&self) -> RxHandler {
        RxHandler {
            shared: Arc::clone(&self.shared),
        }
    }

    /// MT76 driver.
    pub fn mt76(&self) -> &Mt76<T> {
        &self.mt
    }

    /// Whether pairing is enabled.
    pub fn is_pairing(&self) -> bool {
        self.pairing
    }

    /// Number of associated clients.
    pub fn client_count(&self) -> usize {
        self.shared.clients().len()
    }

    /// Put the LED in its idle state (off: no client yet). Called once the
    /// readers run; the LED only blinks while pairing.
    pub fn start(&mut self) -> Result<()> {
        self.mt.set_led_mode(self.idle_led())
    }

    /// LED when not pairing.
    fn idle_led(&self) -> LedMode {
        if self.client_count() > 0 {
            LedMode::On
        } else {
            LedMode::Off
        }
    }

    /// Run one event.
    pub fn handle(&mut self, event: Event, now: Instant) -> Result<()> {
        match event {
            Event::Button => {
                log::info!("dongle button pressed");
                self.set_pairing(true, now)
            }
            Event::PairCommand => self.set_pairing(true, now),
            Event::Associate { address } => self.associate(address, now),
            Event::Disassociate { wcid, assoc_id } => {
                let removed = {
                    let mut clients = self.shared.clients();
                    if clients.assoc_id(wcid, None) == assoc_id {
                        clients.remove(wcid)
                    } else {
                        None
                    }
                };
                match removed {
                    Some(c) => {
                        log::info!("controller {} left (client {wcid})", MacFmt(&c.address));
                        self.free_client(wcid)
                    }
                    None => Ok(()),
                }
            }
            Event::PairClient { address } => {
                log::info!("controller {} paired", MacFmt(&address));
                self.mt.pair_client(&address)?;
                self.set_pairing(false, now)
            }
        }
    }

    /// Enable or disable pairing (xone `xone_dongle_pairing_handler`).
    pub fn set_pairing(&mut self, enable: bool, now: Instant) -> Result<()> {
        if self.pairing == enable {
            return Ok(());
        }
        self.mt.set_pairing(enable)?;
        let led = if enable {
            LedMode::Blink
        } else {
            self.idle_led()
        };
        self.mt.set_led_mode(led)?;
        self.pairing = enable;
        self.shared.pairing.store(enable, Ordering::Relaxed);
        if enable {
            log::info!(
                "pairing for {} s on channel {}: press the pairing button of the controller",
                PAIRING_TIMEOUT.as_secs(),
                self.mt.channel().map_or(0, |c| c.index)
            );
            self.shared.set_last_rx(now);
            self.scan_index = self.mt.channel_index().unwrap_or(0);
            self.pairing_until = Some(now + PAIRING_TIMEOUT);
            self.next_scan = self.channel_scan.then(|| now + PAIR_SCAN_INTERVAL);
        } else {
            log::info!("pairing stopped");
            self.pairing_until = None;
            self.next_scan = None;
        }
        Ok(())
    }

    /// xone `xone_dongle_add_client`.
    fn associate(&mut self, address: MacAddr, now: Instant) -> Result<()> {
        // A controller with a slot associating again gave up on it: drop the
        // slot if it never talked (xone `xone_dongle_drop_abandoned_client`).
        let abandoned = {
            let mut clients = self.shared.clients();
            match clients.find(&address) {
                Some(wcid) => {
                    let keep = clients.get(wcid).is_some_and(|c| {
                        c.gip_started
                            || now.saturating_duration_since(c.associated_at) < REASSOC_MIN_AGE
                    });
                    if keep {
                        return Ok(());
                    }
                    clients.remove(wcid);
                    clients.mark_reaped(wcid, now);
                    Some(wcid)
                }
                None => None,
            }
        };
        if let Some(wcid) = abandoned {
            log::warn!("client {wcid} associated again before talking, dropping it");
            self.free_client(wcid)?;
        }

        // Publish before the chip learns the WCID: it may report a loss
        // right away.
        let Some(wcid) = self.shared.clients().insert(address, now) else {
            log::warn!("controller {}: no free client slot", MacFmt(&address));
            return Ok(());
        };
        if let Err(e) = self.mt.associate_client(wcid, &address) {
            let mut clients = self.shared.clients();
            clients.remove(wcid);
            clients.mark_reaped(wcid, now);
            return Err(e);
        }
        log::info!("controller {} connected (client {wcid})", MacFmt(&address));
        if !self.pairing {
            self.mt.set_led_mode(LedMode::On)?;
        }
        Ok(())
    }

    /// Forget a client already taken out of the table
    /// (xone `xone_dongle_free_client`).
    fn free_client(&mut self, wcid: u8) -> Result<()> {
        let removed = self.mt.remove_client(wcid);
        if self.client_count() == 0 && !self.pairing {
            self.mt.set_led_mode(LedMode::Off)?;
        }
        removed
    }

    /// Next time [`Dongle::tick`] has something to do.
    pub fn next_deadline(&self) -> Option<Instant> {
        let handshake = self
            .shared
            .clients()
            .iter()
            .filter(|(_, c)| !c.gip_started)
            .map(|(_, c)| c.associated_at + HANDSHAKE_TIMEOUT)
            .min();
        [self.pairing_until, self.next_scan, handshake]
            .into_iter()
            .flatten()
            .min()
    }

    /// Run the timers that are due.
    pub fn tick(&mut self, now: Instant) -> Result<()> {
        if self.pairing_until.is_some_and(|t| now >= t) {
            log::info!(
                "no controller paired within {} s",
                PAIRING_TIMEOUT.as_secs()
            );
            self.set_pairing(false, now)?;
        }
        if self.next_scan.is_some_and(|t| now >= t) {
            self.pairing_scan(now)?;
        }
        self.handshake_check(now)
    }

    /// Try the next channel while pairing if nothing was heard
    /// (xone `xone_dongle_pairing_scan`).
    fn pairing_scan(&mut self, now: Instant) -> Result<()> {
        self.next_scan = Some(now + PAIR_SCAN_INTERVAL);
        // Never move while a client is connecting or connected, nor right
        // after hearing a controller.
        if self.client_count() > 0
            || now.saturating_duration_since(self.shared.last_rx()) < PAIR_SCAN_INTERVAL
        {
            return Ok(());
        }
        let count = self.mt.channels().len();
        let next = (self.scan_index + 1) % count;
        let previous = self.mt.channel().map_or(0, |c| c.index);
        // The beacon announces the channel: keep it in line with the one
        // we listen on (xone leaves the old channel in it).
        match self
            .mt
            .set_channel(next)
            .and_then(|()| self.mt.write_beacon(true))
        {
            Ok(()) => log::debug!(
                "pairing scan: channel {previous} -> {}",
                self.mt.channel().map_or(0, |c| c.index)
            ),
            Err(e) => log::debug!("pairing scan: channel switch failed: {e}"),
        }
        self.scan_index = next;
        self.shared.set_last_rx(now);
        Ok(())
    }

    /// Drop clients that never talked (xone `xone_dongle_handshake_check`).
    fn handshake_check(&mut self, now: Instant) -> Result<()> {
        loop {
            let stale = {
                let mut clients = self.shared.clients();
                let wcid = clients
                    .iter()
                    .find(|(_, c)| !c.gip_started && now >= c.associated_at + HANDSHAKE_TIMEOUT)
                    .map(|(w, _)| w);
                if let Some(w) = wcid {
                    clients.remove(w);
                    clients.mark_reaped(w, now);
                }
                wcid
            };
            let Some(wcid) = stale else {
                return Ok(());
            };
            log::warn!(
                "client {wcid} never started talking within {} s, dropping it",
                HANDSHAKE_TIMEOUT.as_secs()
            );
            self.free_client(wcid)?;
        }
    }

    /// Send GIP data to a client.
    pub fn send_client_data(&mut self, wcid: u8, data: &[u8]) -> Result<()> {
        let address = self.shared.clients().get(wcid).map(|c| c.address);
        match address {
            Some(a) => self.mt.send_client_data(wcid, &a, data),
            None => Err(crate::mt76::Mt76Error::InvalidArgument("no such client")),
        }
    }

    /// Stop: forget every client, LED and radio off. Every step is attempted;
    /// the first error is returned.
    pub fn shutdown(&mut self) -> Result<()> {
        let wcids: Vec<u8> = {
            let mut clients = self.shared.clients();
            let w: Vec<u8> = clients.iter().map(|(w, _)| w).collect();
            for &x in &w {
                clients.remove(x);
            }
            w
        };
        let mut result = Ok(());
        for wcid in wcids {
            result = result.and(self.mt.remove_client(wcid));
        }
        self.pairing = false;
        self.shared.pairing.store(false, Ordering::Relaxed);
        result.and(self.mt.shutdown())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mt76::message::port;
    use crate::mt76::regs;
    use crate::mt76::testing::{FakeChip, command_cmd, command_seq};
    use crate::usb::mock::{MockTransport, Op};
    use crate::wlan::rx::fc;
    use crate::wlan::rx::tests::{CTRL, DONGLE, message, wlan_frame};

    struct Setup {
        chip: FakeChip,
        dongle: Dongle<Arc<MockTransport>>,
        rx: RxHandler,
    }

    /// Dongle on a fake chip whose MCU answers through the response signal
    /// directly (stands for the reader thread).
    fn setup() -> Setup {
        let chip = FakeChip::new();
        let mut mt = chip.mt76();
        mt.set_address(DONGLE);
        let dongle = Dongle::new(mt);
        let signal = Arc::clone(&dongle.shared.responses);
        chip.mock.set_bulk_out_handler(Box::new(move |msg| {
            let seq = command_seq(msg);
            if msg[3] & 0xc0 == 0x40 && seq != 0 {
                signal.notify(seq);
            }
            None
        }));
        let rx = dongle.rx_handler();
        Setup { chip, dongle, rx }
    }

    /// MCU commands sent, as (cmd, payload) without padding concerns.
    fn commands(chip: &FakeChip) -> Vec<(u8, Vec<u8>)> {
        chip.mock
            .take_ops()
            .into_iter()
            .filter_map(|op| match op {
                Op::BulkOut(d) if d[3] & 0xc0 == 0x40 => {
                    Some((command_cmd(&d), d[4..d.len() - 4].to_vec()))
                }
                Op::BulkOut(d) => Some((0xff, d[4..d.len() - 4].to_vec())),
                _ => None,
            })
            .collect()
    }

    fn leds(cmds: &[(u8, Vec<u8>)]) -> Vec<u8> {
        cmds.iter()
            .filter(|(c, _)| *c == regs::cmd::LED_MODE_OP)
            .map(|(_, p)| p[0])
            .collect()
    }

    fn rx_filter_writes(ops: &[Op]) -> Vec<u32> {
        ops.iter()
            .filter_map(|op| match op {
                Op::ControlOut {
                    request: 0x06,
                    index: 0x1400,
                    data,
                    ..
                } => Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn responses_are_signalled_and_waiting_is_on() {
        let s = setup();
        assert!(s.dongle.mt.waits_responses());
        let m = message(port::CPU_RX, event::CMD_DONE, 3, &[]);
        assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
    }

    #[test]
    fn pairing_on_then_timeout() {
        let mut s = setup();
        let t0 = Instant::now();
        s.dongle.handle(Event::PairCommand, t0).unwrap();
        assert!(s.dongle.is_pairing());
        let ops = s.chip.mock.ops();
        assert_eq!(rx_filter_writes(&ops), [regs::RX_FILTER_PROMISCUOUS]);
        let cmds = commands(&s.chip);
        assert_eq!(leds(&cmds), [LedMode::Blink as u8]);
        // Beacon with the pairing flag.
        let beacon = cmds
            .iter()
            .find(|(c, _)| *c == regs::cmd::BURST_WRITE)
            .unwrap();
        assert_eq!(beacon.1[4 + 20 + 36 + 10], 1);

        // Again: nothing sent.
        s.dongle.handle(Event::Button, t0).unwrap();
        assert!(commands(&s.chip).is_empty());

        assert_eq!(s.dongle.next_deadline(), Some(t0 + PAIR_SCAN_INTERVAL));
        s.dongle.tick(t0 + PAIRING_TIMEOUT).unwrap();
        assert!(!s.dongle.is_pairing());
        let ops = s.chip.mock.ops();
        assert_eq!(rx_filter_writes(&ops), [regs::RX_FILTER_NORMAL]);
        assert_eq!(leds(&commands(&s.chip)), [LedMode::Off as u8]);
        assert_eq!(s.dongle.next_deadline(), None);
    }

    #[test]
    fn pairing_scan_rotates_only_when_quiet() {
        let mut s = setup();
        let t0 = Instant::now();
        s.dongle.handle(Event::PairCommand, t0).unwrap();
        commands(&s.chip);

        // Quiet for 2 s: next channel (index 0 -> 1, channel 6).
        let t1 = t0 + PAIR_SCAN_INTERVAL;
        s.dongle.tick(t1).unwrap();
        let cmds = commands(&s.chip);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].0, regs::cmd::SWITCH_CHANNEL_OP);
        assert_eq!(cmds[0].1[0], 6);
        assert_eq!(s.dongle.mt.channel_index(), Some(1));
        // Beacon rewritten: pairing flag and new channel.
        assert_eq!(cmds[1].0, regs::cmd::BURST_WRITE);
        assert_eq!(cmds[1].1[4 + 20 + 36 + 10], 1);
        assert_eq!(cmds[1].1[4 + 20 + 36 + 14], 6);

        // Something heard: no rotation.
        s.dongle
            .shared
            .set_last_rx(t1 + Duration::from_millis(1500));
        s.dongle.tick(t1 + PAIR_SCAN_INTERVAL).unwrap();
        assert!(commands(&s.chip).is_empty());

        // A client: no rotation either.
        s.dongle
            .handle(Event::Associate { address: CTRL }, t1)
            .unwrap();
        commands(&s.chip);
        s.dongle.tick(t1 + PAIR_SCAN_INTERVAL * 4).unwrap();
        assert!(
            commands(&s.chip)
                .iter()
                .all(|(c, _)| *c != regs::cmd::SWITCH_CHANNEL_OP)
        );
    }

    #[test]
    fn channel_scan_can_be_disabled() {
        let mut s = setup();
        s.dongle.set_channel_scan(false);
        let t0 = Instant::now();
        s.dongle.handle(Event::PairCommand, t0).unwrap();
        commands(&s.chip);
        assert_eq!(s.dongle.next_deadline(), Some(t0 + PAIRING_TIMEOUT));
        s.dongle.tick(t0 + PAIR_SCAN_INTERVAL * 3).unwrap();
        assert!(commands(&s.chip).is_empty());
    }

    #[test]
    fn pairing_request_answers_and_stops_pairing() {
        let mut s = setup();
        let t0 = Instant::now();
        s.dongle.handle(Event::Button, t0).unwrap();
        commands(&s.chip);
        let m = wlan_frame(fc::RESERVED, 0, DONGLE, CTRL, &[0x70, 0x01]);
        let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
            unreachable!()
        };
        assert_eq!(ev, Event::PairClient { address: CTRL });
        s.dongle.handle(ev, t0).unwrap();
        let cmds = commands(&s.chip);
        // Pairing response (WLAN frame), then pairing off, LED off.
        assert_eq!(cmds[0].0, 0xff);
        assert_eq!(cmds[0].1[20 + 24..20 + 26], [0x70, 0x02]);
        assert!(!s.dongle.is_pairing());
        assert_eq!(leds(&cmds), [LedMode::Off as u8]);
    }

    #[test]
    fn association_data_and_disassociation() {
        let mut s = setup();
        let t0 = Instant::now();
        // Requests for another adapter or from invalid addresses: ignored.
        let other = wlan_frame(fc::ASSOC_REQ, 0, [0x62, 0x45, 0, 0, 0, 1], CTRL, &[]);
        assert_eq!(s.rx.handle(&other), Ok(Rx::Done));
        let bad = wlan_frame(fc::ASSOC_REQ, 0, DONGLE, [0xff; 6], &[]);
        assert_eq!(s.rx.handle(&bad), Ok(Rx::Done));

        let m = wlan_frame(fc::ASSOC_REQ, 0, DONGLE, CTRL, &[]);
        let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
            unreachable!()
        };
        s.dongle.handle(ev, t0).unwrap();
        assert_eq!(s.dongle.client_count(), 1);
        let cmds = commands(&s.chip);
        assert_eq!(cmds[1].0, regs::cmd::INIT_GAIN_OP);
        assert_eq!(cmds[1].1[..5], [1, 0, 0, 0, 0]);
        assert_eq!(leds(&cmds), [LedMode::On as u8]);

        // Data from the client, and from a stranger using its WCID.
        let gip = [0x02, 0x20, 0x01, 0x1c];
        let m = wlan_frame(fc::QOS_DATA, 1, DONGLE, CTRL, &gip);
        assert_eq!(
            s.rx.handle(&m),
            Ok(Rx::Data {
                wcid: 1,
                payload: &gip
            })
        );
        let m = wlan_frame(fc::QOS_DATA, 1, DONGLE, [2, 0, 0, 0, 0, 9], &gip);
        assert_eq!(s.rx.handle(&m), Ok(Rx::Done));

        // Same controller associating again after talking: kept.
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0 + REASSOC_MIN_AGE)
            .unwrap();
        assert!(commands(&s.chip).is_empty());

        // Disassociation from someone else: ignored; from the client: removed.
        let m = wlan_frame(fc::DISASSOC, 1, DONGLE, [2, 0, 0, 0, 0, 9], &[0, 0]);
        assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
        let m = wlan_frame(fc::DISASSOC, 1, DONGLE, CTRL, &[0, 0]);
        let Rx::Event(ev) = s.rx.handle(&m).unwrap() else {
            unreachable!()
        };
        assert_eq!(
            ev,
            Event::Disassociate {
                wcid: 1,
                assoc_id: 1
            }
        );
        s.dongle.handle(ev, t0).unwrap();
        assert_eq!(s.dongle.client_count(), 0);
        let cmds = commands(&s.chip);
        assert_eq!(cmds[0].1[..5], [2, 0, 0, 0, 0]);
        assert_eq!(leds(&cmds), [LedMode::Off as u8]);

        // A stale event for the old association does nothing.
        s.dongle.handle(ev, t0).unwrap();
        assert!(commands(&s.chip).is_empty());
    }

    #[test]
    fn client_lost_event() {
        let mut s = setup();
        let t0 = Instant::now();
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0)
            .unwrap();
        let m = message(port::CPU_RX, event::CLIENT_LOST, 0, &[1, 0, 0, 0]);
        assert_eq!(
            s.rx.handle(&m),
            Ok(Rx::Event(Event::Disassociate {
                wcid: 1,
                assoc_id: 1
            }))
        );
        let m = message(port::CPU_RX, event::CLIENT_LOST, 0, &[2, 0, 0, 0]);
        assert_eq!(s.rx.handle(&m), Ok(Rx::Done));
    }

    #[test]
    fn silent_clients_are_dropped() {
        let mut s = setup();
        let t0 = Instant::now();
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0)
            .unwrap();
        // Associating again quickly: kept.
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0)
            .unwrap();
        assert_eq!(s.dongle.client_count(), 1);
        commands(&s.chip);
        // Later, still silent: dropped and associated in a new slot.
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0 + REASSOC_MIN_AGE)
            .unwrap();
        assert_eq!(s.dongle.shared.clients().find(&CTRL), Some(2));

        assert_eq!(
            s.dongle.next_deadline(),
            Some(t0 + REASSOC_MIN_AGE + HANDSHAKE_TIMEOUT)
        );
        s.dongle
            .tick(t0 + REASSOC_MIN_AGE + HANDSHAKE_TIMEOUT)
            .unwrap();
        assert_eq!(s.dongle.client_count(), 0);
        assert_eq!(s.dongle.next_deadline(), None);
    }

    #[test]
    fn start_turns_the_led_off() {
        let mut s = setup();
        s.dongle.start().unwrap();
        assert_eq!(leds(&commands(&s.chip)), [LedMode::Off as u8]);
        assert_eq!(s.dongle.next_deadline(), None);
    }

    #[test]
    fn data_to_client_and_shutdown() {
        let mut s = setup();
        let t0 = Instant::now();
        assert!(s.dongle.send_client_data(1, &[1]).is_err());
        s.dongle
            .handle(Event::Associate { address: CTRL }, t0)
            .unwrap();
        commands(&s.chip);
        s.dongle.send_client_data(1, &[1, 2, 3]).unwrap();
        let cmds = commands(&s.chip);
        assert_eq!(cmds[0].0, regs::cmd::PACKET_TX);
        s.dongle.shutdown().unwrap();
        let cmds = commands(&s.chip);
        assert_eq!(cmds[0].1[..5], [2, 0, 0, 0, 0]);
        let last: Vec<u8> = cmds.iter().rev().take(2).map(|(c, _)| *c).collect();
        assert_eq!(last, [regs::cmd::POWER_SAVING_OP, regs::cmd::LED_MODE_OP]);
        assert_eq!(s.dongle.client_count(), 0);
    }
}

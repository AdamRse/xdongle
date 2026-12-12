//! Virtual gamepad exposed through uinput, one per controller.
//!
//! Identity, mapping and axis ranges follow the kernel xpad driver and xone
//! (`driver/gamepad.c`: `gip_gamepad_init_input`, `gip_gamepad_op_input`),
//! so SDL and Steam see a regular Xbox One controller. Only the values that
//! changed are written: the repeated input reports cost nothing.
//!
//! Rumble (unless disabled): `FF_RUMBLE` + `FF_GAIN`, [`MAX_EFFECTS`]
//! effects. The device fd is non-blocking; the requests of the games
//! (upload, erase, play, gain) are read by [`Pad::ff_read`] and forwarded
//! as they are ([`FfEvent`]): mixing and timing happen in the GIP host.
//! Effect handling inspired by xow (`controller/input.cpp`),
//! GPL-2.0-or-later, <https://github.com/medusalix/xow>.

use std::io;
use std::os::fd::{AsFd, BorrowedFd};

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, EventSummary, EventType, FFEffectCode,
    FFEffectKind, InputEvent, InputId, KeyCode, UInputCode, UinputAbsSetup,
};
use xdongle_core::gip::Profile;
use xdongle_core::gip::report::{button, extra};
use xdongle_core::gip::rumble::{Effect, FfEvent, MAX_EFFECTS};
use xdongle_core::gip::{Announce, InputReport};

/// Where the events of a gamepad go.
pub trait Pad {
    /// Write `events` followed by a synchronisation report.
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()>;

    /// Descriptor to watch for force-feedback requests (`None`: no rumble).
    fn ff_fd(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    /// Handle the pending force-feedback requests, without blocking.
    fn ff_read(&mut self, _out: &mut dyn FnMut(FfEvent)) -> io::Result<()> {
        Ok(())
    }
}

/// Creates the device of a controller.
pub trait Backend {
    /// Device type.
    type Pad: Pad;
    /// Create the device of the controller announced as `id`, with the
    /// model-specific buttons of `profile`.
    fn create(&mut self, id: &Announce, profile: &Profile) -> io::Result<Self::Pad>;
}

/// The real backend: `/dev/uinput`.
#[derive(Debug, Clone, Copy)]
pub struct Uinput {
    /// Offer rumble to the games.
    pub rumble: bool,
}

/// A uinput gamepad.
pub struct UinputPad {
    dev: VirtualDevice,
    rumble: bool,
}

/// Events read from the device at once (evdev reads at most 32).
const FF_BATCH: usize = 32;

impl Backend for Uinput {
    type Pad = UinputPad;

    fn create(&mut self, id: &Announce, profile: &Profile) -> io::Result<UinputPad> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for (_, key) in BUTTONS {
            keys.insert(key);
        }
        keys.insert(KeyCode::BTN_MODE);
        for key in extra_keys(profile) {
            keys.insert(key);
        }
        let name = name(id);
        let mut builder = VirtualDevice::builder()?
            .name(&name)
            .input_id(InputId::new(
                BusType::BUS_USB,
                id.vendor_id,
                id.product_id,
                version(id),
            ))
            .with_keys(&keys)?;
        for (code, value) in axes(&InputReport::default()) {
            let (min, max, fuzz, flat) = range(code);
            builder = builder.with_absolute_axis(&UinputAbsSetup::new(
                code,
                AbsInfo::new(value, min, max, fuzz, flat, 0),
            ))?;
        }
        if self.rumble {
            let mut ff = AttributeSet::<FFEffectCode>::new();
            ff.insert(FFEffectCode::FF_RUMBLE);
            ff.insert(FFEffectCode::FF_GAIN);
            // Bounded by MAX_EFFECTS (16).
            builder = builder
                .with_ff(&ff)?
                .with_ff_effects_max(MAX_EFFECTS as u32);
        }
        let dev = builder.build()?;
        // Requests are read only when poll says so; writes never block.
        rustix::io::ioctl_fionbio(&dev, true)?;
        Ok(UinputPad {
            dev,
            rumble: self.rumble,
        })
    }
}

impl UinputPad {
    /// Handle one event read from the device.
    fn ff_event(&mut self, ev: InputEvent, out: &mut dyn FnMut(FfEvent)) -> io::Result<()> {
        match ev.destructure() {
            EventSummary::UInput(ev, UInputCode::UI_FF_UPLOAD, _) => {
                let mut up = self.dev.process_ff_upload(ev)?;
                let id = u8::try_from(up.effect_id())
                    .ok()
                    .filter(|&i| usize::from(i) < MAX_EFFECTS);
                let data = up.effect();
                match (id, data.kind) {
                    (
                        Some(id),
                        FFEffectKind::Rumble {
                            strong_magnitude,
                            weak_magnitude,
                        },
                    ) => {
                        out(FfEvent::Upload {
                            id,
                            effect: Effect {
                                strong: strong_magnitude,
                                weak: weak_magnitude,
                                length_ms: data.replay.length,
                                delay_ms: data.replay.delay,
                            },
                        });
                        up.set_retval(0);
                    }
                    _ => {
                        log::debug!("unsupported effect {} refused", up.effect_id());
                        up.set_retval(-rustix::io::Errno::INVAL.raw_os_error());
                    }
                }
                // Dropping `up` answers the game.
            }
            EventSummary::UInput(ev, UInputCode::UI_FF_ERASE, _) => {
                let erase = self.dev.process_ff_erase(ev)?;
                if let Ok(id) = u8::try_from(erase.effect_id()) {
                    out(FfEvent::Erase { id });
                }
            }
            EventSummary::ForceFeedback(_, FFEffectCode::FF_GAIN, gain) => {
                out(FfEvent::Gain(
                    u16::try_from(gain.clamp(0, 0xffff)).unwrap_or(0),
                ));
            }
            EventSummary::ForceFeedback(_, code, count) => {
                if let Ok(id) = u8::try_from(code.0) {
                    out(FfEvent::Play {
                        id,
                        count: u32::try_from(count).unwrap_or(0),
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Pad for UinputPad {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.dev.emit(events)
    }

    fn ff_fd(&self) -> Option<BorrowedFd<'_>> {
        self.rumble.then(|| self.dev.as_fd())
    }

    fn ff_read(&mut self, out: &mut dyn FnMut(FfEvent)) -> io::Result<()> {
        if !self.rumble {
            return Ok(());
        }
        loop {
            let mut batch = [InputEvent::new(0, 0, 0); FF_BATCH];
            let mut n = 0;
            match self.dev.fetch_events() {
                Ok(events) => {
                    for (slot, ev) in batch.iter_mut().zip(events) {
                        *slot = ev;
                        n += 1;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
            if n == 0 {
                return Ok(());
            }
            for ev in &batch[..n] {
                self.ff_event(*ev, out)?;
            }
        }
    }
}

/// Device name, by model (xpad style).
pub fn name(id: &Announce) -> String {
    format!("Microsoft {}", id.model())
}

/// Device version: firmware major and minor (`3.1` → `0x0301`).
pub fn version(id: &Announce) -> u16 {
    (id.firmware[0] << 8) | (id.firmware[1] & 0xff)
}

/// Buttons of the input report. Codes as xpad: `BTN_X` is `BTN_NORTH`,
/// `BTN_Y` is `BTN_WEST` in the kernel headers.
const BUTTONS: [(u16, KeyCode); 10] = [
    (button::A, KeyCode::BTN_SOUTH),
    (button::B, KeyCode::BTN_EAST),
    (button::X, KeyCode::BTN_NORTH),
    (button::Y, KeyCode::BTN_WEST),
    (button::LB, KeyCode::BTN_TL),
    (button::RB, KeyCode::BTN_TR),
    (button::VIEW, KeyCode::BTN_SELECT),
    (button::MENU, KeyCode::BTN_START),
    (button::L3, KeyCode::BTN_THUMBL),
    (button::R3, KeyCode::BTN_THUMBR),
];

/// Model-specific buttons ([`InputReport::extra`]). Paddles use the
/// kernel 6.17 codes (`BTN_GRIPL`…, absent from evdev 0.13), as xpad and
/// xone; Share is `KEY_RECORD`.
const EXTRA: [(u8, KeyCode); 5] = [
    (extra::GRIP_L, KeyCode::new(0x224)),
    (extra::GRIP_R, KeyCode::new(0x225)),
    (extra::GRIP_L2, KeyCode::new(0x226)),
    (extra::GRIP_R2, KeyCode::new(0x227)),
    (extra::SHARE, KeyCode::KEY_RECORD),
];

/// Keys of `profile` among [`EXTRA`].
fn extra_keys(profile: &Profile) -> impl Iterator<Item = KeyCode> {
    let mut bits = 0;
    if profile.paddles.any() {
        bits |= extra::PADDLES;
    }
    if profile.has_share() {
        bits |= extra::SHARE;
    }
    EXTRA
        .into_iter()
        .filter(move |(bit, _)| bits & bit != 0)
        .map(|(_, key)| key)
}

/// Number of axes in [`axes`].
const AXES: usize = 8;

/// Most events a report can produce.
const MAX_EVENTS: usize = BUTTONS.len() + EXTRA.len() + AXES;

/// Axis values of a report. Y axes are inverted with `!` as xone/xpad
/// (`-y` would overflow at −32768); the D-pad is a hat, down = +1.
fn axes(r: &InputReport) -> [(Abs, i32); AXES] {
    let b = |bit: u16| i32::from(r.buttons & bit != 0);
    [
        (Abs::ABS_X, i32::from(r.left_x)),
        (Abs::ABS_Y, i32::from(!r.left_y)),
        (Abs::ABS_RX, i32::from(r.right_x)),
        (Abs::ABS_RY, i32::from(!r.right_y)),
        (Abs::ABS_Z, i32::from(r.left_trigger)),
        (Abs::ABS_RZ, i32::from(r.right_trigger)),
        (Abs::ABS_HAT0X, b(button::RIGHT) - b(button::LEFT)),
        (Abs::ABS_HAT0Y, b(button::DOWN) - b(button::UP)),
    ]
}

/// `(min, max, fuzz, flat)` of an axis (xpad `xpad_set_up_abs`). Sticks
/// are raw: games apply their own dead zone.
fn range(code: Abs) -> (i32, i32, i32, i32) {
    match code {
        Abs::ABS_Z | Abs::ABS_RZ => (0, 1023, 0, 0),
        Abs::ABS_HAT0X | Abs::ABS_HAT0Y => (-1, 1, 0, 0),
        _ => (-32768, 32767, 16, 128),
    }
}

fn key(code: KeyCode, down: bool) -> InputEvent {
    InputEvent::new(EventType::KEY.0, code.0, i32::from(down))
}

/// One controller's virtual gamepad and its last state.
pub struct Gamepad<P> {
    pad: P,
    last: InputReport,
    guide: bool,
}

impl<P: Pad> Gamepad<P> {
    /// Wrap a freshly created device (everything released, sticks centred).
    pub fn new(pad: P) -> Self {
        Self {
            pad,
            last: InputReport::default(),
            guide: false,
        }
    }

    /// Forward an input report: only what changed, nothing if identical.
    pub fn input(&mut self, r: &InputReport) -> io::Result<()> {
        let mut buf = [InputEvent::new(0, 0, 0); MAX_EVENTS];
        let mut n = 0;
        let changed = self.last.buttons ^ r.buttons;
        for (bit, code) in BUTTONS {
            if changed & bit != 0 {
                buf[n] = key(code, r.buttons & bit != 0);
                n += 1;
            }
        }
        let changed = self.last.extra ^ r.extra;
        for (bit, code) in EXTRA {
            if changed & bit != 0 {
                buf[n] = key(code, r.extra & bit != 0);
                n += 1;
            }
        }
        for ((code, old), (_, new)) in axes(&self.last).into_iter().zip(axes(r)) {
            if old != new {
                buf[n] = InputEvent::new(EventType::ABSOLUTE.0, code.0, new);
                n += 1;
            }
        }
        self.last = *r;
        if n == 0 {
            return Ok(());
        }
        self.pad.emit(&buf[..n])
    }

    /// Forward the Guide button.
    pub fn guide(&mut self, down: bool) -> io::Result<()> {
        if self.guide == down {
            return Ok(());
        }
        self.guide = down;
        self.pad.emit(&[key(KeyCode::BTN_MODE, down)])
    }

    /// Descriptor to watch for force-feedback requests.
    pub fn ff_fd(&self) -> Option<BorrowedFd<'_>> {
        self.pad.ff_fd()
    }

    /// Handle the pending force-feedback requests.
    pub fn ff_read(&mut self, out: &mut dyn FnMut(FfEvent)) -> io::Result<()> {
        self.pad.ff_read(out)
    }

    /// The device.
    #[cfg(test)]
    pub fn pad(&self) -> &P {
        &self.pad
    }

    /// The device, mutable.
    #[cfg(test)]
    pub fn pad_mut(&mut self) -> &mut P {
        &mut self.pad
    }
}

/// Recording backend for the tests.
#[cfg(test)]
pub mod testing {
    use super::*;

    /// An event as `(type, code, value)`.
    pub type Ev = (u16, u16, i32);

    /// A device that records what it gets, one entry per `emit`, and
    /// hands out the rumble requests queued in `ff` (fails if `ff_fail`).
    #[derive(Debug, Default)]
    pub struct FakePad {
        pub name: String,
        pub profile: Profile,
        pub emitted: Vec<Vec<Ev>>,
        pub ff: Vec<FfEvent>,
        pub ff_fail: bool,
    }

    impl Pad for FakePad {
        fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.emitted.push(
                events
                    .iter()
                    .map(|e| (e.event_type().0, e.code(), e.value()))
                    .collect(),
            );
            Ok(())
        }

        fn ff_read(&mut self, out: &mut dyn FnMut(FfEvent)) -> io::Result<()> {
            if self.ff_fail {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            self.ff.drain(..).for_each(out);
            Ok(())
        }
    }

    /// A device that only counts events: no allocation, for the hot path
    /// checks.
    #[derive(Debug, Default)]
    pub struct CountingPad {
        pub events: usize,
    }

    impl Pad for CountingPad {
        fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
            self.events += events.len();
            Ok(())
        }
    }

    /// Creates [`CountingPad`]s.
    #[derive(Debug, Default)]
    pub struct CountingBackend;

    impl Backend for CountingBackend {
        type Pad = CountingPad;

        fn create(&mut self, _: &Announce, _: &Profile) -> io::Result<CountingPad> {
            Ok(CountingPad::default())
        }
    }

    /// Creates [`FakePad`]s; fails while `fail` is set.
    #[derive(Debug, Default)]
    pub struct FakeBackend {
        pub created: usize,
        pub fail: bool,
    }

    impl Backend for FakeBackend {
        type Pad = FakePad;

        fn create(&mut self, id: &Announce, profile: &Profile) -> io::Result<FakePad> {
            if self.fail {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            self.created += 1;
            Ok(FakePad {
                name: name(id),
                profile: *profile,
                ..FakePad::default()
            })
        }
    }
}

#[cfg(test)]
mod tests;

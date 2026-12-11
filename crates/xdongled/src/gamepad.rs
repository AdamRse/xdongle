//! Virtual gamepad exposed through uinput, one per controller.
//!
//! Identity, mapping and axis ranges follow the kernel xpad driver and xone
//! (`driver/gamepad.c`: `gip_gamepad_init_input`, `gip_gamepad_op_input`),
//! so SDL and Steam see a regular Xbox One controller. Only the values that
//! changed are written: the repeated input reports cost nothing.

use std::io;

use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, EventType, InputEvent, InputId,
    KeyCode, UinputAbsSetup,
};
use xdongle_core::gip::report::button;
use xdongle_core::gip::{Announce, InputReport};

/// Where the events of a gamepad go.
pub trait Pad {
    /// Write `events` followed by a synchronisation report.
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

/// Creates the device of a controller.
pub trait Backend {
    /// Device type.
    type Pad: Pad;
    /// Create the device of the controller announced as `id`.
    fn create(&mut self, id: &Announce) -> io::Result<Self::Pad>;
}

/// The real backend: `/dev/uinput`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Uinput;

impl Backend for Uinput {
    type Pad = VirtualDevice;

    fn create(&mut self, id: &Announce) -> io::Result<VirtualDevice> {
        let mut keys = AttributeSet::<KeyCode>::new();
        for (_, key) in BUTTONS {
            keys.insert(key);
        }
        keys.insert(KeyCode::BTN_MODE);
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
        builder.build()
    }
}

impl Pad for VirtualDevice {
    fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        VirtualDevice::emit(self, events)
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

/// Number of axes in [`axes`].
const AXES: usize = 8;

/// Most events a report can produce.
const MAX_EVENTS: usize = BUTTONS.len() + AXES;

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

    /// The device.
    #[cfg(test)]
    pub fn pad(&self) -> &P {
        &self.pad
    }
}

/// Recording backend for the tests.
#[cfg(test)]
pub mod testing {
    use super::*;

    /// An event as `(type, code, value)`.
    pub type Ev = (u16, u16, i32);

    /// A device that records what it gets, one entry per `emit`.
    #[derive(Debug, Default)]
    pub struct FakePad {
        pub name: String,
        pub emitted: Vec<Vec<Ev>>,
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

        fn create(&mut self, _: &Announce) -> io::Result<CountingPad> {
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

        fn create(&mut self, id: &Announce) -> io::Result<FakePad> {
            if self.fail {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            self.created += 1;
            Ok(FakePad {
                name: name(id),
                emitted: Vec::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests;

use super::*;

/// ANNOUNCE of an Xbox One S controller (layout of xone `gip_pkt_announce`).
pub(crate) fn announce_bytes() -> Vec<u8> {
    let mut d = vec![0x7e, 0xed, 0x8a, 0x01, 0x02, 0x03, 0x00, 0x00];
    d.extend_from_slice(&0x045eu16.to_le_bytes());
    d.extend_from_slice(&0x02eau16.to_le_bytes());
    for v in [5u16, 17, 3202, 0, 1, 0, 1, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d
}

/// IDENTIFY descriptor with the given classes and interfaces.
pub(crate) fn identify_bytes(classes: &[&str], interfaces: &[[u8; 16]]) -> Vec<u8> {
    let mut body = vec![0u8; 16]; // offsets, patched below
    let classes_at = body.len();
    body.push(classes.len() as u8);
    for c in classes {
        body.extend_from_slice(&(c.len() as u16).to_le_bytes());
        body.extend_from_slice(c.as_bytes());
    }
    let interfaces_at = body.len();
    body.push(interfaces.len() as u8);
    for g in interfaces {
        body.extend_from_slice(g);
    }
    body[10..12].copy_from_slice(&(classes_at as u16).to_le_bytes());
    body[12..14].copy_from_slice(&(interfaces_at as u16).to_le_bytes());
    let mut d = vec![0xaa; 16];
    d.extend_from_slice(&body);
    d
}

#[test]
fn announce() {
    let a = Announce::parse(&announce_bytes()).unwrap();
    assert_eq!(a.address, [0x7e, 0xed, 0x8a, 0x01, 0x02, 0x03]);
    assert_eq!((a.vendor_id, a.product_id), (0x045e, 0x02ea));
    assert_eq!(a.firmware, [5, 17, 3202, 0]);
    assert_eq!(a.hardware, [1, 0, 1, 0]);
    assert_eq!(a.model(), "Xbox One S Controller");
    assert!(Announce::parse(&announce_bytes()[..27]).is_none());
}

#[test]
fn status() {
    let s = Status::parse(&[0x86, 0, 0, 0]).unwrap();
    assert!(s.connected);
    assert_eq!(
        s.battery,
        Battery {
            kind: BatteryKind::Standard,
            level: 2
        }
    );
    assert_eq!(s.battery.to_string(), "batteries high");
    assert!(!Status::parse(&[0x06, 0, 0, 0]).unwrap().connected);
    assert!(Status::parse(&[0x86, 0, 0]).is_none());
}

#[test]
fn guide() {
    assert_eq!(parse_guide(&[1, 0x5b]), Some(true));
    assert_eq!(parse_guide(&[0, 0x5b]), Some(false));
    assert_eq!(parse_guide(&[1, 0x5c]), None);
    assert_eq!(parse_guide(&[1, 0x5b, 0]), None);
}

#[test]
fn input() {
    let mut d = vec![0u8; 18];
    d[0..2].copy_from_slice(&(button::A | button::LB).to_le_bytes());
    d[2..4].copy_from_slice(&1023u16.to_le_bytes());
    d[6..8].copy_from_slice(&(-32768i16).to_le_bytes());
    d[12..14].copy_from_slice(&32767i16.to_le_bytes());
    let r = InputReport::parse(&d).unwrap();
    assert_eq!(r.buttons, button::A | button::LB);
    assert_eq!((r.left_trigger, r.right_trigger), (1023, 0));
    assert_eq!((r.left_x, r.right_y), (-32768, 32767));
    assert_eq!(Buttons(r.buttons).to_string(), "A+LB");
    assert_eq!(Buttons(0).to_string(), "none");
    assert!(InputReport::parse(&d[..13]).is_none());
}

#[test]
fn identify() {
    let d = identify_bytes(&["Windows.Xbox.Input.Gamepad"], &[GUID_SHARE, [7; 16]]);
    let id = Identify::parse(&d).unwrap();
    let classes: Vec<_> = id.classes().collect();
    assert_eq!(classes, [b"Windows.Xbox.Input.Gamepad".as_slice()]);
    assert_eq!(id.interfaces().count(), 2);
    assert!(id.has_interface(&GUID_SHARE));
    assert!(!id.has_interface(&GUID_DLI));
    // Truncated: the interface list goes out of bounds.
    assert!(Identify::parse(&d[..d.len() - 1]).is_none());
    assert!(Identify::parse(&d[..31]).is_none());
    // No class: rejected (xone).
    assert!(Identify::parse(&identify_bytes(&[], &[])).is_none());
}

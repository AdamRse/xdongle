use super::*;
use crate::usb::mock::{MockTransport, Op};

fn no_sleep(_: Duration) {}

fn mt() -> (Arc<MockTransport>, Mt76<Arc<MockTransport>>) {
    let m = Arc::new(MockTransport::new());
    let mut mt = Mt76::new(Arc::clone(&m));
    mt.set_sleep(no_sleep);
    (m, mt)
}

#[test]
fn register_access_uses_cfg_or_multi_requests() {
    let (m, mt) = mt();
    m.push_control_in(Ok(vec![0x78, 0x56, 0x34, 0x12]));
    assert_eq!(mt.read_reg(regs::FCE_DMA_ADDR | CFG).unwrap(), 0x1234_5678);
    mt.write_reg(regs::MAC_SYS_CTRL, 0x0c).unwrap();
    mt.write_reg(regs::USB_U3DMA_CFG | CFG, 1).unwrap();
    mt.read_reg(0x0001_0148).unwrap();
    assert_eq!(
        m.take_ops(),
        [
            Op::ControlIn {
                request: 0x47,
                value: 0,
                index: 0x0230,
                len: 4
            },
            Op::ControlOut {
                request: 0x06,
                value: 0,
                index: 0x1004,
                data: vec![0x0c, 0, 0, 0]
            },
            Op::ControlOut {
                request: 0x46,
                value: 0,
                index: 0x9018,
                data: vec![1, 0, 0, 0]
            },
            Op::ControlIn {
                request: 0x07,
                value: 0x0001,
                index: 0x0148,
                len: 4
            },
        ]
    );
}

#[test]
fn short_read_is_an_error() {
    let (m, mt) = mt();
    m.push_control_in(Ok(vec![1, 2]));
    assert_eq!(
        mt.read_reg(regs::MAC_SYS_CTRL),
        Err(Mt76Error::ShortRead {
            addr: 0x1004,
            got: 2
        })
    );
}

#[test]
fn poll_gives_up_after_retries() {
    let (m, mt) = mt();
    m.push_control_in(Ok(vec![0, 0, 0, 0]));
    m.push_control_in(Ok(vec![1, 0, 0, 0]));
    assert!(mt.poll(regs::FCE_DMA_ADDR | CFG, 1, 1).unwrap());
    assert_eq!(m.take_ops().len(), 2);
    assert!(!mt.poll(regs::FCE_DMA_ADDR | CFG, 1, 1).unwrap());
    assert_eq!(m.take_ops().len(), POLL_RETRIES);
}

#[test]
fn efuse_read_kicks_then_reads_block() {
    let (m, mt) = mt();
    // EFUSE_CTRL initial value with stale AIN/MODE bits.
    m.push_control_in(Ok(0x03ff_00c0u32.to_le_bytes().to_vec()));
    // Poll: KICK cleared.
    m.push_control_in(Ok(vec![0, 0, 0, 0]));
    m.push_control_in(Ok(vec![0x00, 0x00, 0x62, 0x45]));
    m.push_control_in(Ok(vec![0xb4, 0xf2, 0x8d, 0xfc]));
    let mut mac = [0u8; 6];
    mt.read_efuse(regs::efuse::MAC_ADDR, &mut mac).unwrap();
    assert_eq!(mac, [0x00, 0x00, 0x62, 0x45, 0xb4, 0xf2]);
    let ops = m.take_ops();
    assert_eq!(
        ops[1],
        Op::ControlOut {
            request: 0x06,
            value: 0,
            index: 0x0024,
            data: regs::EFUSE_CTRL_KICK.to_le_bytes().to_vec()
        }
    );
    // Data registers at EFUSE_DATA_BASE + (0x04 & 0x0c) = 0x2c, then 0x30.
    assert!(matches!(ops[3], Op::ControlIn { index: 0x002c, .. }));
    assert!(matches!(ops[4], Op::ControlIn { index: 0x0030, .. }));

    // Block address goes to AIN.
    m.push_control_in(Ok(vec![0; 4]));
    let mut trim = [0u8; 4];
    mt.read_efuse(regs::efuse::XTAL_TRIM_2, &mut trim).unwrap();
    let ops = m.take_ops();
    assert_eq!(
        ops[1],
        Op::ControlOut {
            request: 0x06,
            value: 0,
            index: 0x0024,
            data: (regs::EFUSE_CTRL_KICK | (0x90 << 16))
                .to_le_bytes()
                .to_vec()
        }
    );
    assert!(matches!(ops[3], Op::ControlIn { index: 0x0034, .. }));
}

#[test]
fn efuse_timeout_and_bad_length() {
    let (m, mt) = mt();
    m.set_control_in_handler(Box::new(|_, _, _| {
        Some(Ok(regs::EFUSE_CTRL_KICK.to_le_bytes().to_vec()))
    }));
    let mut b = [0u8; 4];
    assert_eq!(
        mt.read_efuse(0, &mut b),
        Err(Mt76Error::Timeout("EFUSE read"))
    );
    let mut big = [0u8; 17];
    assert!(matches!(
        mt.read_efuse(0, &mut big),
        Err(Mt76Error::InvalidArgument(_))
    ));
}

use super::*;
use crate::gip::report::tests::{announce_bytes, identify_bytes};

/// Packet bytes (header + data), using the encoder.
fn pkt(command: u8, options: u8, sequence: u8, offset: u32, data: &[u8]) -> Vec<u8> {
    let h = Header {
        command,
        options,
        sequence,
        length: data.len() as u32,
        chunk_offset: offset,
    };
    let mut b = [0u8; crate::gip::header::MAX_HEADER_LEN];
    let n = crate::gip::header::encode(&h, &mut b);
    let mut v = b[..n].to_vec();
    v.extend_from_slice(data);
    v
}

/// Owned copy of a notice, for comparisons.
#[derive(Debug, PartialEq)]
enum Got {
    Send(Vec<u8>),
    Announce(u16),
    Identify(usize),
    Status(bool),
    Guide(bool),
    Input(u16),
    Other(u8),
}

fn run(r: &mut Receiver, frame: &[u8]) -> (Result<usize, ReceiveError>, Vec<Got>) {
    let mut got = Vec::new();
    let res = r.process(frame, &mut |n| {
        got.push(match n {
            Notice::Send(p) => Got::Send(p.as_bytes().to_vec()),
            Notice::Announce(a) => Got::Announce(a.product_id),
            Notice::Identify(d) => Got::Identify(d.len()),
            Notice::Status(s) => Got::Status(s.connected),
            Notice::Guide(g) => Got::Guide(g),
            Notice::Input { report, .. } => Got::Input(report.buttons),
            Notice::Firmware(_) => Got::Other(cmd::FIRMWARE),
            Notice::Other { header, .. } => Got::Other(header.command),
        });
    });
    (res, got)
}

const INT: u8 = opt::INTERNAL;

#[test]
fn announce_is_acknowledged_then_decoded() {
    let mut r = Receiver::new();
    let frame = pkt(cmd::ANNOUNCE, INT | opt::ACK, 0x31, 0, &announce_bytes());
    let (res, got) = run(&mut r, &frame);
    assert_eq!(res, Ok(1));
    assert_eq!(
        got,
        [
            Got::Send(vec![
                0x01, 0x20, 0x31, 0x09, 0x00, 0x02, 0x20, 28, 0, 0, 0, 0, 0
            ]),
            Got::Announce(0x02ea)
        ]
    );
}

#[test]
fn several_packets_per_frame() {
    let mut r = Receiver::new();
    let mut frame = pkt(cmd::STATUS, INT, 1, 0, &[0x86, 0, 0, 0]);
    frame.extend(pkt(cmd::VIRTUAL_KEY, INT, 2, 0, &[1, 0x5b]));
    frame.extend(pkt(
        cmd::INPUT,
        0,
        3,
        0,
        &[0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ));
    frame.extend(pkt(cmd::FIRMWARE, 0, 4, 0, &[0; 4]));
    let (res, got) = run(&mut r, &frame);
    assert_eq!(res, Ok(4));
    assert_eq!(
        got,
        [
            Got::Status(true),
            Got::Guide(true),
            Got::Input(0x10),
            Got::Other(cmd::FIRMWARE)
        ]
    );
}

#[test]
fn malformed_packet_stops_the_frame() {
    let mut r = Receiver::new();
    let mut frame = pkt(cmd::INPUT, 0, 3, 0, &[0; 4]);
    frame.extend(pkt(cmd::STATUS, INT, 1, 0, &[0x86, 0, 0, 0]));
    let (res, got) = run(&mut r, &frame);
    assert_eq!(
        res,
        Err(ReceiveError::Malformed {
            command: cmd::INPUT,
            len: 4
        })
    );
    assert!(got.is_empty());
}

#[test]
fn chunked_identify() {
    let mut r = Receiver::new();
    let desc = identify_bytes(&["Windows.Xbox.Input.Gamepad"], &[[1; 16], [2; 16]]);
    let total = desc.len() as u32;
    assert!(total > 58);
    let first = INT | opt::ACK | opt::CHUNK_START | opt::CHUNK;
    let (res, got) = run(&mut r, &pkt(cmd::IDENTIFY, first, 5, total, &desc[..58]));
    assert_eq!(res, Ok(1));
    // ACK asked: 58 received, rest remaining.
    let rem = (total - 58) as u8;
    assert_eq!(
        got,
        [Got::Send(vec![
            0x01,
            0x20,
            5,
            9,
            0,
            cmd::IDENTIFY,
            0x20,
            58,
            0,
            0,
            0,
            rem,
            0
        ])]
    );
    // Last chunk: acknowledged even without the flag.
    let (_, got) = run(
        &mut r,
        &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 5, 58, &desc[58..]),
    );
    assert_eq!(
        got,
        [Got::Send(vec![
            0x01,
            0x20,
            5,
            9,
            0,
            cmd::IDENTIFY,
            0x20,
            total as u8,
            0,
            0,
            0,
            0,
            0
        ])]
    );
    // Empty chunk: dispatch.
    let (_, got) = run(&mut r, &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 5, total, &[]));
    assert_eq!(got, [Got::Identify(desc.len())]);
    // Spurious completion afterwards: ignored.
    let (res, got) = run(&mut r, &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 5, total, &[]));
    assert_eq!((res, got), (Ok(1), vec![]));
}

#[test]
fn chunk_errors() {
    let mut r = Receiver::new();
    let (res, _) = run(
        &mut r,
        &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 5, 10, &[1, 2]),
    );
    assert_eq!(res, Err(ReceiveError::UnexpectedChunk(cmd::IDENTIFY)));
    let start = INT | opt::CHUNK_START | opt::CHUNK;
    run(&mut r, &pkt(cmd::IDENTIFY, start, 5, 100, &[0; 50]))
        .0
        .unwrap();
    let (res, _) = run(&mut r, &pkt(cmd::STATUS, INT | opt::CHUNK, 6, 50, &[0; 4]));
    assert!(matches!(res, Err(ReceiveError::ChunkCommand { .. })));
    let (res, _) = run(
        &mut r,
        &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 7, 90, &[0; 20]),
    );
    assert_eq!(
        res,
        Err(ReceiveError::ChunkBounds {
            end: 110,
            total: 100
        })
    );
    // A reset forgets the packet in progress.
    r.reset();
    let (res, _) = run(
        &mut r,
        &pkt(cmd::IDENTIFY, INT | opt::CHUNK, 7, 50, &[0; 2]),
    );
    assert_eq!(res, Err(ReceiveError::UnexpectedChunk(cmd::IDENTIFY)));
}

#[test]
fn accessories_are_acknowledged_and_ignored() {
    let mut r = Receiver::new();
    let frame = pkt(cmd::ANNOUNCE, INT | opt::ACK | 1, 9, 0, &announce_bytes());
    let (res, got) = run(&mut r, &frame);
    assert_eq!(res, Ok(1));
    assert!(matches!(&got[0], Got::Send(b) if b[1] == 0x21));
    assert_eq!(got[1], Got::Other(cmd::ANNOUNCE));
}

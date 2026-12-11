use super::*;
use crate::gip::{OutPacket, Sequence, cmd, opt, power};

#[test]
fn varint_round_trip() {
    for v in [0u32, 1, 0x7f, 0x80, 0x3fff, 0x4000, 0xffff, 0x0fff_ffff] {
        let mut b = [0u8; 4];
        let n = encode_varint(v, &mut b);
        assert_eq!(decode_varint(&b[..n]), Ok((v, n)), "{v:#x}");
    }
    assert_eq!(decode_varint(&[0x80, 0x01]), Ok((0x80, 2)));
    assert_eq!(decode_varint(&[0x80]), Err(HeaderError::Truncated));
    assert_eq!(
        decode_varint(&[0x80, 0x80, 0x80, 0x80, 0x01]),
        Err(HeaderError::VarintTooLong)
    );
}

#[test]
fn decodes_simple_header() {
    // INPUT, client 0, sequence 0x12, 14 bytes.
    let (h, n) = decode(&[0x20, 0x00, 0x12, 0x0e]).unwrap();
    assert_eq!(n, 4);
    assert_eq!(
        h,
        Header {
            command: cmd::INPUT,
            options: 0,
            sequence: 0x12,
            length: 14,
            chunk_offset: 0
        }
    );
    assert_eq!(decode(&[0x20, 0x00]), Err(HeaderError::Truncated));
}

#[test]
fn decodes_padded_length() {
    // Odd header padded by the sender: 0x89 0x00 = 9.
    let (h, n) = decode(&[0x01, 0x20, 0x05, 0x89, 0x00]).unwrap();
    assert_eq!((h.length, n), (9, 5));
}

#[test]
fn decodes_chunk_offset() {
    // IDENTIFY chunk start: total 0x123 bytes, 0x3a in this chunk.
    let opts = opt::INTERNAL | opt::ACK | opt::CHUNK_START | opt::CHUNK;
    let (h, n) = decode(&[0x04, opts, 0x02, 0x3a, 0xa3, 0x02]).unwrap();
    assert_eq!((h.length, h.chunk_offset, n), (0x3a, 0x123, 6));
    assert!(h.has(opt::CHUNK_START) && h.has(opt::ACK));
    // CHUNK_START alone carries no offset.
    let (h, n) = decode(&[0x04, opt::CHUNK_START, 0x02, 0x3a, 0xa3]).unwrap();
    assert_eq!((h.chunk_offset, n), (0, 4));
}

#[test]
fn encodes_even_headers() {
    let mut b = [0u8; MAX_HEADER_LEN];
    let h = Header {
        command: cmd::ACK,
        options: opt::INTERNAL,
        sequence: 3,
        length: 9,
        chunk_offset: 0,
    };
    assert_eq!(encode(&h, &mut b), 4);
    assert_eq!(b[..4], [0x01, 0x20, 0x03, 0x09]);
    // 2-byte length: 5 bytes, padded to 6.
    let h = Header { length: 0x80, ..h };
    assert_eq!(encode(&h, &mut b), 6);
    assert_eq!(b[..6], [0x01, 0x20, 0x03, 0x80, 0x81, 0x00]);
    assert_eq!(decode(&b[..6]).unwrap(), (h, 6));
}

#[test]
fn iterates_packets() {
    let frame = [
        0x03, 0x20, 0x01, 0x04, 0x8f, 0x00, 0x00, 0x00, // STATUS
        0x20, 0x00, 0x02, 0x02, 0x10, 0x00, // INPUT (short)
        0x00, 0x00, // ignored remainder
    ];
    let got: Vec<_> = Packets::new(&frame).collect();
    assert_eq!(got.len(), 2);
    let (h, d) = got[0].unwrap();
    assert_eq!((h.command, d), (cmd::STATUS, &frame[4..8]));
    let (h, d) = got[1].unwrap();
    assert_eq!((h.command, d), (cmd::INPUT, &frame[12..14]));
}

#[test]
fn stops_at_bad_packet() {
    let frame = [0x20, 0x00, 0x01, 0x0e, 0x00, 0x00, 0x20, 0x00, 0x02, 0x00];
    let mut it = Packets::new(&frame);
    assert_eq!(
        it.next(),
        Some(Err(HeaderError::TooLong {
            length: 14,
            available: 6
        }))
    );
    assert_eq!(it.next(), None);
}

#[test]
fn sequence_skips_zero() {
    let mut s = Sequence::new();
    assert_eq!(s.take(), 1);
    for _ in 2..=255 {
        s.take();
    }
    assert_eq!(s.take(), 1);
}

#[test]
fn builds_host_packets() {
    let rx = Header {
        command: cmd::ANNOUNCE,
        options: opt::INTERNAL | opt::ACK,
        sequence: 0x42,
        length: 28,
        chunk_offset: 0,
    };
    assert_eq!(
        OutPacket::ack(&rx, 28, 0).as_bytes(),
        [
            0x01, 0x20, 0x42, 0x09, 0x00, 0x02, 0x20, 0x1c, 0x00, 0x00, 0x00, 0x00, 0x00
        ]
    );
    assert_eq!(
        OutPacket::identify(0, 7).as_bytes(),
        [0x04, 0x20, 0x07, 0x00]
    );
    assert_eq!(
        OutPacket::power(0, 8, power::OFF).as_bytes(),
        [0x05, 0x20, 0x08, 0x01, 0x04]
    );
    assert_eq!(
        OutPacket::led_on(0, 9).as_bytes(),
        [0x0a, 0x20, 0x09, 0x03, 0x00, 0x01, 0x14]
    );
    assert_eq!(
        OutPacket::rumble_init(0, 10).as_bytes(),
        [
            0x09, 0x00, 0x0a, 0x09, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00, 0xeb
        ]
    );
    assert!(OutPacket::new(cmd::RUMBLE, 0, 1, &[0; 59]).is_none());
    let p = OutPacket::new(cmd::RUMBLE, 0, 1, &[0; 58]).unwrap();
    assert_eq!(p.as_bytes().len(), 62);
}

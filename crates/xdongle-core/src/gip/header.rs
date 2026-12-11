//! GIP packet header: decoding, encoding and iteration over the packets of a
//! data frame.
//!
//! Port of xone `gip_decode_header`, `gip_encode_header` and
//! `gip_process_buffer` (`bus/protocol.c`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>. See `.docs/PROTOCOL.md` §5.

use super::opt;

/// Fixed part of a header: command, options, sequence.
pub const MIN_HEADER_LEN: usize = 3;
/// Longest varint accepted (xone reads at most 4 bytes).
const MAX_VARINT_LEN: usize = 4;
/// Longest encoded header: 3 + two varints + even padding.
pub const MAX_HEADER_LEN: usize = MIN_HEADER_LEN + 2 * MAX_VARINT_LEN + 1;

/// Decoded GIP header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Header {
    /// Command id.
    pub command: u8,
    /// Options: client id in the low nibble, flags in [`opt`].
    pub options: u8,
    /// Sequence number (1..255, 0 never sent).
    pub sequence: u8,
    /// Length of the data following the header.
    pub length: u32,
    /// Chunked packets only: offset of this chunk, or total length on the
    /// first chunk.
    pub chunk_offset: u32,
}

impl Header {
    /// Client id (0 = the controller itself, > 0 = accessory).
    pub fn client_id(&self) -> u8 {
        self.options & opt::CLIENT_ID
    }

    /// Whether `flag` (one of [`opt`]) is set.
    pub fn has(&self, flag: u8) -> bool {
        self.options & flag != 0
    }
}

/// Header decoding failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HeaderError {
    /// Fewer bytes than the header announces.
    #[error("truncated GIP header")]
    Truncated,
    /// Varint longer than 4 bytes.
    #[error("GIP varint too long")]
    VarintTooLong,
    /// Packet data longer than the rest of the frame.
    #[error("GIP packet longer than its frame ({length} > {available})")]
    TooLong {
        /// Announced data length.
        length: u32,
        /// Bytes left after the header.
        available: usize,
    },
}

/// Decode a varint (LEB128, ≤ 4 bytes). Returns the value and its length.
fn decode_varint(data: &[u8]) -> Result<(u32, usize), HeaderError> {
    let mut value = 0u32;
    for (i, &b) in data.iter().take(MAX_VARINT_LEN).enumerate() {
        value |= u32::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Ok((value, i + 1));
        }
    }
    if data.len() >= MAX_VARINT_LEN {
        Err(HeaderError::VarintTooLong)
    } else {
        Err(HeaderError::Truncated)
    }
}

/// Encode a varint into `out`. Returns its length (at least 1).
fn encode_varint(mut value: u32, out: &mut [u8]) -> usize {
    let mut i = 0;
    loop {
        let more = value > 0x7f;
        out[i] = (value & 0x7f) as u8 | if more { 0x80 } else { 0 };
        value >>= 7;
        i += 1;
        if !more {
            return i;
        }
    }
}

/// Decode the header at the start of `data`. Returns it with its length.
/// The data length is not checked here (see [`Packets`]).
pub fn decode(data: &[u8]) -> Result<(Header, usize), HeaderError> {
    let [command, options, sequence, rest @ ..] = data else {
        return Err(HeaderError::Truncated);
    };
    let (length, n) = decode_varint(rest)?;
    let mut h = Header {
        command: *command,
        options: *options,
        sequence: *sequence,
        length,
        chunk_offset: 0,
    };
    let mut len = MIN_HEADER_LEN + n;
    // Only CHUNK carries an offset (CHUNK_START alone does not).
    if h.has(opt::CHUNK) {
        let (offset, m) = decode_varint(&data[len..])?;
        h.chunk_offset = offset;
        len += m;
    }
    Ok((h, len))
}

/// Encode `h` into `out` (at least [`MAX_HEADER_LEN`] bytes). Returns the
/// header length, always even: when odd, the last length byte gets its
/// continuation bit and a zero byte follows (xone).
pub fn encode(h: &Header, out: &mut [u8]) -> usize {
    out[0] = h.command;
    out[1] = h.options;
    out[2] = h.sequence;
    let mut len = MIN_HEADER_LEN + encode_varint(h.length, &mut out[MIN_HEADER_LEN..]);
    if len % 2 == 1 {
        out[len - 1] |= 0x80;
        out[len] = 0;
        len += 1;
    }
    if h.has(opt::CHUNK) {
        len += encode_varint(h.chunk_offset, &mut out[len..]);
    }
    len
}

/// Iterator over the GIP packets of a data frame body: each item is a
/// header and its data. Stops after the first error (no resync, as xone).
/// A remainder of 3 bytes or less is ignored (xone).
#[derive(Debug, Clone)]
pub struct Packets<'a> {
    rest: &'a [u8],
}

impl<'a> Packets<'a> {
    /// Iterate over the packets of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { rest: data }
    }
}

impl<'a> Iterator for Packets<'a> {
    type Item = Result<(Header, &'a [u8]), HeaderError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.len() <= MIN_HEADER_LEN {
            return None;
        }
        let item = decode(self.rest).and_then(|(h, len)| {
            let available = self.rest.len() - len;
            let n = usize::try_from(h.length)
                .ok()
                .filter(|&n| n <= available)
                .ok_or(HeaderError::TooLong {
                    length: h.length,
                    available,
                })?;
            let data = &self.rest[len..len + n];
            self.rest = &self.rest[len + n..];
            Ok((h, data))
        });
        if item.is_err() {
            self.rest = &[];
        }
        Some(item)
    }
}

#[cfg(test)]
mod tests;

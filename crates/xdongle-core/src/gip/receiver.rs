//! Reception of the GIP packets of one client: chunk reassembly,
//! acknowledgments, decoding.
//!
//! Port of xone `gip_process_buffer`, `gip_process_pkt`,
//! `gip_process_pkt_chunked`, `gip_init_chunk_buffer` and
//! `gip_dispatch_pkt` (`bus/protocol.c`), GPL-2.0-or-later,
//! <https://github.com/dlundqvist/xone>. See `.docs/PROTOCOL.md` §5.
//!
//! Runs in the WLAN reader thread. The chunk buffer is allocated once per
//! client (larger descriptors grow it once); input reports never allocate.

use super::header::{Header, HeaderError, Packets};
use super::report::{Announce, InputReport, Status, parse_guide};
use super::{OutPacket, cmd, opt};

/// Chunk buffer allocated up front (an IDENTIFY descriptor fits).
pub const CHUNK_PREALLOC: usize = 4096;
/// Largest chunked packet (xone `GIP_CHUNK_BUF_MAX_LENGTH`).
pub const CHUNK_MAX: u32 = 0xffff;

/// What a received packet means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice<'a> {
    /// Acknowledgment to send to the controller.
    Send(OutPacket),
    /// Device identity.
    Announce(Announce),
    /// Complete IDENTIFY descriptor.
    Identify(&'a [u8]),
    /// Status (battery, connection).
    Status(Status),
    /// Guide button pressed / released.
    Guide(bool),
    /// Gamepad state.
    Input {
        /// Common part.
        report: InputReport,
        /// Whole packet data (model-specific bytes: see
        /// [`Profile`](super::profile::Profile)).
        data: &'a [u8],
    },
    /// FIRMWARE packet (`0x0c`, Elite 2 paddles).
    Firmware(&'a [u8]),
    /// Packet not handled (or from an accessory).
    Other {
        /// Its header.
        header: Header,
        /// Its data.
        data: &'a [u8],
    },
}

/// Reception failures: the rest of the frame is dropped (xone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReceiveError {
    /// Bad header.
    #[error(transparent)]
    Header(#[from] HeaderError),
    /// Chunk without a chunked packet in progress.
    #[error("GIP chunk of command {0:#04x} without a start")]
    UnexpectedChunk(u8),
    /// Chunk of another command than the one in progress.
    #[error("GIP chunk of command {got:#04x} while {expected:#04x} in progress")]
    ChunkCommand {
        /// Command in progress.
        expected: u8,
        /// Command of the chunk.
        got: u8,
    },
    /// Chunk beyond the announced total, or total too large.
    #[error("GIP chunk out of bounds ({end} > {total})")]
    ChunkBounds {
        /// End of the chunk.
        end: u32,
        /// Announced total.
        total: u32,
    },
    /// Packet of a known command with a wrong length.
    #[error("malformed GIP packet {command:#04x} ({len} bytes)")]
    Malformed {
        /// Command.
        command: u8,
        /// Data length.
        len: usize,
    },
}

/// Chunked packet in progress.
#[derive(Debug, Clone, Copy)]
struct Chunked {
    command: u8,
    total: u32,
}

/// Reception state of one client.
#[derive(Debug)]
pub struct Receiver {
    chunk: Vec<u8>,
    chunked: Option<Chunked>,
}

impl Default for Receiver {
    fn default() -> Self {
        Self::new()
    }
}

impl Receiver {
    /// New state, chunk buffer allocated.
    pub fn new() -> Self {
        Self {
            chunk: Vec::with_capacity(CHUNK_PREALLOC),
            chunked: None,
        }
    }

    /// Forget any packet in progress (new association).
    pub fn reset(&mut self) {
        self.chunked = None;
    }

    /// Process the body of a data frame. `out` gets the notices in order.
    /// Returns the number of packets processed; on error, the packets
    /// before it were processed and the rest of the frame is dropped.
    pub fn process(
        &mut self,
        frame: &[u8],
        out: &mut impl FnMut(Notice<'_>),
    ) -> Result<usize, ReceiveError> {
        let mut count = 0;
        for item in Packets::new(frame) {
            let (header, data) = item?;
            self.packet(header, data, out)?;
            count += 1;
        }
        Ok(count)
    }

    /// xone `gip_process_pkt`.
    fn packet(
        &mut self,
        mut h: Header,
        data: &[u8],
        out: &mut impl FnMut(Notice<'_>),
    ) -> Result<(), ReceiveError> {
        if h.client_id() != 0 {
            // Accessories (headsets…) are not supported: acknowledge plain
            // packets so they do not retry, ignore the rest.
            if h.has(opt::ACK) && !h.has(opt::CHUNK) {
                out(Notice::Send(OutPacket::ack(&h, h.length, 0)));
            }
            out(Notice::Other { header: h, data });
            return Ok(());
        }
        if h.has(opt::CHUNK_START) {
            self.start_chunks(&h)?;
            // The start packet's offset field is the total: data goes at 0.
            h.chunk_offset = 0;
        }
        if h.has(opt::CHUNK) {
            return self.chunk(&h, data, out);
        }
        if h.has(opt::ACK) {
            out(Notice::Send(OutPacket::ack(&h, h.length, 0)));
        }
        dispatch(&h, data, out)
    }

    /// xone `gip_init_chunk_buffer`.
    fn start_chunks(&mut self, h: &Header) -> Result<(), ReceiveError> {
        if h.chunk_offset > CHUNK_MAX {
            return Err(ReceiveError::ChunkBounds {
                end: h.chunk_offset,
                total: CHUNK_MAX,
            });
        }
        if let Some(c) = self.chunked {
            log::debug!(
                "GIP chunked packet {:#04x} replaced by {:#04x}",
                c.command,
                h.command
            );
        }
        self.chunk.clear();
        // Bounded by CHUNK_MAX. Allocates only past CHUNK_PREALLOC.
        self.chunk.resize(h.chunk_offset as usize, 0);
        self.chunked = Some(Chunked {
            command: h.command,
            total: h.chunk_offset,
        });
        Ok(())
    }

    /// xone `gip_process_pkt_chunked`.
    fn chunk(
        &mut self,
        h: &Header,
        data: &[u8],
        out: &mut impl FnMut(Notice<'_>),
    ) -> Result<(), ReceiveError> {
        let Some(c) = self.chunked else {
            // Spurious completion: ignored (xone).
            if data.is_empty() {
                return Ok(());
            }
            return Err(ReceiveError::UnexpectedChunk(h.command));
        };
        if h.command != c.command {
            return Err(ReceiveError::ChunkCommand {
                expected: c.command,
                got: h.command,
            });
        }
        let end = h.chunk_offset.saturating_add(h.length);
        if end > c.total {
            return Err(ReceiveError::ChunkBounds {
                end,
                total: c.total,
            });
        }
        if data.is_empty() {
            // Completion marker: dispatch the whole packet.
            self.chunked = None;
            return dispatch(h, &self.chunk, out);
        }
        if h.has(opt::ACK) || end == c.total {
            out(Notice::Send(OutPacket::ack(h, end, c.total - end)));
        }
        // Bounded by total (≤ CHUNK_MAX), checked above.
        let at = h.chunk_offset as usize;
        self.chunk[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// xone `gip_dispatch_pkt` (the packets a gamepad uses).
fn dispatch(h: &Header, data: &[u8], out: &mut impl FnMut(Notice<'_>)) -> Result<(), ReceiveError> {
    let malformed = || ReceiveError::Malformed {
        command: h.command,
        len: data.len(),
    };
    let notice = match (h.has(opt::INTERNAL), h.command) {
        (true, cmd::ANNOUNCE) => Notice::Announce(Announce::parse(data).ok_or_else(malformed)?),
        (true, cmd::STATUS) => Notice::Status(Status::parse(data).ok_or_else(malformed)?),
        (true, cmd::IDENTIFY) => Notice::Identify(data),
        (true, cmd::VIRTUAL_KEY) => Notice::Guide(parse_guide(data).ok_or_else(malformed)?),
        (false, cmd::INPUT) => Notice::Input {
            report: InputReport::parse(data).ok_or_else(malformed)?,
            data,
        },
        (false, cmd::FIRMWARE) => Notice::Firmware(data),
        _ => Notice::Other { header: *h, data },
    };
    out(notice);
    Ok(())
}

#[cfg(test)]
mod tests;

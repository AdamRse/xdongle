//! In-memory [`UsbTransport`] for tests: records every outgoing operation and
//! replays scripted responses.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{BulkIn, UsbError, UsbTransport};

/// One operation issued by the code under test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Control IN request (`request`, `value`, `index`, requested length).
    ControlIn {
        /// `bRequest`.
        request: u8,
        /// `wValue`.
        value: u16,
        /// `wIndex`.
        index: u16,
        /// `wLength`.
        len: usize,
    },
    /// Control OUT request.
    ControlOut {
        /// `bRequest`.
        request: u8,
        /// `wValue`.
        value: u16,
        /// `wIndex`.
        index: u16,
        /// Data stage.
        data: Vec<u8>,
    },
    /// Bulk OUT message.
    BulkOut(Vec<u8>),
}

/// Computes the answer of a control IN request (`request`, `value`, `index`)
/// when no scripted answer is queued. `None` means "zeros".
pub type ControlInHandler =
    Box<dyn FnMut(u8, u16, u16) -> Option<Result<Vec<u8>, UsbError>> + Send>;
/// Observes control OUT requests (`request`, `value`, `index`, data), e.g. to
/// emulate registers.
pub type ControlOutHandler = Box<dyn FnMut(u8, u16, u16, &[u8]) + Send>;
/// Called for every successful bulk OUT message; may return a transfer to
/// queue on the event endpoint (e.g. an MCU command response).
pub type BulkOutHandler = Box<dyn FnMut(&[u8]) -> Option<Vec<u8>> + Send>;

#[derive(Default)]
struct State {
    ops: Vec<Op>,
    control_in: VecDeque<Result<Vec<u8>, UsbError>>,
    wlan_in: VecDeque<Result<Vec<u8>, UsbError>>,
    event_in: VecDeque<Result<Vec<u8>, UsbError>>,
    bulk_out_errors: VecDeque<UsbError>,
    control_in_handler: Option<ControlInHandler>,
    control_out_handler: Option<ControlOutHandler>,
    bulk_out_handler: Option<BulkOutHandler>,
}

/// Scriptable fake dongle.
///
/// - control IN answers are popped from a queue; when it is empty the
///   optional [`ControlInHandler`] answers, otherwise zeros;
/// - bulk IN answers are popped per endpoint ([`UsbError::Timeout`] when empty);
/// - the optional [`BulkOutHandler`] can react to bulk OUT messages;
/// - every request is recorded and can be inspected with [`MockTransport::ops`].
#[derive(Default)]
pub struct MockTransport {
    state: Mutex<State>,
}

impl std::fmt::Debug for MockTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockTransport").finish_non_exhaustive()
    }
}

impl MockTransport {
    /// New mock with no scripted responses.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panicking test thread must not hide the recorded operations.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue the answer of the next control IN request.
    pub fn push_control_in(&self, response: Result<Vec<u8>, UsbError>) {
        self.lock().control_in.push_back(response);
    }

    /// Queue a transfer on a bulk IN endpoint.
    pub fn push_bulk_in(&self, ep: BulkIn, response: Result<Vec<u8>, UsbError>) {
        let mut s = self.lock();
        match ep {
            BulkIn::Wlan => s.wlan_in.push_back(response),
            BulkIn::Event => s.event_in.push_back(response),
        }
    }

    /// Make the next bulk OUT fail with `err`.
    pub fn push_bulk_out_error(&self, err: UsbError) {
        self.lock().bulk_out_errors.push_back(err);
    }

    /// Answer control IN requests dynamically once the scripted queue is empty.
    pub fn set_control_in_handler(&self, handler: ControlInHandler) {
        self.lock().control_in_handler = Some(handler);
    }

    /// Observe control OUT requests.
    pub fn set_control_out_handler(&self, handler: ControlOutHandler) {
        self.lock().control_out_handler = Some(handler);
    }

    /// React to bulk OUT messages (queue event IN transfers).
    pub fn set_bulk_out_handler(&self, handler: BulkOutHandler) {
        self.lock().bulk_out_handler = Some(handler);
    }

    /// Recorded operations, in order.
    pub fn ops(&self) -> Vec<Op> {
        self.lock().ops.clone()
    }

    /// Return and clear the recorded operations.
    pub fn take_ops(&self) -> Vec<Op> {
        std::mem::take(&mut self.lock().ops)
    }
}

impl UsbTransport for MockTransport {
    fn control_in(
        &self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
    ) -> Result<usize, UsbError> {
        let mut s = self.lock();
        s.ops.push(Op::ControlIn {
            request,
            value,
            index,
            len: buf.len(),
        });
        let scripted = match s.control_in.pop_front() {
            Some(r) => Some(r),
            None => s
                .control_in_handler
                .as_mut()
                .and_then(|h| h(request, value, index)),
        };
        match scripted {
            None => {
                buf.fill(0);
                Ok(buf.len())
            }
            Some(Ok(data)) => {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                Ok(n)
            }
            Some(Err(e)) => Err(e),
        }
    }

    fn control_out(
        &self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), UsbError> {
        let mut s = self.lock();
        s.ops.push(Op::ControlOut {
            request,
            value,
            index,
            data: data.to_vec(),
        });
        if let Some(h) = s.control_out_handler.as_mut() {
            h(request, value, index, data);
        }
        Ok(())
    }

    fn bulk_out(&self, data: &[u8]) -> Result<(), UsbError> {
        let mut s = self.lock();
        s.ops.push(Op::BulkOut(data.to_vec()));
        if let Some(e) = s.bulk_out_errors.pop_front() {
            return Err(e);
        }
        if let Some(resp) = s.bulk_out_handler.as_mut().and_then(|h| h(data)) {
            s.event_in.push_back(Ok(resp));
        }
        Ok(())
    }

    fn bulk_in(&self, ep: BulkIn, buf: &mut [u8], _timeout: Duration) -> Result<usize, UsbError> {
        if buf.len() < ep.transfer_len() {
            return Err(UsbError::BufferTooSmall {
                needed: ep.transfer_len(),
                got: buf.len(),
            });
        }
        let mut s = self.lock();
        let queue = match ep {
            BulkIn::Wlan => &mut s.wlan_in,
            BulkIn::Event => &mut s.event_in,
        };
        match queue.pop_front() {
            None => Err(UsbError::Timeout),
            Some(Ok(data)) => {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                Ok(n)
            }
            Some(Err(e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const T: Duration = Duration::from_millis(1);

    #[test]
    fn records_operations_in_order() {
        let m = MockTransport::new();
        m.control_out(0x46, 0x0000, 0x0230, &[1, 2, 3, 4]).unwrap();
        m.bulk_out(&[9, 9]).unwrap();
        let mut b = [0xffu8; 4];
        assert_eq!(m.control_in(0x47, 0, 0x0230, &mut b).unwrap(), 4);
        assert_eq!(b, [0; 4]);
        assert_eq!(
            m.take_ops(),
            [
                Op::ControlOut {
                    request: 0x46,
                    value: 0,
                    index: 0x0230,
                    data: vec![1, 2, 3, 4]
                },
                Op::BulkOut(vec![9, 9]),
                Op::ControlIn {
                    request: 0x47,
                    value: 0,
                    index: 0x0230,
                    len: 4
                },
            ]
        );
        assert!(m.ops().is_empty());
    }

    #[test]
    fn replays_scripted_responses() {
        let m = MockTransport::new();
        m.push_control_in(Ok(vec![0x78, 0x56, 0x34, 0x12]));
        m.push_control_in(Err(UsbError::Stall));
        let mut b = [0u8; 4];
        m.control_in(0x07, 0, 0, &mut b).unwrap();
        assert_eq!(u32::from_le_bytes(b), 0x1234_5678);
        assert_eq!(m.control_in(0x07, 0, 0, &mut b), Err(UsbError::Stall));

        m.push_bulk_in(BulkIn::Event, Ok(vec![1, 2, 3]));
        m.push_bulk_in(BulkIn::Wlan, Err(UsbError::Disconnected));
        let mut buf = vec![0u8; BulkIn::Wlan.transfer_len()];
        assert_eq!(m.bulk_in(BulkIn::Event, &mut buf, T), Ok(3));
        assert_eq!(&buf[..3], &[1, 2, 3]);
        assert_eq!(
            m.bulk_in(BulkIn::Event, &mut buf, T),
            Err(UsbError::Timeout)
        );
        assert_eq!(
            m.bulk_in(BulkIn::Wlan, &mut buf, T),
            Err(UsbError::Disconnected)
        );

        m.push_bulk_out_error(UsbError::Disconnected);
        assert_eq!(m.bulk_out(&[0]), Err(UsbError::Disconnected));
        assert_eq!(m.bulk_out(&[0]), Ok(()));
    }

    #[test]
    fn handlers_answer_when_queue_is_empty() {
        let m = MockTransport::new();
        m.set_control_in_handler(Box::new(|req, _, index| {
            (req == 0x47 && index == 0x0230).then(|| Ok(vec![1, 0, 0, 0]))
        }));
        m.set_bulk_out_handler(Box::new(|data| Some(data.to_vec())));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);
        m.set_control_out_handler(Box::new(move |req, _, _, data| {
            seen2.lock().unwrap().push((req, data.to_vec()));
        }));
        m.control_out(0x46, 0, 0x0230, &[1, 0, 0, 0]).unwrap();
        assert_eq!(*seen.lock().unwrap(), [(0x46, vec![1, 0, 0, 0])]);
        m.push_control_in(Ok(vec![7, 0, 0, 0]));
        let mut b = [0u8; 4];
        m.control_in(0x47, 0, 0x0230, &mut b).unwrap();
        assert_eq!(b, [7, 0, 0, 0]);
        m.control_in(0x47, 0, 0x0230, &mut b).unwrap();
        assert_eq!(b, [1, 0, 0, 0]);
        m.control_in(0x07, 0, 0x1004, &mut b).unwrap();
        assert_eq!(b, [0; 4]);

        m.bulk_out(&[5, 6]).unwrap();
        let mut buf = vec![0u8; BulkIn::Event.transfer_len()];
        assert_eq!(m.bulk_in(BulkIn::Event, &mut buf, T), Ok(2));
        assert_eq!(&buf[..2], &[5, 6]);
    }

    #[test]
    fn rejects_small_in_buffer() {
        let m = MockTransport::new();
        let mut b = [0u8; 64];
        assert!(matches!(
            m.bulk_in(BulkIn::Event, &mut b, T),
            Err(UsbError::BufferTooSmall { .. })
        ));
    }

    #[test]
    fn usable_through_arc_dyn() {
        let m = Arc::new(MockTransport::new());
        let t: Arc<dyn UsbTransport> = m.clone();
        t.bulk_out(&[1]).unwrap();
        assert_eq!(m.ops(), [Op::BulkOut(vec![1])]);
    }
}

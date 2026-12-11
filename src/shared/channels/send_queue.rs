use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::shared::error::AsyncChannelError;

/// Creates the queue of payloads waiting to be sent on a channel, limited to `max_bytes` in total.
///
/// A payload counts in the total until it is dropped, after being written to the connection.
pub(crate) fn send_queue(max_bytes: usize) -> (SendQueueSender, SendQueueReceiver) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let sender = SendQueueSender {
        sender,
        queued_bytes: Arc::new(AtomicUsize::new(0)),
        max_bytes,
    };
    (sender, receiver)
}

pub(crate) type SendQueueReceiver = mpsc::UnboundedReceiver<Bytes>;

#[derive(Debug)]
pub(crate) struct SendQueueSender {
    sender: mpsc::UnboundedSender<Bytes>,
    queued_bytes: Arc<AtomicUsize>,
    max_bytes: usize,
}

impl SendQueueSender {
    /// Fails with [`AsyncChannelError::FullQueue`] if the payload would go over the limit.
    pub(crate) fn try_send(&self, payload: Bytes) -> Result<(), AsyncChannelError> {
        let len = payload.len();
        let mut queued = self.queued_bytes.load(Ordering::Relaxed);
        loop {
            let total = match queued.checked_add(len) {
                Some(total) if total <= self.max_bytes => total,
                _ => return Err(AsyncChannelError::FullQueue),
            };
            match self.queued_bytes.compare_exchange_weak(
                queued,
                total,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(current) => queued = current,
            }
        }
        let payload = Bytes::from_owner(CountedPayload {
            payload,
            queued_bytes: self.queued_bytes.clone(),
        });
        self.sender
            .send(payload)
            .map_err(|_| AsyncChannelError::InternalChannelClosed)
    }
}

/// Removes its bytes from the queue's total when dropped.
struct CountedPayload {
    payload: Bytes,
    queued_bytes: Arc<AtomicUsize>,
}

impl AsRef<[u8]> for CountedPayload {
    fn as_ref(&self) -> &[u8] {
        &self.payload
    }
}

impl Drop for CountedPayload {
    fn drop(&mut self) {
        self.queued_bytes
            .fetch_sub(self.payload.len(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queued_bytes(sender: &SendQueueSender) -> usize {
        sender.queued_bytes.load(Ordering::Relaxed)
    }

    #[test]
    fn refuses_payloads_over_the_limit() {
        let (sender, _receiver) = send_queue(10);
        sender.try_send(Bytes::from_static(&[0; 4])).unwrap();
        sender.try_send(Bytes::from_static(&[0; 6])).unwrap();
        assert!(matches!(
            sender.try_send(Bytes::from_static(&[0; 1])),
            Err(AsyncChannelError::FullQueue)
        ));
        assert_eq!(queued_bytes(&sender), 10);
    }

    #[test]
    fn frees_bytes_when_the_payload_is_dropped() {
        let (sender, mut receiver) = send_queue(10);
        sender.try_send(Bytes::from_static(&[1; 10])).unwrap();

        let payload = receiver.try_recv().unwrap();
        assert_eq!(&payload[..], &[1; 10]);
        assert_eq!(queued_bytes(&sender), 10);

        drop(payload);
        assert_eq!(queued_bytes(&sender), 0);
        sender.try_send(Bytes::from_static(&[0; 10])).unwrap();
    }

    #[test]
    fn frees_bytes_when_the_receiver_is_gone() {
        let (sender, receiver) = send_queue(10);
        drop(receiver);
        assert!(matches!(
            sender.try_send(Bytes::from_static(&[0; 4])),
            Err(AsyncChannelError::InternalChannelClosed)
        ));
        assert_eq!(queued_bytes(&sender), 0);
    }

    #[test]
    fn counts_correctly_across_threads() {
        const PAYLOADS: usize = 100_000;
        let (sender, mut receiver) = send_queue(1_000);
        let consumer = std::thread::spawn(move || {
            let mut received = 0;
            while let Some(payload) = receiver.blocking_recv() {
                assert!(payload.len() <= 1_000);
                received += 1;
            }
            received
        });
        for i in 0..PAYLOADS {
            let payload = Bytes::from(vec![0; i % 100]);
            while let Err(err) = sender.try_send(payload.clone()) {
                assert!(matches!(err, AsyncChannelError::FullQueue));
                std::thread::yield_now();
            }
            assert!(queued_bytes(&sender) <= 1_000);
        }
        let queued_bytes = sender.queued_bytes.clone();
        drop(sender);
        assert_eq!(consumer.join().unwrap(), PAYLOADS);
        assert_eq!(queued_bytes.load(Ordering::Relaxed), 0);
    }
}

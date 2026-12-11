use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use bytes::Bytes;
use tokio::sync::mpsc;

use crate::shared::error::AsyncChannelError;

/// Creates the queue of payloads waiting to be sent on a channel, limited to `max_bytes` in total.
pub(crate) fn send_queue(max_bytes: usize) -> (SendQueueSender, SendQueueReceiver) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let sender = SendQueueSender {
        sender,
        queued_bytes: Arc::new(AtomicUsize::new(0)),
        max_bytes,
    };
    (sender, receiver)
}

pub(crate) type SendQueueReceiver = mpsc::UnboundedReceiver<QueuedPayload>;

#[derive(Debug)]
pub(crate) struct SendQueueSender {
    sender: mpsc::UnboundedSender<QueuedPayload>,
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
        let reserved = ReservedBytes {
            queued_bytes: self.queued_bytes.clone(),
            len,
        };
        self.sender
            .send(QueuedPayload { payload, reserved })
            .map_err(|_| AsyncChannelError::InternalChannelClosed)
    }
}

#[derive(Debug)]
pub(crate) struct QueuedPayload {
    pub(crate) payload: Bytes,
    /// Drop it once the payload is written to the connection.
    pub(crate) reserved: ReservedBytes,
}

/// Bytes counted in a queue's total until this is dropped.
#[derive(Debug)]
pub(crate) struct ReservedBytes {
    queued_bytes: Arc<AtomicUsize>,
    len: usize,
}

impl Drop for ReservedBytes {
    fn drop(&mut self) {
        self.queued_bytes.fetch_sub(self.len, Ordering::Relaxed);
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
        sender.try_send(Bytes::from_static(&[0; 10])).unwrap();

        let QueuedPayload { payload, reserved } = receiver.try_recv().unwrap();
        assert_eq!(payload.len(), 10);
        assert_eq!(queued_bytes(&sender), 10);

        drop(reserved);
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
            while let Some(queued) = receiver.blocking_recv() {
                assert!(queued.payload.len() <= 1_000);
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

use bevy::log::{error, trace, warn};
use futures::sink::SinkExt;
use quinn::SendStream;
use tokio_util::codec::FramedWrite;

use crate::shared::channels::{
    tasks::SendChannelTaskData, ChannelAsyncMessage, ChannelId, CloseReason,
};

use super::codec::QuinnetProtocolCodecEncoder;

async fn new_uni_frame_sender(
    connection: &quinn::Connection,
    raw_channel_id: ChannelId,
    max_frame_len: usize,
) -> Option<FramedWrite<SendStream, QuinnetProtocolCodecEncoder>> {
    // Fails when the connection is closed
    let uni_sender = match connection.open_uni().await {
        Ok(uni_sender) => uni_sender,
        Err(err) => {
            trace!(
                "Failed to open a stream for channel {}: {}",
                raw_channel_id,
                err
            );
            return None;
        }
    };
    Some(FramedWrite::new(
        uni_sender,
        QuinnetProtocolCodecEncoder::new(raw_channel_id, max_frame_len),
    ))
}

pub(crate) async fn ordered_reliable_channel_task(
    mut channel_task: SendChannelTaskData,
    max_frame_len: usize,
) {
    let Some(mut frame_sender) =
        new_uni_frame_sender(&channel_task.connection, channel_task.id, max_frame_len).await
    else {
        return;
    };

    let close_reason = tokio::select! {
        close_reason = channel_task.close_recv.recv() => {
            trace!("Ordered Reliable Channel task received a close signal");
            match close_reason {
                Ok(reason) => reason,
                Err(_) => CloseReason::LocalOrder,
            }
        }
        _ = channel_task.channel_close_recv.recv() => {
            trace!("Ordered Reliable Channel task received a channel close signal");
            CloseReason::LocalOrder
        }
        _ = async {
            // Send channel messages
            while let Some(msg_bytes) = channel_task.bytes_recv.recv().await {
                if let Err(err) = frame_sender.send(msg_bytes).await {
                    error!("Error while sending on Ordered Reliable Channel, {}", err);
                    // Fails if the connection was dropped meanwhile
                    let _ = channel_task.from_channels_send.send(ChannelAsyncMessage::LostConnection).await;
                }
            }
        } => {
            trace!("Ordered Reliable Channel task ended");
            CloseReason::LocalOrder
        }
    };
    // No need to try to flush if we know that the peer is already closed
    if close_reason != CloseReason::PeerClosed {
        while let Ok(msg_bytes) = channel_task.bytes_recv.try_recv() {
            if let Err(err) = frame_sender.send(msg_bytes).await {
                warn!(
                    "Failed to send a remaining message on Ordered Reliable Channel, {}",
                    err
                );
            }
        }
        if let Err(err) = frame_sender.flush().await {
            warn!(
                "Error while flushing Ordered Reliable Channel stream: {}",
                err
            );
        }
        if let Err(err) = frame_sender.into_inner().finish() {
            warn!(
                "Failed to shutdown Ordered Reliable Channel stream gracefully: {}",
                err
            );
        }
    }
}

pub(crate) async fn unordered_reliable_channel_task(
    mut channel_task: SendChannelTaskData,
    max_frame_len: usize,
) {
    let close_reason = tokio::select! {
        close_reason = channel_task.close_recv.recv() => {
            trace!("Unordered Reliable Channel task received a close signal");
            match close_reason {
                Ok(reason) => reason,
                Err(_) => CloseReason::LocalOrder,
            }
        }
        _ = channel_task.channel_close_recv.recv() => {
            trace!("Unordered Reliable Channel task received a channel close signal");
            CloseReason::LocalOrder
        }
        _ = async {
            while let Some(msg_bytes) = channel_task.bytes_recv.recv().await {
                let conn = channel_task.connection.clone();
                let from_channels_send_clone = channel_task.from_channels_send.clone();
                let channels_keepalive_clone = channel_task.channels_keepalive.clone();
                tokio::spawn(async move {
                    let Some(mut frame_sender) = new_uni_frame_sender(&conn, channel_task.id, max_frame_len).await else {
                        return;
                    };
                    if let Err(err) = frame_sender.send(msg_bytes).await {
                        error!("Error while sending on Unordered Reliable Channel, {}", err);
                        // Fails if the connection was dropped meanwhile
                        let _ = from_channels_send_clone.send(ChannelAsyncMessage::LostConnection).await;
                    }
                    if let Err(err) = frame_sender.into_inner().finish() {
                        warn!("Failed to shutdown Unordered Reliable Channel stream gracefully: {}", err);
                    }
                    drop(channels_keepalive_clone)
                });
            }
        } => {
            trace!("Unordered Reliable Channel task ended");
            CloseReason::LocalOrder
        }
    };
    // No need to try to flush if we know that the peer is already closed
    if close_reason != CloseReason::PeerClosed {
        while let Ok(msg_bytes) = channel_task.bytes_recv.try_recv() {
            let conn = channel_task.connection.clone();
            let channels_keepalive_clone = channel_task.channels_keepalive.clone();
            tokio::spawn(async move {
                let Some(mut frame_sender) =
                    new_uni_frame_sender(&conn, channel_task.id, max_frame_len).await
                else {
                    return;
                };
                if let Err(err) = frame_sender.send(msg_bytes).await {
                    warn!(
                        "Failed to send a remaining message on Unordered Reliable Channel, {}",
                        err
                    );
                }
                if let Err(err) = frame_sender.into_inner().finish() {
                    warn!(
                        "Failed to shutdown Unordered Reliable Channel stream gracefully: {}",
                        err
                    );
                }
                drop(channels_keepalive_clone)
            });
        }
    }
}

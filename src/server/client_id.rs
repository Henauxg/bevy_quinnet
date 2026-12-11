use bevy::prelude::*;
use bytes::{BufMut, BytesMut};
use futures::SinkExt;
use tokio::sync::mpsc::{self};
use tokio_util::codec::{FramedWrite, LengthDelimitedCodec};

use crate::shared::{channels::ChannelAsyncMessage, ClientId, CLIENT_ID_LEN};

pub(crate) fn spawn_client_id_sender(
    connection_handle: quinn::Connection,
    client_id: ClientId,
    from_channels_send: mpsc::Sender<ChannelAsyncMessage>,
) {
    tokio::spawn(async move {
        // Fails when the connection is closed
        let (stream_send, _) = match connection_handle.open_bi().await {
            Ok(streams) => streams,
            Err(err) => {
                trace!(
                    "Failed to open a stream to send client id {}: {}",
                    client_id,
                    err
                );
                return;
            }
        };
        let mut frame_sender = FramedWrite::new(stream_send, LengthDelimitedCodec::new());

        let mut msg_bytes = BytesMut::with_capacity(CLIENT_ID_LEN);
        msg_bytes.put_uint(client_id, CLIENT_ID_LEN);
        if let Err(err) = frame_sender.send(msg_bytes.freeze()).await {
            error!(
                "Error while sending client Id {} on Quinnet Protocol Channel, {}",
                client_id, err
            );
            // Fails if the connection was dropped meanwhile
            let _ = from_channels_send
                .send(ChannelAsyncMessage::LostConnection)
                .await;
        }
    });
}

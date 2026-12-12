use bevy::log::{error, trace};
use bytes::{Buf, Bytes, BytesMut};
use futures::StreamExt;
use quinn::RecvStream;
use std::{fmt::Display, io::Cursor};
use tokio::sync::mpsc::{self};
use tokio_util::codec::FramedRead;

use crate::shared::channels::{
    reliable::codec::{QuinnetProtocolCodecDecoder, QuinnetProtocolCodecError},
    ChannelId, CloseRecv, CHANNEL_ID_LEN, CLOSE_CODE_INVALID_FRAME,
};

pub(crate) async fn reliable_channels_receiver_task<T: Display>(
    task_id: T,
    connection: quinn::Connection,
    mut close_recv: CloseRecv,
    bytes_incoming_send: mpsc::Sender<(ChannelId, Bytes)>,
    max_frame_size: usize,
) {
    let close_recv_clone = close_recv.resubscribe();
    tokio::select! {
        _ = close_recv.recv() => {
            trace!("Listener for new Unidirectional Receiving Streams with id {} received a close signal", task_id)
        }
        _ = async {
            while let Ok(recv) = connection.accept_uni().await {
                let connection_clone = connection.clone();
                let bytes_incoming_send_clone = bytes_incoming_send.clone();
                let close_recv_clone = close_recv_clone.resubscribe();
                tokio::spawn(async move {
                    reliable_stream_receiver_task(
                        connection_clone,
                        recv,
                        close_recv_clone,
                        bytes_incoming_send_clone,
                        max_frame_size,
                    ).await;
                });
            }
        } => {
            trace!("Listener for new Unidirectional Receiving Streams with id {} ended", task_id)
        }
    };
}

async fn reliable_stream_receiver_task(
    connection: quinn::Connection,
    recv: RecvStream,
    mut close_recv: CloseRecv,
    bytes_incoming_send: mpsc::Sender<(ChannelId, Bytes)>,
    max_frame_size: usize,
) {
    tokio::select! {
        _ = close_recv.recv() => {}
        _ = async {
            let mut frame_recv = FramedRead::new(recv, QuinnetProtocolCodecDecoder::new(max_frame_size));
            while let Some(frame) = frame_recv.next().await {
                match frame {
                    Ok(msg_bytes) => {
                        let message = decode_incoming_reliable_message(msg_bytes);
                        // Sending fails once the connection is dropped
                        if bytes_incoming_send.send(message).await.is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        match err {
                            QuinnetProtocolCodecError::EmptyFrame
                            | QuinnetProtocolCodecError::FrameTooBig { .. } => {
                                error!("Received an invalid frame from {}: {}", connection.remote_address(), err);
                                connection.close(CLOSE_CODE_INVALID_FRAME, err.to_string().as_bytes());
                            }
                            // The stream or the connection was closed
                            QuinnetProtocolCodecError::Io(_) => (),
                        }
                        break;
                    }
                }
            }
        } => {}
    };
}

fn decode_incoming_reliable_message(mut msg_bytes: BytesMut) -> (ChannelId, Bytes) {
    let mut msg = Cursor::new(&msg_bytes);
    let channel_id = msg.get_u8();
    let payload = msg_bytes.split_off(CHANNEL_ID_LEN).into();
    (channel_id, payload)
}

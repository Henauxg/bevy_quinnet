use std::net::SocketAddr;

use tokio::sync::mpsc::{self, error::TrySendError};

use crate::{
    server::ServerSyncMessage,
    shared::{channels::CHANNEL_ID_LEN, peer_connection::PeerConnection, InternalConnectionRef},
};

/// A connection to a client from the server's perspective.
pub type ServerSideConnection = PeerConnection<ServerConnection>;

/// Specific data for a server-side connection
pub struct ServerConnection {
    connection_handle: InternalConnectionRef,
    to_connection_send: mpsc::Sender<ServerSyncMessage>,
}
impl ServerConnection {
    pub(crate) fn max_datagram_size(&self) -> Option<usize> {
        self.connection_handle
            .max_datagram_size()
            .map(|size| size.saturating_sub(CHANNEL_ID_LEN))
    }

    pub(crate) fn new(
        connection_handle: InternalConnectionRef,
        to_connection_send: mpsc::Sender<ServerSyncMessage>,
    ) -> Self {
        Self {
            connection_handle,
            to_connection_send,
        }
    }
}

impl ServerSideConnection {
    /// Largest payload that can be sent on an unreliable channel, in bytes.
    ///
    /// It may change during the connection. [`None`] if the client doesn't support datagrams.
    pub fn max_datagram_size(&self) -> Option<usize> {
        self.specific.max_datagram_size()
    }

    /// Returns statistics about a client connection
    #[inline(always)]
    pub fn quinn_connection_stats(&self) -> quinn::ConnectionStats {
        self.specific.connection_handle.stats()
    }

    #[inline(always)]
    pub(crate) fn try_send_to_async_connection(
        &self,
        msg: ServerSyncMessage,
    ) -> Result<(), TrySendError<ServerSyncMessage>> {
        self.specific.to_connection_send.try_send(msg)
    }

    /// Returns the remote IP address of the client.
    #[inline(always)]
    pub fn remote_addr(&self) -> SocketAddr {
        self.specific.connection_handle.remote_address()
    }
}

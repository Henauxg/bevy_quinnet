use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::schedule::SystemSet,
    prelude::{Deref, DerefMut, Resource},
};
use channels::MAX_CHANNEL_COUNT;
use tokio::runtime::Runtime;

/// Certificate functionalities shared by client & server
pub mod certificate;
/// Channel functionalities shared by client & server
pub mod channels;
/// Shared error types
pub mod error;
/// Connection functionalities shared by client & server
pub mod peer_connection;

/// Maximum number of received payloads waiting to be read, per connection.
///
/// See [`channels::DEFAULT_SEND_QUEUE_MAX_BYTES`] for the payloads waiting to be sent.
pub const DEFAULT_MESSAGE_QUEUE_SIZE: usize = 150;
/// Default period of inactivity before sending a keep-alive packet
///
/// Keep-alive packets prevent an inactive but otherwise healthy connection from timing out.
pub const DEFAULT_KEEP_ALIVE_INTERVAL_S: Duration = Duration::from_secs(4);

/// Default max size for quinnet internal message channels
pub const DEFAULT_INTERNAL_MESSAGES_CHANNEL_SIZE: usize = 100;

/// Default max size for Quinnet Channels messages
///
/// At least MAX_CHANNEL_COUNT capacity if all available channel slots are requested to open
pub const DEFAULT_QCHANNEL_MESSAGES_CHANNEL_SIZE: usize = 2 * MAX_CHANNEL_COUNT;

/// Default max size of the queues used to transmit close messages for async tasks
pub(crate) const DEFAULT_KILL_MESSAGE_QUEUE_SIZE: usize = 10;

/// Represents the id of a client on the server.
pub type ClientId = u64;
#[cfg(feature = "shared-client-id")]
pub(crate) const CLIENT_ID_LEN: usize = size_of::<ClientId>();

/// Async runtime newtype wrapping the tokio runtime handle. used by both quinnet client and server's async back-ends.
#[derive(Resource, Deref, DerefMut)]
pub struct AsyncRuntime(pub(crate) Runtime);
pub(crate) type InternalConnectionRef = quinn::Connection;

/// Crypto provider given to quinn and rustls by the client and the server.
pub(crate) fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// System set used to update the sync client & server from updates coming from the async quinnet back-end.
///
/// This is where client & server events are raised.
///
/// This system set runs in [bevy::prelude::PreUpdate].
#[derive(Debug, SystemSet, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuinnetSyncPreUpdate;

/// System set used to perform end-of-frame clean-up tasks.
///
/// May also be used to send buffered payloads at the end of a frame in the future.
///
/// This system set runs in [bevy::prelude::Last].
#[derive(Debug, SystemSet, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuinnetSyncLast;

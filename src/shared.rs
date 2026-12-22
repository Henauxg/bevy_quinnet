use std::{io, time::Duration};

use bevy::{
    ecs::schedule::SystemSet,
    prelude::{Deref, DerefMut, Resource},
};
use channels::MAX_CHANNEL_COUNT;
use tokio::runtime::{Builder, Runtime};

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

/// Tokio runtime shared by the async back-ends of the quinnet client and server.
///
/// By default, quinnet creates it with one worker thread per core. To choose the number of threads, insert it before adding the plugins:
/// ```
/// # use bevy::prelude::App;
/// # #[cfg(feature = "server")]
/// # {
/// use bevy_quinnet::{server::QuinnetServerPlugin, shared::AsyncRuntime};
///
/// App::new()
///     .insert_resource(AsyncRuntime::with_worker_threads(2).unwrap())
///     .add_plugins(QuinnetServerPlugin::default());
/// # }
/// ```
#[derive(Resource, Deref, DerefMut)]
pub struct AsyncRuntime(pub(crate) Runtime);

impl AsyncRuntime {
    /// Creates a runtime with this number of worker threads.
    ///
    /// Fewer threads can be faster or slower depending on the traffic, so measure with your game.
    ///
    /// # Panics
    ///
    /// Panics if `worker_threads` is 0.
    pub fn with_worker_threads(worker_threads: usize) -> io::Result<Self> {
        Builder::new_multi_thread()
            .worker_threads(worker_threads)
            .enable_all()
            .build()
            .map(Self)
    }
}

impl Default for AsyncRuntime {
    /// Creates a runtime with one worker thread per core, or the number set in the `TOKIO_WORKER_THREADS` environment variable.
    fn default() -> Self {
        Self(Runtime::new().unwrap())
    }
}

pub(crate) type InternalConnectionRef = quinn::Connection;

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

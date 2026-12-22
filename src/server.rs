use std::{
    collections::HashSet,
    net::{AddrParseError, IpAddr, SocketAddr, UdpSocket},
    sync::Arc,
};

use bevy::prelude::*;
use bytes::Bytes;
use quinn::{
    default_runtime, Endpoint as QuinnEndpoint, EndpointConfig, ServerConfig, TransportConfig,
};
use tokio::{
    runtime,
    sync::{
        broadcast::{self},
        mpsc::{self},
    },
    task::JoinSet,
};

use crate::{
    server::{
        certificate::{retrieve_certificate, CertificateRetrievalMode, ServerCertificate},
        connection::ServerConnection,
        endpoint::Endpoint,
    },
    shared::{
        channels::{
            tasks::{spawn_recv_channels_tasks, spawn_send_channels_tasks_spawner},
            ChannelAsyncMessage, ChannelId, ChannelSyncMessage, SendChannelsConfiguration,
            DEFAULT_SEND_QUEUE_MAX_BYTES,
        },
        crypto_provider,
        peer_connection::PeerConnection,
        AsyncRuntime, ClientId, QuinnetSyncPreUpdate, DEFAULT_INTERNAL_MESSAGES_CHANNEL_SIZE,
        DEFAULT_KEEP_ALIVE_INTERVAL_S, DEFAULT_KILL_MESSAGE_QUEUE_SIZE, DEFAULT_MESSAGE_QUEUE_SIZE,
        DEFAULT_QCHANNEL_MESSAGES_CHANNEL_SIZE,
    },
};

#[cfg(feature = "shared-client-id")]
mod client_id;

#[cfg(feature = "bincode-messages")]
/// Module for the server's bincode serde helpers feature
pub mod messages;

/// Module for the server's endpoint connections
pub mod connection;
/// Module for the server's endpoint features
pub mod endpoint;
/// Module for the server's error types
pub mod error;

pub use error::*;

/// Module for the server's certificate features
pub mod certificate;

/// Connection event raised when a client just connected to the server. Raised in the CoreStage::PreUpdate stage.
#[derive(bevy::ecs::message::Message, Debug, Copy, Clone)]
pub struct ConnectionEvent {
    /// Id of the client who connected
    pub id: ClientId,
}

/// ConnectionLost event raised when a client is considered disconnected from the server. Raised in the CoreStage::PreUpdate stage.
#[derive(bevy::ecs::message::Message, Debug, Copy, Clone)]
pub struct ConnectionLostEvent {
    /// Id of the client who lost connection
    pub id: ClientId,
}

/// Configuration of a server's [Endpoint]
#[derive(Debug, Clone)]
pub struct EndpointAddrConfiguration {
    /// Local address and port to bind to. Use port `0` to let the OS assign a port;
    /// read the bound address with [`endpoint::Endpoint::local_addr`] after
    /// [`QuinnetServer::start_endpoint`].
    pub local_bind_addr: SocketAddr,
}

impl EndpointAddrConfiguration {
    /// Creates a new EndpointAddrConfiguration
    ///
    /// # Arguments
    ///
    /// * `local_bind_addr_str` - Local address and port to bind to separated by `:`. The address should usually be a wildcard like `0.0.0.0` (for an IPv4) or `[::]` (for an IPv6), which allow communication with any reachable IPv4 or IPv6 address. See [`std::net::SocketAddrV4`] and [`std::net::SocketAddrV6`] or [`quinn::Endpoint`] for more precision.
    ///
    /// # Examples
    ///
    /// Listen on port 6000, on an IPv4 endpoint, for all incoming IPs.
    /// ```
    /// use bevy_quinnet::server::EndpointAddrConfiguration;
    /// let config = EndpointAddrConfiguration::from_string("0.0.0.0:6000");
    /// ```
    /// Listen on port 6000, on an IPv6 endpoint, for all incoming IPs.
    /// ```
    /// use bevy_quinnet::server::EndpointAddrConfiguration;
    /// let config = EndpointAddrConfiguration::from_string("[::]:6000");
    /// ```
    pub fn from_string(local_bind_addr_str: &str) -> Result<Self, AddrParseError> {
        let local_bind_addr = local_bind_addr_str.parse()?;
        Ok(Self::from_addr(local_bind_addr))
    }

    /// Creates a new EndpointAddrConfiguration
    ///
    /// # Arguments
    ///
    /// * `local_bind_ip` - Local IP address to bind to. The address should usually be a wildcard like `0.0.0.0` (for an IPv4) or `0:0:0:0:0:0:0:0` (for an IPv6), which allow communication with any reachable IPv4 or IPv6 address. See [`std::net::Ipv4Addr`] and [`std::net::Ipv6Addr`] for more precision.
    /// * `local_bind_port` - Local port to bind to. Use `0` to get an OS-assigned port.
    ///
    /// # Examples
    ///
    /// Listen on port 6000, on an IPv6 endpoint, for all incoming IPs.
    /// ```
    /// use std::net::Ipv6Addr;
    /// use bevy_quinnet::server::EndpointAddrConfiguration;
    /// let config = EndpointAddrConfiguration::from_ip(Ipv6Addr::UNSPECIFIED, 6000);
    /// ```
    ///
    /// Bind on an OS-assigned port:
    /// ```
    /// use std::net::Ipv6Addr;
    /// use bevy_quinnet::server::EndpointAddrConfiguration;
    /// let config = EndpointAddrConfiguration::from_ip(Ipv6Addr::UNSPECIFIED, 0);
    /// ```
    pub fn from_ip(local_bind_ip: impl Into<IpAddr>, local_bind_port: u16) -> Self {
        Self::from_addr(SocketAddr::new(local_bind_ip.into(), local_bind_port))
    }

    /// Creates a new EndpointAddrConfiguration
    ///
    /// # Arguments
    ///
    /// * `local_bind_addr` - Local address and port to bind to. See [`std::net::SocketAddrV4`] and [`std::net::SocketAddrV6`] for more precision.
    ///
    /// # Examples
    ///
    /// Listen on port 6000, on an IPv6 endpoint, for all incoming IPs.
    /// ```
    /// use bevy_quinnet::server::EndpointAddrConfiguration;
    /// use std::{net::{IpAddr, Ipv4Addr, SocketAddr}};
    /// let config = EndpointAddrConfiguration::from_addr(
    ///           SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 6000),
    ///       );
    /// ```
    pub fn from_addr(local_bind_addr: SocketAddr) -> Self {
        Self { local_bind_addr }
    }
}

pub(crate) enum ServerAsyncMessage {
    ClientConnected(PeerConnection<ServerConnection>),
    ClientConnectionClosed(ClientId), // TODO Might add a ConnectionError
}

#[derive(Debug, Clone)]
pub(crate) enum ServerSyncMessage {
    ClientConnectedAck(ClientId),
}

/// Main quinnet server. Can open an [`crate::server::endpoint::Endpoint`] to handle multiple [`crate::server::connection::ServerSideConnection`] from multiple quinnet clients
///
/// Created by the [`QuinnetServerPlugin`] or inserted manually via a call to [`bevy::prelude::World::insert_resource`]. When created, it will look for an existing [`AsyncRuntime`] resource and use it or create one itself.
#[derive(Resource)]
pub struct QuinnetServer {
    runtime: runtime::Handle,
    endpoint: Option<Endpoint>,
}

impl FromWorld for QuinnetServer {
    fn from_world(world: &mut World) -> Self {
        if world.get_resource::<AsyncRuntime>().is_none() {
            let async_runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            world.insert_resource(AsyncRuntime(async_runtime));
        };

        let runtime = world.resource::<AsyncRuntime>();
        QuinnetServer::new(runtime.handle().clone())
    }
}

/// Configuration of the server's endpoint
#[derive(Debug, Clone)]
pub struct ServerEndpointConfiguration {
    /// Address configuration of the endpoint
    pub addr_config: EndpointAddrConfiguration,
    /// How to retrieve the server certificate
    pub cert_mode: CertificateRetrievalMode,
    /// Configuration for a [ServerEndpointConfiguration] that can be defaulted
    pub defaultables: ServerEndpointConfigurationDefaultables,
}

/// Every configuration fields of a server's [Endpoint] that can be defaulted
#[derive(Debug, Clone)]
pub struct ServerEndpointConfigurationDefaultables {
    /// Configuration of the send channels opened on each connection accepted by this endpoint
    pub send_channels_cfg: SendChannelsConfiguration,
    /// Configuration for the recv channels for each connection accepted by this endpoint
    pub recv_channels_cfg: crate::shared::peer_connection::RecvChannelsConfiguration,
    /// Maximum size, in bytes, of the payloads waiting to be sent on each channel of a connection.
    ///
    /// Sending a payload that would go over it fails with `FullQueue`. Defaults to [DEFAULT_SEND_QUEUE_MAX_BYTES].
    pub send_queue_max_bytes: usize,
    /// quinn's transport settings for each connection: idle timeout, stream limits, flow control windows...
    ///
    /// Defaults to quinn's defaults, with a keep-alive every [DEFAULT_KEEP_ALIVE_INTERVAL_S].
    /// A custom config replaces this keep-alive: set `keep_alive_interval` to keep it.
    pub transport_cfg: Arc<TransportConfig>,
    /// Maximum number of connections, including the ones still in their handshake. New clients above it are refused.
    ///
    /// Defaults to `None`: no limit.
    pub max_connections: Option<usize>,
    /// When new clients must prove their address before the handshake starts. Defaults to [AddressValidation::default].
    pub address_validation: AddressValidation,
}

/// Default threshold of [AddressValidation::WhenBusy]
pub const DEFAULT_ADDRESS_VALIDATION_PENDING_HANDSHAKES: usize = 64;

/// When the server makes a new client prove that it can receive packets at its address, before starting the handshake.
///
/// The server sends a token, which the client must send back. The client does this automatically, and it costs one round trip.
/// A sender with a fake address never receives the token, so it can't make the server spend memory on handshakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressValidation {
    /// Never validate addresses
    Never,
    /// Validate addresses while at least this many handshakes are pending
    WhenBusy(usize),
    /// Always validate addresses
    Always,
}

impl Default for AddressValidation {
    /// Returns [AddressValidation::WhenBusy] with [DEFAULT_ADDRESS_VALIDATION_PENDING_HANDSHAKES]
    fn default() -> Self {
        AddressValidation::WhenBusy(DEFAULT_ADDRESS_VALIDATION_PENDING_HANDSHAKES)
    }
}

impl AddressValidation {
    fn applies(&self, pending_handshakes: usize) -> bool {
        match *self {
            AddressValidation::Never => false,
            AddressValidation::WhenBusy(threshold) => pending_handshakes >= threshold,
            AddressValidation::Always => true,
        }
    }
}

impl Default for ServerEndpointConfigurationDefaultables {
    fn default() -> Self {
        let mut transport_cfg = TransportConfig::default();
        transport_cfg.keep_alive_interval(Some(DEFAULT_KEEP_ALIVE_INTERVAL_S));
        Self {
            send_channels_cfg: Default::default(),
            recv_channels_cfg: Default::default(),
            send_queue_max_bytes: DEFAULT_SEND_QUEUE_MAX_BYTES,
            transport_cfg: Arc::new(transport_cfg),
            max_connections: None,
            address_validation: AddressValidation::default(),
        }
    }
}

/// Settings applied to each connection accepted by the endpoint.
#[derive(Clone)]
struct ConnectionsConfig {
    recv_channels_cfg: crate::shared::peer_connection::RecvChannelsConfiguration,
    send_queue_max_bytes: usize,
}

/// Settings deciding which incoming connections the endpoint accepts.
struct AcceptConfig {
    max_connections: Option<usize>,
    address_validation: AddressValidation,
}

impl QuinnetServer {
    fn new(runtime: tokio::runtime::Handle) -> Self {
        Self {
            endpoint: None,
            runtime,
        }
    }

    /// Returns a reference to the server's endpoint.
    ///
    /// **Panics** if the endpoint is not opened
    pub fn endpoint(&self) -> &Endpoint {
        self.endpoint.as_ref().unwrap()
    }

    /// Returns a mutable reference to the server's endpoint
    ///
    /// **Panics** if the endpoint is not opened
    pub fn endpoint_mut(&mut self) -> &mut Endpoint {
        self.endpoint.as_mut().unwrap()
    }

    /// Returns an optional reference to the server's endpoint
    pub fn get_endpoint(&self) -> Option<&Endpoint> {
        self.endpoint.as_ref()
    }

    /// Returns an optional mutable reference to the server's endpoint
    pub fn get_endpoint_mut(&mut self) -> Option<&mut Endpoint> {
        self.endpoint.as_mut()
    }

    /// Starts a new endpoint, which will listen for incoming connections from clients.
    ///
    /// # Arguments
    /// - config: Configuration of the endpoint, including the local address and port to bind to.
    /// - cert_mode: How to retrieve the server certificate
    /// - channels_config: Configuration of the channels opened by default for each new connection accepted by this endpoint.
    /// - connections_params: Configuration applied to each new connection accepted by this endpoint.
    ///
    /// Returns the [ServerCertificate] generated or loaded
    pub fn start_endpoint(
        &mut self,
        config: ServerEndpointConfiguration,
    ) -> Result<ServerCertificate, EndpointStartError> {
        let server_cert = retrieve_certificate(config.cert_mode)?;
        let mut quinn_endpoint_config = ServerConfig::with_single_cert(
            server_cert.cert_chain.clone(),
            server_cert.priv_key.clone_key(),
            crypto_provider(),
        )?;
        quinn_endpoint_config.transport_config(config.defaultables.transport_cfg.clone());

        let (to_sync_endpoint_send, from_async_endpoint_recv) =
            mpsc::channel::<ServerAsyncMessage>(DEFAULT_INTERNAL_MESSAGES_CHANNEL_SIZE);
        let (endpoint_close_send, endpoint_close_recv) =
            broadcast::channel(DEFAULT_KILL_MESSAGE_QUEUE_SIZE);

        let socket = std::net::UdpSocket::bind(config.addr_config.local_bind_addr)?;
        let local_addr = socket.local_addr()?;

        info!("Starting endpoint on: {local_addr} ...");
        let connections_cfg = ConnectionsConfig {
            recv_channels_cfg: config.defaultables.recv_channels_cfg.clone(),
            send_queue_max_bytes: config.defaultables.send_queue_max_bytes,
        };
        let accept_cfg = AcceptConfig {
            max_connections: config.defaultables.max_connections,
            address_validation: config.defaultables.address_validation,
        };
        self.runtime.spawn(async move {
            endpoint_task(
                socket,
                quinn_endpoint_config,
                to_sync_endpoint_send.clone(),
                endpoint_close_recv,
                accept_cfg,
                connections_cfg,
            )
            .await;
        });

        let mut endpoint = Endpoint::new(
            endpoint_close_send,
            from_async_endpoint_recv,
            config.addr_config,
            local_addr,
            config.defaultables.recv_channels_cfg,
        );
        for channel_type in config.defaultables.send_channels_cfg.configs() {
            endpoint.unchecked_open_channel(*channel_type)?;
        }

        self.endpoint = Some(endpoint);

        Ok(server_cert)
    }

    /// Closes the endpoint and all the connections associated with it
    ///
    /// Returns [`EndpointAlreadyClosed`] if the endpoint is already closed
    pub fn stop_endpoint(&mut self) -> Result<(), EndpointAlreadyClosed> {
        match self.endpoint.take() {
            Some(mut endpoint) => {
                endpoint.disconnect_all_clients();
                match endpoint.close_incoming_connections_handler() {
                    Ok(_) => Ok(()),
                    Err(_) => Err(EndpointAlreadyClosed),
                }
            }
            None => Err(EndpointAlreadyClosed),
        }
    }

    /// Returns true if the server is currently listening for messages and connections.
    pub fn is_listening(&self) -> bool {
        self.endpoint.is_some()
    }
}

async fn endpoint_task(
    socket: UdpSocket,
    endpoint_config: ServerConfig,
    to_sync_endpoint_send: mpsc::Sender<ServerAsyncMessage>,
    mut endpoint_close_recv: broadcast::Receiver<()>,
    accept_cfg: AcceptConfig,
    connections_cfg: ConnectionsConfig,
) {
    let endpoint = QuinnEndpoint::new(
        EndpointConfig::default(),
        Some(endpoint_config),
        socket,
        default_runtime().expect("async runtime should be valid"),
    )
    .expect("should create quinn endpoint");

    // Dropped when this task ends, which aborts the pending handshakes.
    let mut connection_tasks = JoinSet::new();

    // Handle incoming connections/clients.
    loop {
        tokio::select! {
            _ = endpoint_close_recv.recv() => {
                trace!("Endpoint incoming connection handler received a request to close");
                break;
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                if accept_cfg
                    .max_connections
                    .is_some_and(|max| endpoint.open_connections() >= max)
                {
                    incoming.refuse();
                    continue;
                }
                let incoming = if accept_cfg.address_validation.applies(connection_tasks.len())
                    && !incoming.remote_address_validated()
                {
                    match incoming.retry() {
                        Ok(()) => continue,
                        // Only fails for an address that is already validated
                        Err(err) => err.into_incoming(),
                    }
                } else {
                    incoming
                };
                let to_sync_endpoint_send = to_sync_endpoint_send.clone();
                let connections_cfg = connections_cfg.clone();
                connection_tasks.spawn(async move {
                    match incoming.await {
                        Err(err) => error!("An incoming connection failed: {}", err),
                        Ok(connection) => {
                            client_connection_task(
                                connection,
                                to_sync_endpoint_send,
                                connections_cfg,
                            )
                            .await
                        }
                    }
                });
            }
            // Removes the finished tasks from the set.
            Some(_) = connection_tasks.join_next() => {}
        }
    }
}

async fn client_connection_task(
    connection_handle: quinn::Connection,
    to_sync_endpoint_send: mpsc::Sender<ServerAsyncMessage>,
    connections_cfg: ConnectionsConfig,
) {
    let max_frame_size = connections_cfg.recv_channels_cfg.max_frame_size;
    let (client_close_send, client_close_recv) =
        broadcast::channel(DEFAULT_KILL_MESSAGE_QUEUE_SIZE);
    let (bytes_from_client_send, bytes_from_client_recv) =
        mpsc::channel::<(ChannelId, Bytes)>(DEFAULT_MESSAGE_QUEUE_SIZE);
    let (to_connection_send, mut from_sync_server_recv) =
        mpsc::channel::<ServerSyncMessage>(DEFAULT_INTERNAL_MESSAGES_CHANNEL_SIZE);
    let (from_channels_send, from_channels_recv) =
        mpsc::channel::<ChannelAsyncMessage>(DEFAULT_INTERNAL_MESSAGES_CHANNEL_SIZE);
    let (to_channels_send, to_channels_recv) =
        mpsc::channel::<ChannelSyncMessage>(DEFAULT_QCHANNEL_MESSAGES_CHANNEL_SIZE);

    // Signal the sync server of this new connection
    let new_connection = PeerConnection::new(
        ServerConnection::new(connection_handle.clone(), to_connection_send),
        bytes_from_client_recv,
        client_close_send.clone(),
        from_channels_recv,
        to_channels_send,
        connections_cfg.recv_channels_cfg,
        connections_cfg.send_queue_max_bytes,
    );
    // Fails when the endpoint is stopped
    if to_sync_endpoint_send
        .send(ServerAsyncMessage::ClientConnected(new_connection))
        .await
        .is_err()
    {
        return;
    }

    // Wait for the sync server response before spawning connection tasks.
    match from_sync_server_recv.recv().await {
        Some(ServerSyncMessage::ClientConnectedAck(client_id)) => {
            info!(
                "New connection from {}, client_id: {}",
                connection_handle.remote_address(),
                client_id
            );

            #[cfg(feature = "shared-client-id")]
            client_id::spawn_client_id_sender(
                connection_handle.clone(),
                client_id,
                from_channels_send.clone(),
            );

            // Spawn a task to listen for the underlying connection being closed
            {
                let conn = connection_handle.clone();
                let to_sync_server = to_sync_endpoint_send.clone();
                tokio::spawn(async move {
                    let _conn_err = conn.closed().await;
                    info!("Connection {} closed: {}", client_id, _conn_err);
                    // Fails if the endpoint was stopped meanwhile
                    let _ = to_sync_server
                        .send(ServerAsyncMessage::ClientConnectionClosed(client_id))
                        .await;
                });
            };

            spawn_recv_channels_tasks(
                connection_handle.clone(),
                client_id,
                client_close_recv.resubscribe(),
                bytes_from_client_send,
                max_frame_size,
            );

            spawn_send_channels_tasks_spawner(
                connection_handle,
                client_close_recv,
                to_channels_recv,
                from_channels_send,
            );
        }
        _ => info!(
            "Connection from {} refused",
            connection_handle.remote_address()
        ),
    }
}

/// - Receives events from the async server tasks
/// - Updates the sync server state
///
/// This system generates server's bevy events
pub fn handle_server_events(
    mut server: ResMut<QuinnetServer>,
    mut connection_events: MessageWriter<ConnectionEvent>,
    mut connection_lost_events: MessageWriter<ConnectionLostEvent>,
    mut lost_clients: Local<HashSet<ClientId>>,
) {
    let Some(endpoint) = server.get_endpoint_mut() else {
        return;
    };

    while let Ok(endpoint_message) = endpoint.try_recv_from_async() {
        match endpoint_message {
            ServerAsyncMessage::ClientConnected(new_connection) => {
                match endpoint.handle_new_connection(new_connection) {
                    Ok(client_id) => {
                        connection_events.write(ConnectionEvent { id: client_id });
                    }
                    Err(_) => {
                        error!("Failed to handle connection of a client, already disconnected");
                    }
                };
            }
            ServerAsyncMessage::ClientConnectionClosed(client_id) => {
                if endpoint.clients.contains_key(&client_id) {
                    endpoint.try_disconnect_closed_client(client_id);
                    connection_lost_events.write(ConnectionLostEvent { id: client_id });
                }
            }
        }
    }

    for (client_id, connection) in endpoint.clients.iter_mut() {
        while let Ok(message) = connection.try_recv_from_channels() {
            match message {
                ChannelAsyncMessage::LostConnection => {
                    if !lost_clients.contains(client_id) {
                        lost_clients.insert(*client_id);
                        connection_lost_events.write(ConnectionLostEvent { id: *client_id });
                    }
                }
            }
        }
    }

    for client_id in lost_clients.drain() {
        endpoint.try_disconnect_client(client_id);
    }
}

/// Type alias for the server's recv channel error event
pub type ServerRecvChannelError = crate::shared::error::RecvChannelErrorEvent<ClientId>;

/// - Receives events from the async server tasks
///
/// This system generates server's bevy events
pub fn dispatch_received_payloads(
    mut server: ResMut<QuinnetServer>,
    mut recv_error_events: MessageWriter<ServerRecvChannelError>,
) {
    let Some(endpoint) = server.get_endpoint_mut() else {
        return;
    };

    endpoint.dispatch_received_payloads(&mut recv_error_events);
}

/// Clears stale payloads on all receive channels
pub fn clear_stale_received_payloads(mut server: ResMut<QuinnetServer>) {
    let Some(endpoint) = server.get_endpoint_mut() else {
        return;
    };

    if endpoint.recv_channels_cfg().clear_stale_received_payloads {
        endpoint.clear_payloads_from_clients();
    }
}

/// Quinnet Server's plugin
///
/// It is possible to add both this plugin and the [`crate::client::QuinnetClientPlugin`]
#[derive(Default)]
pub struct QuinnetServerPlugin {
    /// In order to have more control and only do the strict necessary, which is registering systems and events in the Bevy schedule, `initialize_later` can be set to `true`. This will prevent the plugin from initializing the `Server` Resource.
    /// Server systems are scheduled to only run if the `Server` resource exists.
    /// A Bevy command to create the resource `commands.init_resource::<Server>();` can be done later on, when needed.
    pub initialize_later: bool,
    /// If `true`, the plugin doesn't add the systems that move received payloads into per-channel buffers, so `receive_payload` and similar methods return nothing.
    /// Set this when payloads are read with [`PeerConnection::dequeue_undispatched_bytes_from_peer`](crate::shared::peer_connection::PeerConnection::dequeue_undispatched_bytes_from_peer) instead, for example by `bevy_replicon_quinnet`.
    pub disable_recv_channels: bool,
}

impl Plugin for QuinnetServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ConnectionEvent>()
            .add_message::<ConnectionLostEvent>()
            .add_message::<ServerRecvChannelError>();

        if !self.initialize_later {
            app.init_resource::<QuinnetServer>();
        }

        app.add_systems(
            PreUpdate,
            handle_server_events
                .in_set(QuinnetSyncPreUpdate)
                .run_if(resource_exists::<QuinnetServer>),
        );
        if !self.disable_recv_channels {
            app.add_systems(
                PreUpdate,
                dispatch_received_payloads
                    .in_set(QuinnetSyncPreUpdate)
                    .run_if(resource_exists::<QuinnetServer>),
            );
            app.add_systems(
                Last,
                clear_stale_received_payloads
                    .in_set(crate::shared::QuinnetSyncLast)
                    .run_if(resource_exists::<QuinnetServer>),
            );
        }
    }
}

/// Returns true if the following conditions are all true:
/// - the server Resource exists
/// - its endpoint is opened.
pub fn server_listening(server: Option<Res<QuinnetServer>>) -> bool {
    match server {
        Some(server) => server.is_listening(),
        None => false,
    }
}

/// Returns true if the following conditions are all true:
/// - the server Resource exists and its endpoint is opened
/// - the previous condition was false during the previous update
pub fn server_just_opened(
    mut was_listening: Local<bool>,
    server: Option<Res<QuinnetServer>>,
) -> bool {
    let listening = server.map(|server| server.is_listening()).unwrap_or(false);

    let just_opened = !*was_listening && listening;
    *was_listening = listening;
    just_opened
}

/// Returns true if the following conditions are all true:
/// - the server Resource does not exists or its endpoint is closed
/// - the previous condition was false during the previous update
pub fn server_just_closed(
    mut was_listening: Local<bool>,
    server: Option<Res<QuinnetServer>>,
) -> bool {
    let closed = server.map(|server| !server.is_listening()).unwrap_or(true);

    let just_closed = *was_listening && closed;
    *was_listening = !closed;
    just_closed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_validation_applies() {
        assert!(!AddressValidation::Never.applies(1_000));
        assert!(AddressValidation::Always.applies(0));
        assert!(!AddressValidation::WhenBusy(2).applies(1));
        assert!(AddressValidation::WhenBusy(2).applies(2));
    }
}

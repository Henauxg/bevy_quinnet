# Changelog

## Unreleased

- Added `AsyncRuntime::with_worker_threads`, to choose the number of threads of the async runtime. Insert the resource before adding the plugins
- Breaking: added `ConnectionSendError::PayloadTooLarge`, returned when sending a payload that is over the channel's limit. The payload is not sent, and the connection stays open
- Breaking: the send error enums are now `#[non_exhaustive]`
- Fixed: `max_datagram_size()` was 1 byte larger than the largest payload an unreliable channel can send
- `max_datagram_size()` is updated about every 100 ms, instead of being read from `quinn` on each call
- Send errors include their cause when displayed

## Version 0.24.0 (2026-12-22)

- Breaking: added `send_queue_max_bytes` to `ClientConnectionConfigurationDefaultables` and `ServerEndpointConfigurationDefaultables`. It sets the send queue limit of each channel, which was fixed to `DEFAULT_SEND_QUEUE_MAX_BYTES` (16 MiB)
- Breaking: added `RecvChannelsConfiguration::max_frame_size`, the largest payload accepted on reliable channels, which was fixed to `DEFAULT_MAX_RELIABLE_FRAME_LEN` (8 MiB). Raise it to receive from channels with a larger `max_frame_size`
- Breaking: added `transport_cfg: Arc<quinn::TransportConfig>` to `ClientConnectionConfigurationDefaultables` and `ServerEndpointConfigurationDefaultables`, to set quinn's transport settings such as the idle timeout and stream limits ([#55](https://github.com/Henauxg/bevy_quinnet/issues/55)). The server's default keeps the keep-alive every `DEFAULT_KEEP_ALIVE_INTERVAL_S`, which a custom config replaces
- Breaking: removed `EndpointStartError::LockAcquisitionFailure`, which can no longer happen
- Breaking: added `max_connections` to `ServerEndpointConfigurationDefaultables`, to refuse new clients above a number of connections ([#55](https://github.com/Henauxg/bevy_quinnet/issues/55)). Defaults to no limit
- Breaking: added `InvalidConfiguration`, `EndpointCreation` and `QuicConnectError` to `QuinnetConnectionError`. A client that can't start its connection, for example with an IPv4 local address and an IPv6 server address, now gets a `ConnectionFailedEvent`
- Breaking: added `address_validation` to `ServerEndpointConfigurationDefaultables`. New clients must prove their address while 64 handshakes or more are pending (`AddressValidation::WhenBusy(64)`), so a flood from fake addresses can't make the server spend memory. This costs those clients one round trip
- Switched the cryptography from `ring` to `aws-lc-rs`, which adds post-quantum key exchange. `rustls` deprecated its `ring` support
- Fixed: a client using `SkipVerification` or `TrustOnFirstUse` panicked while connecting if another crate enabled a second crypto provider in `rustls`
- Fixed: while a certificate prompt (`CertVerifierBehaviour::RequestClientAction`) was pending, the handshakes of the client's other connections that also needed a prompt froze
- Struct literals of these configurations need `..Default::default()` if they don't set the new fields
- Re-export `quinn`, for its configuration types

## Version 0.23.1 (2026-12-12)

- Fixed: a client with a pending handshake no longer blocks other clients from connecting ([#54](https://github.com/Henauxg/bevy_quinnet/issues/54))
- Fixed: an empty frame received on a reliable stream caused a panic, and an oversized one was ignored silently. Both now log an error and close the connection ([#56](https://github.com/Henauxg/bevy_quinnet/issues/56))
- Fixed: sending a payload of exactly `DEFAULT_MAX_RELIABLE_FRAME_LEN` bytes closed the connection
- Fixed: a possible panic when closing a connection that is receiving payloads
- Fixed: sending more than 150 payloads on a channel in one frame failed with `FullQueue`. The send queue of each channel is now limited to `DEFAULT_SEND_QUEUE_MAX_BYTES` (16 MiB) instead of 150 payloads ([bevy_replicon_quinnet#12](https://github.com/Henauxg/bevy_replicon_quinnet/issues/12))
- Fixed: connection statistics counted the sent bytes of payloads that failed to be queued
- Fixed: a peer could make the receiver reserve 8 MiB of memory per stream by sending only a frame header
- Fixed: background tasks panicked when a connection closed early, for example when a client left right after connecting, or cancelled while connecting

## Version 0.23.0 (2026-11-16)

- Breaking: removed the `recv_channels` feature. The per-channel receive buffers and the `receive_payload` family of methods are always available. Any crate could turn the feature on for the whole build, which stopped crates that read payloads with `dequeue_undispatched_bytes_from_peer` from receiving anything ([bevy_replicon_quinnet#7](https://github.com/Henauxg/bevy_replicon_quinnet/issues/7))
- Added `disable_recv_channels` to `QuinnetClientPlugin` and `QuinnetServerPlugin`. When set, the plugins don't fill the per-channel buffers, so `dequeue_undispatched_bytes_from_peer` receives every payload
- Breaking: `ClientConnectionConfigurationDefaultables` and `ServerEndpointConfigurationDefaultables` always have the `recv_channels_cfg` field. Add `..Default::default()` to struct literals that only set `send_channels_cfg`
- Per-connection receive buffers start empty instead of reserving room for 256 channels

## Version 0.22.0 (2026-10-13)

- Updated `bevy` to 0.20
- Fixed a build failure with `tokio-util` 0.7.20 and newer

## Version 0.21.0 (2026-07-04)

- Updated `bevy` to 0.19 (thanks to [ycastorium](https://github.com/ycastorium), PR [#48](https://github.com/Henauxg/bevy_quinnet/pull/48))
- Updated `thiserror` to 2
- Updated `rcgen` to 0.14
- Updated `base64` to 0.22
- Updated `rustls-platform-verifier` to 0.7
- Moved examples into workspace sub-crates (`examples/breakout`, `examples/chat`) to isolate their Bevy dependencies from the library crate
- Added `Endpoint::local_addr()` to return the actual socket address after bind (including the OS-assigned port when using port `0`)
- Tests: integration tests now bind the server on port `0` instead of hardcoded ports to avoid collisions in parallel runs

## Version 0.20.0 (2026-01-17)

- Updated `bevy` to 0.18
- Added `certificate_chain` to client `CertVerificationInfo` (thanks to [radiantgurl](https://github.com/radiantgurl), PR [#45](https://github.com/Henauxg/bevy_quinnet/pull/45))
- Added `remote_addr` getter on `ServerSideConnection ` (thanks to [radiantgurl](https://github.com/radiantgurl), PR [#46](https://github.com/Henauxg/bevy_quinnet/pull/46))

## Version 0.19.0 (2025-10-14)

- Updated `bevy` to 0.17

## Version 0.18.1 (2025-10-14)

- Fixed: `receive_message_from` in server `Endpoint` when feature `bincode-messages` is enabled

## Version 0.18.0 (2025-10-13)

- Added `recv_channels` feature:
With the feature enabled, client and server buffer received payloads per channel, and allow fetching payloads from a specific channel. Buffers can be cleared automatically every frame via `RecvChannelsConfiguration::clear_stale_received_payloads` or manually by draining them or by calling `Endpoint::clear_payloads_from_clients`/`PeerConnection::clear_received_payloads`.
- Added `RecvChannelError` enum and `RecvChannelErrorEvent` bevy Event
- All `receive_payload_...` methods are now gated behind this feature. To retrieve received payloads without this feature enabled, the only function that can be called is `dequeue_undispatched_bytes_from_peer`


- Added `bincode-messages` feature:
  - Added a new `bincode-messages` cargo feature, disabled by default
  - `bincode` and `serde` dependencies are now optional and enabled by this feature
  - Updated `bincode` from 1.0 to 2.0
  - Gated all `send_message_`/`receive_message_` methods behind this feature in both server & client


- Renamed `QuinnetSyncUpdate` to `QuinnetSyncPreUpdate`
- Added `QuinnetSyncLast`
- Refactored `ClientSideConnection` & `ServerSideConnection` to use a common `PeerConnection`
  - Refactored some errors types
  - Added `PeerConnection::stats` & `PeerConnection::stats_mut`
  - Added `PeerConnection::clear_received_payloads` fn
- Renamed `ChannelKind` to `ChannelConfig`, `ChannelsConfiguration` to `SendChannelsConfiguration` and `SendChannelsConfiguration::from_types` to  `SendChannelsConfiguration::from_configs`
- Added `default_ordered_reliable`, `default_unreliable`, `default_unordered_reliable` helpers

#### Client
- Renamed `ClientEndpointConfiguration` to `ClientAddrConfiguration`
- Added `ClientConnectionConfiguration` as parameter to `open_connection`
- Renamed `update_sync_client` to `handle_client_events`
- Added `clear_stale_received_payloads` and `dispatch_received_payloads` systems
- Renamed `ClientSideConnection::connection_stats` to `ClientSideConnection::quinn_connection_stats`

#### Server
- Renamed previous `ServerEndpointConfiguration` to `EndpointAddrConfiguration`
- Added a new `ServerEndpointConfiguration` as parameter to `start_endpoint`
- Moved `ServerSideConnection` and `Endpoint` to their own submodule
- Renamed `update_sync_server` to `handle_server_events`
- Added `clear_stale_received_payloads` and `dispatch_received_payloads` systems
- Added `Endpoint::clear_payloads_from_clients` fn
- Renamed `ServerSideConnection::connection_stats` to `ServerSideConnection::quinn_connection_stats`
- Removed `received_message_count` from `EndpointStats`

## Version 0.17.0 (2025-04-27)

- Updated `bevy` to 0.16
- Reworked error handling in the sync client & server.
  - Multi-target methods (`send_group_...`, `broadcast_...`, ...) now properly try to do the specified task for each target before returning. If any, errors will be collected and all returned.
  - Removed `QuinnetError` type
  - Added new error types :
    - in the `client:error` module:
      - `ClientSendError`
      - `ClientPayloadSendError`
      - `ClientMessageSendError`
      - `ClientMessageReceiveError`
      - `ConnectionClosed`
      - `ClientConnectionCloseError`
      - `InvalidHostFile`
      - `CertificateInteractionError`
    - in the `server::error`  module:
      - `ServerSendError`
      - `ServerPayloadSendError`
      - `ServerMessageSendError`
      - `ServerGroupSendError`
      - `ServerGroupPayloadSendError`
      - `ServerGroupMessageSendError`
      - `ServerMessageReceiveError`
      - `ServerReceiveError`
      - `ServerDisconnectError`
      - `EndpointAlreadyClosed`
      - `EndpointStartError`
      - `EndpointCertificateError`
      - `EndpointConnectionAlreadyClosed`
    - in the `shared::error` module:
      - `AsyncChannelError`
      - `ChannelCloseError`
      - `ChannelCreationError`
      - `ChannelConfigError`
- Added new method variants to `Endpoint`:
  - `send_group_payload`
  - `try_send_group_payload`
  - `send_group_payload_on`
  - `try_send_group_payload_on`

## Version 0.16.0 (2025-03-24)

- Renamed `ChannelType` to `ChannelKind`
- Added `max_frame_size` configuration value to `ChannelKind::OrderedReliable` and `ChannelKind::UnorderedReliable`

## Version 0.15.0 (2025-03-13)

- Added `max_datagram_size` method to `ServerSideConnection` and `ClientSideConnection`

## Version 0.14.0 (2025-01-16)

- Updated `rustls-platform-verifier` from 0.4 to 0.5
- Client:
  - Added `Debug`, `Clone` and `Copy` derives to client events by @florianfelix
- Server: 
  - Changed `start_endpoint` to return an error (instead of a panic in the async task) if the socket binding fails (thanks to @NonbinaryCoder)

## Version 0.13.0 (2024-12-02)

- Renamed client `Connection` to `ClientSideConnection` and server `ClientConnection` to `ServerSideConnection`
- Added `get_connection` and `get_connection_mut` on `Endpoint` to retrieve a `ServerSideConnection`
- Added `connection_stats` to `ServerSideConnection`
- Renamed `connection_stats` on `Endpoint` to `get_connection_stats`
- Added `received_bytes_count`, `clear_received_bytes_count`, `sent_bytes_count` and `clear_sent_bytes_count` to both `ClientSideConnection` and `ServerSideConnection`
- Changed `try_send_payload`, `try_send_payload_on`, `send_payload_on`, `send_payload`, `send_message`, `send_message_on`, `try_send_message`, `try_send_message_on` on `ClientSideConnection` to take `&mut self`
- Changed `..._send_message_...`, `..._send_group_message_...`, `..._broadcast_...` methods on `Endpoint` to take `&mut self`

## Version 0.12.0 (2024-12-01)

- Updated `bevy` to 0.15

## Version 0.11.0 (2024-11-30)

- Updated `rustls` to 0.23 and `quinn` to 0.11 (thanks to [Cyannide](https://github.com/Cyannide), PR [#28](https://github.com/Henauxg/bevy_quinnet/pull/28))
- Changed doc & examples to use IPv6 by default (thanks to [MyZeD](https://github.com/MyZeD), PR [#29](https://github.com/Henauxg/bevy_quinnet/pull/29))
- Changed some errors logs to be warnnings
- Fixed: channels send tasks won't try to flush anymore if we know that the peer connection is closed/lost: less warnings logs emitted.

## Version 0.10.0 (2024-09-09)

- Added `client` & `server` features.

## Version 0.9.0 (2024-07-05)

- Update to use Bevy 0.14

## Version 0.9.0 (2024-07-05)

- Update to use Bevy 0.14

## Version 0.8.0 (2024-05-12)

- Added a new crate `bevy_replicon_quinnet` with tests and examples, providing an integration of bevy_quinnet as a replicon back-end.
- Added a `shared-client-id` cargo feature: server sends the client id to the client, client wait for it before being “connected”
- Added #![warn(missing_docs)]
- Channels:
  - Changed `ChannelId` to be a `u8`
  - Some channels can be preconfigured to be opened on a client or server connection by using `ChannelsConfiguration`
  - Channels payloads now contain the `channel_id`
  - When receiving a message, the message's `channel_id` is now available
  - You can now have only up to 256 channels opened simultaneously
  - You can now have more than 1 `Unreliable` or `UnorderedReliable` channel
- Client:
  - Renamed `Client` to `QuinnetClient`
  - In `QuinnetClient::Connection`
    - Changed `disconnect` function to be `pub` (was previously only accessible through `Client::close_connection`)
    - Added `reconnect` function
    - Added a new bevy event `ConnectionFailedEvent` raised when a connection fails
      - Added a `QuinnetConnectionError` type
    - Renamed `ConnectionId` to `ConnectionLocalId`
    - State:
      - Removed `is_connected`
      - Renamed internal `ConnectionState` to `InternalConnectionState`
      - Added a new `ConnectionState`
      - Added `state` function
  - Changed `update_sync_client` system to be `pub`
  - Added `client_connecting`, `client_connected`, `client_just_connected` and `client_just_disconnected` ergonomic system conditions
- Server:
  - Renamed `Server` to `QuinnetServer`
  - Added `Debug`, `Copy`, `Clone` traits to the server's bevy events
  - Changed `update_sync_server` system to be `pub`
  - Added `server_listening`, `server_just_opened` and `server_just_closed` ergonomic system conditions
  - Removed unnecessary `Clone` requirement from broadcast methods
- Tests:
  - Updated to use the new channel API
  - Added a reconnection test
- Moved `QuinnetError` to `shared::error`

## Version 0.7.0 (2024-02-18)

- Update plugins, tests & examples to use Bevy 0.13
- Update Tokio to 1.36
- Update Bytes to 1.5
- Update ring to 0.17.7
- Update rcgen to 0.12.1
- Fix breakout example UI (by [protofarer](https://github.com/protofarer))
- Fix minor code documentation

## Version 0.6.0 (2023-11-04)

- Update plugins, tests & examples to use Bevy 0.12

## Version 0.5.0 (2023-07-11)

- Update plugins, tests & examples to use Bevy 0.11
- Update quinn & rustls
- Update other dependencies: tokio, bytes, rcgen
- [example:breakout] Reduce the collision sound volume

## Version 0.4.0 (2023-03-07)

- Update Bevy to 0.10
- [client]: Add missing `try_send_message_on` and `try_send_payload_on` in `connection`
- Internal improvements to channels and server's `send_group_message`
- `AsyncRuntime` is now pub
- [client & server] In order to have more control over plugin initialization and only do the strict necessary, which is registering systems and events in the Bevy schedule, `.add_plugin(QuinnetClient/ServerPlugin { initialize_later: true })` can now be used, which will not create the Client/Server `Resource` immediately.
  - A command such as `commands.init_resource::<Client/Server>();` can be used later on when needed.
  - Client & server plugins systems are scheduled to only run if their respective resource exists.
  - Their respective `Resource` can be removed through a command at runtime.
- [client]: Fix IPv6 handling.
  - Remove `ConnectionConfiguration::new`
  - Add `ConnectionConfiguration::from_strings`, `ConnectionConfiguration::from_ips` and `ConnectionConfiguration::from_addrs`
- [server]: Fix IPv6 handling.
  - Rename `ServerConfigurationData` to `ServerConfiguration`.
  - Remove `ServerConfiguration::new`
  - Add `ServerConfiguration::from_string`, `ServerConfiguration::from_ip` and `ServerConfiguration::from_addr`
  - Add `server_hostname` to `CertificateRetrievalMode::GenerateSelfSigned` and `CertificateRetrievalMode::LoadFromFileOrGenerateSelfSigned`

## Version 0.3.0 (2023-01-20)

### Added

- [client & server] Add `OrderedReliable`, `UnorderedReliable` and `Unreliable` send channels. The existing API uses default channels, additional channel can be opened/closed with `open_channel`/`close_channel` and used with derivatives of `send_message_on`.
- [client & server] Now also receive `Unreliable` messages
- [client & server] Add a stats() function on a connection to retrieve statistics (thanks to [Andrewvy](https://github.com/andrewvy), PR [#4](https://github.com/Henauxg/bevy_quinnet/pull/4))
- [server] Add a clients() function to retrieve all the connected Client ids
- [tests] Add tests for channels, and move tests to cargo integration test directory

### Changed

- [server] `receive_message` and `receive_payload` functions are now `receive_message_from` and `receive_payload_from`, taking a ClientId as parameter (clients messages are now stored on separate queues to prevent a client from filling the shared queue)
- [client] Expose `ConnectionId` as `pub` in `ConnectionEvent` and `ConnectionLostEvent ` (thanks to [Zheilbron](https://github.com/zheilbron), PR [#5](https://github.com/Henauxg/bevy_quinnet/pull/5))
- [example:breakout] Make use of Unreliable and UnorderedReliable channels
- Updated dependencies

### Fixed
- [client & server] Enhancement on disconnection behaviours, existing outgoing messages are now flushed (thanks to [Zheilbron](https://github.com/zheilbron), PR [#6](https://github.com/Henauxg/bevy_quinnet/pull/6))
- [client] Do not fail in store_known_hosts_to_file if the path has no prefix
- [server] Do not fail in write_certs_to_files if the cert and key files have non-existing parent directories, create them instead

## Version 0.2.0 (2022-11-18)

### Added

- New events: ConnectionEvent and ConnectionLostEvent on both client & server
- Implemented Trust on First Use authentication scheme on the client
  - Added CertificateVerificationMode for client : SkipVerification, SignedByCertificateAuthority and TrustOnFirstUse
  - New client events for the certificate verification: CertInteractionEvent, CertTrustUpdateEvent and CertConnectionAbortEvent
- Added new ways to handle server certificates with CertificateRetrievalMode: GenerateSelfSigned, LoadFromFile & LoadFromFileOrGenerateSelfSigned
- Client can now have multiple connections simultaneously to multiple servers
- Server now returns the generated/loaded certificate
- It is now possible to host a server locally on a client
  - New example: Bevy breakout demo as a 2 players versus game, hosted from a client
- New open_connection & close_connection methods on the client
- New start_endpoint and close_endpoint on the server
- New is_listening method on the server
- New "try" methods that log the errors
- Added tests
- Added documentation

### Changed

- Client & Server configurations now taken as parameter at connection/listen time rather than from a resource. (User can still store it inside a resource)
- Raised DEFAULT_INTERNAL_MESSAGE_CHANNEL_SIZE in client to 100
- Use thiserror internally
- Update Quinn to 0.9
- Update Bevy to 0.9 (by [Lemonzy](https://github.com/Lemonzyy))
- Updated all dependencies (minors)
- Moved chat demo to its own directory

## Version 0.1.0 (2022-10-25)

Initial release
use bevy::prelude::App;

use bevy_quinnet::{
    client::{
        certificate::CertificateVerificationMode, ClientConnectionConfiguration,
        ClientConnectionConfigurationDefaultables, ClientPayloadSendError, ClientSendError,
        QuinnetClient, QuinnetClientPlugin,
    },
    server::{
        QuinnetServer, QuinnetServerPlugin, ServerEndpointConfigurationDefaultables,
        ServerGroupPayloadSendError,
    },
    shared::{
        channels::{ChannelConfig, ChannelId, DEFAULT_MAX_RELIABLE_FRAME_LEN},
        error::{AsyncChannelError, ConnectionSendError},
        peer_connection::RecvChannelsConfiguration,
    },
};

// https://github.com/rust-lang/rust/issues/46379
pub use utils::*;

mod utils;

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn default_channel() {
    let mut server_app: App = start_simple_server_app();
    let port = server_listen_port(&server_app);
    let mut client_app: App = start_simple_client_app(port);

    let client_default_channel = get_default_client_channel(&client_app);
    let server_default_channel = get_default_server_channel(&server_app);

    for channel in [client_default_channel, server_default_channel] {
        assert!(matches!(channel, 0), "Default channel id should be 0");
    }

    close_client_channel(client_default_channel, &mut client_app);
    close_server_channel(server_default_channel, &mut server_app);

    {
        let mut server = server_app.world_mut().resource_mut::<QuinnetServer>();
        assert_eq!(
            server.endpoint().default_channel(),
            None,
            "Default server channel should be None"
        );

        assert!(
            matches!(
                server
                    .endpoint_mut()
                    .broadcast_payload(TEST_MESSAGE_PAYLOAD),
                Err(ServerGroupPayloadSendError::NoDefaultChannel)
            ),
            "Should not be able to send on default channel"
        );
    }
    {
        let mut client = client_app.world_mut().resource_mut::<QuinnetClient>();
        assert_eq!(
            client.connection().default_channel(),
            None,
            "Default client channel should be None"
        );

        assert!(
            matches!(
                client.connection_mut().send_payload(TEST_MESSAGE_PAYLOAD),
                Err(ClientPayloadSendError::NoDefaultChannel)
            ),
            "Should not be able to send on default channel"
        );
    }

    let client_channel = open_client_channel(ChannelConfig::default(), &mut client_app);
    let server_channel = open_server_channel(ChannelConfig::default(), &mut server_app);

    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);

    let mut msg_counter = 0;
    send_and_test_client_message(
        client_id,
        client_channel,
        &mut client_app,
        &mut server_app,
        &mut msg_counter,
    );
    send_and_test_server_message(
        client_id,
        server_channel,
        &mut server_app,
        &mut client_app,
        &mut msg_counter,
    );
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn multi_instance_channels() {
    let mut server_app: App = start_simple_server_app();
    let port = server_listen_port(&server_app);

    for channel_type in [
        ChannelConfig::default_ordered_reliable(),
        ChannelConfig::default_unordered_reliable(),
        ChannelConfig::default_unreliable(),
    ] {
        let mut client_app_1: App = start_simple_client_app(port);

        let client_id_1 = wait_for_client_connected(&mut client_app_1, &mut server_app);

        let client_1_channel_1 = get_default_client_channel(&client_app_1);
        let client_1_channel_2 = open_client_channel(channel_type, &mut client_app_1);

        let server_channel_1 = get_default_server_channel(&server_app);
        let server_channel_2 = open_server_channel(channel_type, &mut server_app);

        let mut msg_counter = 0;
        for channel in [client_1_channel_1, client_1_channel_2] {
            send_and_test_client_message(
                client_id_1,
                channel,
                &mut client_app_1,
                &mut server_app,
                &mut msg_counter,
            );
        }
        for channel in [server_channel_1, server_channel_2] {
            send_and_test_server_message(
                client_id_1,
                channel,
                &mut server_app,
                &mut client_app_1,
                &mut msg_counter,
            );
        }

        let mut client_app_2 = start_simple_client_app(port);
        let client_id_2 = wait_for_client_connected(&mut client_app_2, &mut server_app);

        for (client_id, mut client_app) in
            [(client_id_1, client_app_1), (client_id_2, client_app_2)]
        {
            send_and_test_server_message(
                client_id,
                server_channel_1,
                &mut server_app,
                &mut client_app,
                &mut msg_counter,
            );
            send_and_test_server_message(
                client_id,
                server_channel_2,
                &mut server_app,
                &mut client_app,
                &mut msg_counter,
            );
        }
    }
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn disable_recv_channels() {
    let mut server_app = start_server_app_with(QuinnetServerPlugin {
        disable_recv_channels: true,
        ..Default::default()
    });
    let port = server_listen_port(&server_app);
    let mut client_app = start_client_app_with(
        QuinnetClientPlugin {
            disable_recv_channels: true,
            ..Default::default()
        },
        port,
    );
    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .send_payload(TEST_MESSAGE_PAYLOAD)
        .unwrap();
    let (_, payload) = poll_until(
        "client payload",
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        || {
            server_app.update();
            server_app
                .world_mut()
                .resource_mut::<QuinnetServer>()
                .endpoint_mut()
                .connection_mut(client_id)
                .unwrap()
                .dequeue_undispatched_bytes_from_peer()
                .ok()
        },
    );
    assert_eq!(payload, TEST_MESSAGE_PAYLOAD);

    server_app
        .world_mut()
        .resource_mut::<QuinnetServer>()
        .endpoint_mut()
        .send_payload(client_id, TEST_MESSAGE_PAYLOAD)
        .unwrap();
    let (_, payload) = poll_until(
        "server payload",
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        || {
            client_app.update();
            client_app
                .world_mut()
                .resource_mut::<QuinnetClient>()
                .connection_mut()
                .dequeue_undispatched_bytes_from_peer()
                .ok()
        },
    );
    assert_eq!(payload, TEST_MESSAGE_PAYLOAD);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn max_size_payload() {
    let (mut client_app, mut server_app, _) = start_test_pair();
    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);
    let channel_id = get_default_client_channel(&client_app);

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .send_payload_on(channel_id, vec![0; DEFAULT_MAX_RELIABLE_FRAME_LEN])
        .unwrap();

    let payload = wait_for_client_message(client_id, channel_id, &mut server_app);
    assert_eq!(payload.len(), DEFAULT_MAX_RELIABLE_FRAME_LEN);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn too_large_payload() {
    let (mut client_app, mut server_app, _) = start_test_pair();
    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);
    let reliable = get_default_client_channel(&client_app);
    let unreliable = client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .open_channel(ChannelConfig::Unreliable)
        .unwrap();

    let assert_limit = |client_app: &mut App, channel: ChannelId, limit: usize| {
        let mut client = client_app.world_mut().resource_mut::<QuinnetClient>();
        let connection = client.connection_mut();
        assert!(matches!(
            connection.send_payload_on(channel, vec![0; limit + 1]),
            Err(ClientSendError::ConnectionSendError(
                ConnectionSendError::PayloadTooLarge { len, max }
            )) if len == limit + 1 && max == limit
        ));
        connection.send_payload_on(channel, vec![0; limit]).unwrap();
    };

    let max_datagram_size = client_app
        .world()
        .resource::<QuinnetClient>()
        .connection()
        .max_datagram_size()
        .unwrap();
    assert_limit(&mut client_app, unreliable, max_datagram_size);
    let payload = wait_for_client_message(client_id, unreliable, &mut server_app);
    assert_eq!(payload.len(), max_datagram_size);

    // The connection is still open after the refused payload
    assert_limit(&mut client_app, reliable, DEFAULT_MAX_RELIABLE_FRAME_LEN);
    let payload = wait_for_client_message(client_id, reliable, &mut server_app);
    assert_eq!(payload.len(), DEFAULT_MAX_RELIABLE_FRAME_LEN);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn many_payloads_in_one_frame() {
    const PAYLOADS: u32 = 1_000;
    let (mut client_app, mut server_app, _) = start_test_pair();
    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);
    let channel_id = get_default_client_channel(&client_app);

    {
        let mut client = client_app.world_mut().resource_mut::<QuinnetClient>();
        for i in 0..PAYLOADS {
            client
                .connection_mut()
                .send_payload_on(channel_id, i.to_le_bytes().to_vec())
                .unwrap();
        }
    }

    let mut received = Vec::new();
    poll_until(
        "all payloads",
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        || {
            server_app.update();
            let mut server = server_app.world_mut().resource_mut::<QuinnetServer>();
            while let Some(payload) = server
                .endpoint_mut()
                .receive_payload(client_id, channel_id)
                .unwrap()
            {
                received.push(u32::from_le_bytes(payload[..].try_into().unwrap()));
            }
            (received.len() == PAYLOADS as usize).then_some(())
        },
    );
    assert_eq!(received, (0..PAYLOADS).collect::<Vec<_>>());
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn raised_max_frame_size() {
    const MAX_FRAME_SIZE: usize = 2 * DEFAULT_MAX_RELIABLE_FRAME_LEN;
    let mut server_app =
        start_server_app_with_defaultables(ServerEndpointConfigurationDefaultables {
            recv_channels_cfg: RecvChannelsConfiguration {
                max_frame_size: MAX_FRAME_SIZE,
                ..Default::default()
            },
            ..Default::default()
        });
    let port = server_listen_port(&server_app);
    let mut client_app = start_simple_client_app(port);
    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);
    let channel_id = open_client_channel(
        ChannelConfig::OrderedReliable {
            max_frame_size: MAX_FRAME_SIZE,
        },
        &mut client_app,
    );

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .send_payload_on(channel_id, vec![0; MAX_FRAME_SIZE])
        .unwrap();

    let payload = wait_for_client_message(client_id, channel_id, &mut server_app);
    assert_eq!(payload.len(), MAX_FRAME_SIZE);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn lowered_send_queue_max_bytes() {
    let mut server_app = start_simple_server_app();
    let port = server_listen_port(&server_app);
    let mut client_app = build_cert_client_app();
    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .open_connection(ClientConnectionConfiguration {
            addr_config: default_client_addr_configuration(port),
            cert_mode: CertificateVerificationMode::SkipVerification,
            defaultables: ClientConnectionConfigurationDefaultables {
                send_queue_max_bytes: 1_000,
                ..Default::default()
            },
        })
        .unwrap();
    wait_for_client_connected(&mut client_app, &mut server_app);

    let mut client = client_app.world_mut().resource_mut::<QuinnetClient>();
    let channel_id = client.connection().default_channel().unwrap();
    assert!(matches!(
        client
            .connection_mut()
            .send_payload_on(channel_id, vec![0; 1_001]),
        Err(ClientSendError::ConnectionSendError(
            ConnectionSendError::ChannelSendError(AsyncChannelError::FullQueue)
        ))
    ));
    client
        .connection_mut()
        .send_payload_on(channel_id, vec![0; 1_000])
        .unwrap();
}

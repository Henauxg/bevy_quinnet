use std::{collections::HashMap, net::Ipv4Addr, sync::Arc, time::Duration};

use bevy::{
    app::{App, ScheduleRunnerPlugin},
    ecs::message::Messages,
};
use bevy_quinnet::{
    client::{
        certificate::{
            CertInteractionEvent, CertVerificationStatus, CertVerifierAction,
            CertVerifierBehaviour, CertificateVerificationMode, KnownHosts, TrustOnFirstUseConfig,
        },
        connection::{ClientAddrConfiguration, ConnectionState},
        ClientConnectionConfiguration, ClientConnectionConfigurationDefaultables, QuinnetClient,
        QuinnetClientPlugin,
    },
    quinn::{IdleTimeout, TransportConfig},
    server::{AddressValidation, QuinnetServer, ServerEndpointConfigurationDefaultables},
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
fn connection_with_two_apps() {
    let (mut client_app, mut server_app, port) = start_test_pair();
    assert_ne!(port, 0, "Server should bind to an OS-assigned port");

    assert!(
        client_app
            .world()
            .resource::<QuinnetClient>()
            .get_connection()
            .is_some(),
        "The default connection should exist"
    );
    let server = server_app.world().resource::<QuinnetServer>();
    assert!(server.is_listening(), "The server should be listening");

    let client_id = wait_for_client_connected(&mut client_app, &mut server_app);

    assert_eq!(
        server_app
            .world()
            .resource::<ServerTestData>()
            .connection_events_received,
        1
    );

    assert!(
        client_app
            .world()
            .resource::<QuinnetClient>()
            .is_connected(),
        "The default connection should be connected to the server"
    );
    assert_eq!(
        client_app
            .world()
            .resource::<ClientTestData>()
            .connection_events_received,
        1
    );

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .send_payload(TEST_MESSAGE_PAYLOAD)
        .unwrap();

    let default_server_channel_id = get_default_server_channel(&server_app);

    let client_payload =
        wait_for_client_message(client_id, default_server_channel_id, &mut server_app);
    assert_eq!(client_payload.iter().as_slice(), TEST_MESSAGE_PAYLOAD);

    server_app
        .world_mut()
        .resource_mut::<QuinnetServer>()
        .endpoint_mut()
        .broadcast_payload(TEST_MESSAGE_PAYLOAD)
        .unwrap();

    let server_message = wait_for_server_message(&mut client_app, default_server_channel_id);
    assert_eq!(server_message.iter().as_slice(), TEST_MESSAGE_PAYLOAD);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn reconnection() {
    let (mut client_app, mut server_app, _port) = start_test_pair();

    let client_id_1 = wait_for_client_connected(&mut client_app, &mut server_app);

    assert_eq!(
        server_app
            .world()
            .resource::<ServerTestData>()
            .connection_events_received,
        1
    );

    assert_eq!(
        client_app
            .world()
            .resource::<ClientTestData>()
            .connection_events_received,
        1
    );

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .disconnect()
        .unwrap();

    let last_disconnected_client_id = wait_for_all_clients_disconnected(&mut server_app);
    assert_eq!(last_disconnected_client_id, client_id_1);

    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .connection_mut()
        .reconnect()
        .unwrap();

    let client_id_2 = wait_for_client_connected(&mut client_app, &mut server_app);

    assert_ne!(
        client_id_1, client_id_2,
        "The two connections should be assigned a different client id"
    );

    assert_eq!(
        server_app
            .world()
            .resource::<ServerTestData>()
            .connection_events_received,
        2
    );

    assert_eq!(
        client_app
            .world()
            .resource::<ClientTestData>()
            .connection_events_received,
        2
    );
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn pending_handshake_does_not_block_other_clients() {
    let mut server_app = start_simple_server_app();
    let port = server_listen_port(&server_app);

    // The handshake of this client stays pending until its certificate prompt is answered.
    let mut pending_app = App::new();
    pending_app.add_plugins((
        ScheduleRunnerPlugin::default(),
        QuinnetClientPlugin::default(),
    ));
    pending_app.update();
    open_tofu_connection(&mut pending_app, port, prompting_tofu_config());
    let prompt = poll_until(
        "certificate prompt",
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        || {
            pending_app.update();
            pending_app
                .world_mut()
                .resource_mut::<Messages<CertInteractionEvent>>()
                .drain()
                .next()
        },
    );

    let mut client_app = start_simple_client_app(port);
    wait_for_client_connected(&mut client_app, &mut server_app);
    assert!(!pending_app
        .world()
        .resource::<QuinnetClient>()
        .is_connected());

    prompt
        .apply_cert_verifier_action(CertVerifierAction::TrustOnce)
        .unwrap();
    wait_for_client_connected(&mut pending_app, &mut server_app);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn server_transport_config() {
    let mut server_app =
        start_server_app_with_defaultables(ServerEndpointConfigurationDefaultables {
            transport_cfg: short_idle_timeout(),
            ..Default::default()
        });
    let port = server_listen_port(&server_app);
    let mut client_app = start_simple_client_app(port);
    wait_for_client_connected(&mut client_app, &mut server_app);

    // Nothing is sent, so the connection times out.
    wait_for_all_clients_disconnected(&mut server_app);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn client_transport_config() {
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
                transport_cfg: short_idle_timeout(),
                ..Default::default()
            },
        })
        .unwrap();
    wait_for_client_connected(&mut client_app, &mut server_app);

    // The server's keep-alives come every 4 s, too late to prevent the timeout.
    poll_apps_until(
        "client disconnected",
        Some(&mut client_app),
        Some(&mut server_app),
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        |client, _| (!client?.world().resource::<QuinnetClient>().is_connected()).then_some(()),
    );
}

/// No keep-alive, and a 500 ms idle timeout. With quinnet's defaults, an idle connection stays open.
fn short_idle_timeout() -> Arc<TransportConfig> {
    let mut transport_cfg = TransportConfig::default();
    transport_cfg
        .keep_alive_interval(None)
        .max_idle_timeout(Some(
            IdleTimeout::try_from(Duration::from_millis(500)).unwrap(),
        ));
    Arc::new(transport_cfg)
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn max_connections() {
    let mut server_app =
        start_server_app_with_defaultables(ServerEndpointConfigurationDefaultables {
            max_connections: Some(1),
            ..Default::default()
        });
    let port = server_listen_port(&server_app);
    let mut client_app_1 = start_simple_client_app(port);
    wait_for_client_connected(&mut client_app_1, &mut server_app);

    let mut client_app_2 = start_simple_client_app(port);
    poll_apps_until(
        "second client refused",
        Some(&mut client_app_2),
        Some(&mut server_app),
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        |client, _| {
            client?
                .world()
                .resource::<QuinnetClient>()
                .is_disconnected()
                .then_some(())
        },
    );
    let server = server_app.world().resource::<QuinnetServer>();
    assert_eq!(server.endpoint().clients().len(), 1);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn always_validate_addresses() {
    let mut server_app =
        start_server_app_with_defaultables(ServerEndpointConfigurationDefaultables {
            address_validation: AddressValidation::Always,
            ..Default::default()
        });
    let port = server_listen_port(&server_app);
    let mut client_app = start_simple_client_app(port);
    wait_for_client_connected(&mut client_app, &mut server_app);
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn misconfigured_client_fails_to_connect() {
    let mut server_app = start_simple_server_app();
    let port = server_listen_port(&server_app);

    // IPv4 local address, IPv6 server address
    check_connection_fails(
        &mut server_app,
        ClientAddrConfiguration::from_ips(SERVER_IP, port, Ipv4Addr::UNSPECIFIED, 0),
        CertificateVerificationMode::SkipVerification,
    );
    // A folder can't be read as a known hosts file
    check_connection_fails(
        &mut server_app,
        default_client_addr_configuration(port),
        CertificateVerificationMode::TrustOnFirstUse(TrustOnFirstUseConfig {
            known_hosts: KnownHosts::HostsFile("tests".to_string()),
            ..Default::default()
        }),
    );
}

fn check_connection_fails(
    server_app: &mut App,
    addr_config: ClientAddrConfiguration,
    cert_mode: CertificateVerificationMode,
) {
    let mut client_app = build_cert_client_app();
    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .open_connection(ClientConnectionConfiguration {
            addr_config,
            cert_mode,
            defaultables: Default::default(),
        })
        .unwrap();
    poll_apps_until(
        "connection failure",
        Some(&mut client_app),
        Some(server_app),
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        |client, _| {
            client?
                .world()
                .resource::<QuinnetClient>()
                .is_disconnected()
                .then_some(())
        },
    );
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn pending_certificate_prompts_do_not_block_other_connections() {
    let prompts_count = 4;
    let mut server_app = start_simple_server_app();
    let port = server_listen_port(&server_app);

    let mut client_app = App::new();
    client_app.add_plugins((
        ScheduleRunnerPlugin::default(),
        QuinnetClientPlugin::default(),
    ));
    client_app.update();
    for _ in 0..prompts_count {
        open_tofu_connection(&mut client_app, port, prompting_tofu_config());
    }
    // Declared after the app, so that the prompts are dropped first, which ends their handshakes.
    let mut prompts = Vec::new();
    poll_until(
        "certificate prompts",
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        || {
            client_app.update();
            prompts.extend(
                client_app
                    .world_mut()
                    .resource_mut::<Messages<CertInteractionEvent>>()
                    .drain(),
            );
            (prompts.len() == prompts_count).then_some(())
        },
    );

    let connection_id = client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .open_connection(ClientConnectionConfiguration {
            addr_config: default_client_addr_configuration(port),
            cert_mode: CertificateVerificationMode::SkipVerification,
            defaultables: Default::default(),
        })
        .unwrap();
    poll_apps_until(
        "other connection",
        Some(&mut client_app),
        Some(&mut server_app),
        DEFAULT_TEST_TIMEOUT,
        DEFAULT_POLL_INTERVAL,
        |client, _| {
            let client = client?.world().resource::<QuinnetClient>();
            (client.get_connection_by_id(connection_id)?.state() == ConnectionState::Connected)
                .then_some(())
        },
    );
}

/// Asks the app what to do with an unknown certificate, and doesn't use a hosts file.
fn prompting_tofu_config() -> TrustOnFirstUseConfig {
    TrustOnFirstUseConfig {
        known_hosts: KnownHosts::Store(HashMap::new()),
        verifier_behaviour: HashMap::from([(
            CertVerificationStatus::UnknownCertificate,
            CertVerifierBehaviour::RequestClientAction,
        )]),
    }
}

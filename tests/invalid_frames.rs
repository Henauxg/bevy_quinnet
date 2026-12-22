use std::sync::Arc;

use bevy::{
    app::{App, ScheduleRunnerPlugin},
    prelude::Update,
};
use bevy_quinnet::server::{
    certificate::CertificateRetrievalMode, EndpointAddrConfiguration, QuinnetServer,
    QuinnetServerPlugin, ServerEndpointConfiguration,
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
fn empty_frame_closes_connection() {
    check_frame_closes_connection(&[0, 0, 0, 0, 0], "empty frame");
}

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn oversized_frame_closes_connection() {
    check_frame_closes_connection(
        &[0xff, 0xff, 0xff, 0xff, 0],
        "frame of 4294967294 bytes is over the limit of 8388608 bytes",
    );
}

/// `frame` starts with the 4 bytes of its length.
fn check_frame_closes_connection(frame: &[u8], expected_reason: &str) {
    let mut server_app = App::new();
    server_app
        .add_plugins((
            ScheduleRunnerPlugin::default(),
            QuinnetServerPlugin::default(),
        ))
        .insert_resource(ServerTestData::default())
        .add_systems(Update, handle_server_events);
    let certificate = server_app
        .world_mut()
        .resource_mut::<QuinnetServer>()
        .start_endpoint(ServerEndpointConfiguration {
            addr_config: EndpointAddrConfiguration::from_ip(LOCAL_BIND_IP, 0),
            cert_mode: CertificateRetrievalMode::GenerateSelfSigned {
                server_hostname: SERVER_IP.to_string(),
            },
            defaultables: Default::default(),
        })
        .unwrap();
    let port = server_listen_port(&server_app);

    // Quinnet's client never sends invalid frames, so use a raw quinn client.
    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate.cert_chain[0].clone()).unwrap();
    let client_cfg = quinn::ClientConfig::with_root_certificates(
        Arc::new(roots),
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    )
    .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let connection = runtime.block_on(async {
        let endpoint = quinn::Endpoint::client((LOCAL_BIND_IP, 0).into()).unwrap();
        endpoint.set_default_client_config(client_cfg);
        let connection = endpoint
            .connect((SERVER_IP, port).into(), &SERVER_IP.to_string())
            .unwrap()
            .await
            .unwrap();
        let mut stream = connection.open_uni().await.unwrap();
        stream.write_all(frame).await.unwrap();
        connection
    });

    wait_for_all_clients_disconnected(&mut server_app);

    let close_error = runtime.block_on(connection.closed());
    assert!(
        matches!(
            &close_error,
            quinn::ConnectionError::ApplicationClosed(close) if close.reason == expected_reason
        ),
        "Unexpected close error: {close_error}"
    );
}

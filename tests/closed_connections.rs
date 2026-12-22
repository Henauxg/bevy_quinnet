use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread::sleep,
    time::{Duration, Instant},
};

use bevy::{
    app::{App, ScheduleRunnerPlugin},
    prelude::Update,
};
use bevy_quinnet::{
    client::QuinnetClient,
    server::{
        certificate::CertificateRetrievalMode, EndpointAddrConfiguration, QuinnetServer,
        QuinnetServerPlugin, ServerEndpointConfiguration,
    },
};

// https://github.com/rust-lang/rust/issues/46379
pub use utils::*;

mod utils;

// Panics in quinnet's background tasks don't fail a test, so they are counted.
// The panic hook is global, so this file must contain only this test.
static PANICS: AtomicUsize = AtomicUsize::new(0);

///////////////////////////////////////////////////////////
///                                                     ///
///                        Test                         ///
///                                                     ///
///////////////////////////////////////////////////////////

#[test]
fn closing_a_connection_early_does_not_panic() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.fetch_add(1, Ordering::SeqCst);
        default_hook(info);
    }));

    for _ in 0..3 {
        client_leaves_right_after_connecting();
        client_cancels_while_connecting();
    }
    assert_eq!(PANICS.load(Ordering::SeqCst), 0);
}

fn client_leaves_right_after_connecting() {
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

    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate.cert_chain[0].clone()).unwrap();
    let client_cfg = quinn::ClientConfig::with_root_certificates(
        Arc::new(roots),
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    )
    .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let endpoint = quinn::Endpoint::client((LOCAL_BIND_IP, 0).into()).unwrap();
        endpoint.set_default_client_config(client_cfg);
        let connection = endpoint
            .connect((SERVER_IP, port).into(), &SERVER_IP.to_string())
            .unwrap()
            .await
            .unwrap();
        connection.close(0u32.into(), b"");
        endpoint.wait_idle().await;
    });

    update_for(&mut [&mut server_app], Duration::from_millis(300));
}

fn client_cancels_while_connecting() {
    let mut server_app = start_simple_server_app();
    let port = server_listen_port(&server_app);
    let mut client_app = start_simple_client_app(port);
    client_app
        .world_mut()
        .resource_mut::<QuinnetClient>()
        .close_all_connections();

    update_for(
        &mut [&mut server_app, &mut client_app],
        Duration::from_millis(300),
    );
}

fn update_for(apps: &mut [&mut App], duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        for app in apps.iter_mut() {
            app.update();
        }
        sleep(DEFAULT_POLL_INTERVAL);
    }
}

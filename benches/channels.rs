//! How long quinnet takes to deliver game-like traffic and bursts of messages, over loopback.
//!
//! Run with `just bench`. To compare with an earlier run, use `just bench --save-baseline before`
//! on the earlier code, then `just bench --baseline before`.
//!
//! Changes under 5% count as noise. `game/chat_burst` varies more, because its 16 clients send at the same time.
//! For steadier numbers, close other apps, keep the computer plugged in, and use a high-performance power plan.

use std::{
    net::Ipv6Addr,
    time::{Duration, Instant},
};

use bevy::app::App;
use bevy_quinnet::{
    client::{
        certificate::CertificateVerificationMode,
        connection::{ClientAddrConfiguration, ConnectionLocalId, ConnectionState},
        ClientConnectionConfiguration, ClientConnectionConfigurationDefaultables, QuinnetClient,
        QuinnetClientPlugin,
    },
    server::{
        certificate::CertificateRetrievalMode, EndpointAddrConfiguration, QuinnetServer,
        QuinnetServerPlugin, ServerEndpointConfiguration, ServerEndpointConfigurationDefaultables,
    },
    shared::{
        channels::{ChannelConfig, ChannelId, SendChannelsConfiguration},
        AsyncRuntime, ClientId,
    },
};
use bytes::Bytes;
use criterion::{
    criterion_group, criterion_main, measurement::WallTime, BenchmarkGroup, Criterion, Throughput,
};

const ORDERED: ChannelId = 0;
const UNORDERED: ChannelId = 1;
const UNRELIABLE: ChannelId = 2;

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// After this long without a new message, the missing unreliable messages are counted as lost.
const UNRELIABLE_LOSS_DELAY: Duration = Duration::from_millis(100);

/// With one worker thread per core, quinnet's default, times vary by tens of percent between runs.
fn async_runtime() -> AsyncRuntime {
    AsyncRuntime::with_worker_threads(2).unwrap()
}

/// Opens an ordered, an unordered and an unreliable channel, in that order.
fn channels() -> SendChannelsConfiguration {
    SendChannelsConfiguration::from_configs(vec![
        ChannelConfig::default_ordered_reliable(),
        ChannelConfig::default_unordered_reliable(),
        ChannelConfig::default_unreliable(),
    ])
    .unwrap()
}

fn payload(size: usize) -> Bytes {
    Bytes::from(vec![0; size])
}

/// Numbers of reliable and unreliable messages.
#[derive(Default, Clone, Copy)]
struct Messages {
    reliable: usize,
    unreliable: usize,
}

impl Messages {
    fn reliable(count: usize) -> Self {
        Self {
            reliable: count,
            unreliable: 0,
        }
    }

    fn unreliable(count: usize) -> Self {
        Self {
            reliable: 0,
            unreliable: count,
        }
    }

    fn total(&self) -> usize {
        self.reliable + self.unreliable
    }

    fn count(&mut self, channel: ChannelId) {
        match channel {
            UNRELIABLE => self.unreliable += 1,
            _ => self.reliable += 1,
        }
    }
}

/// A server, and a client app holding one or more connections to it.
struct Network {
    server: App,
    client: App,
    /// Ids of the clients, on the server
    client_ids: Vec<ClientId>,
    /// Ids of the connections, in the client app
    connection_ids: Vec<ConnectionLocalId>,
    unreliable_sent: usize,
    unreliable_lost: usize,
}

impl Network {
    fn new(clients: usize) -> Self {
        let mut server = App::new();
        server.insert_resource(async_runtime());
        server.add_plugins(QuinnetServerPlugin {
            disable_recv_channels: true,
            ..Default::default()
        });
        server.update();
        server
            .world_mut()
            .resource_mut::<QuinnetServer>()
            .start_endpoint(ServerEndpointConfiguration {
                addr_config: EndpointAddrConfiguration::from_ip(Ipv6Addr::LOCALHOST, 0),
                cert_mode: CertificateRetrievalMode::GenerateSelfSigned {
                    server_hostname: Ipv6Addr::LOCALHOST.to_string(),
                },
                defaultables: ServerEndpointConfigurationDefaultables {
                    send_channels_cfg: channels(),
                    ..Default::default()
                },
            })
            .unwrap();
        let port = server
            .world()
            .resource::<QuinnetServer>()
            .endpoint()
            .local_addr()
            .port();

        let mut client = App::new();
        client.insert_resource(async_runtime());
        client.add_plugins(QuinnetClientPlugin {
            disable_recv_channels: true,
            ..Default::default()
        });
        client.update();
        let connection_ids = (0..clients)
            .map(|_| {
                client
                    .world_mut()
                    .resource_mut::<QuinnetClient>()
                    .open_connection(ClientConnectionConfiguration {
                        addr_config: ClientAddrConfiguration::from_ips(
                            Ipv6Addr::LOCALHOST,
                            port,
                            Ipv6Addr::UNSPECIFIED,
                            0,
                        ),
                        cert_mode: CertificateVerificationMode::SkipVerification,
                        defaultables: ClientConnectionConfigurationDefaultables {
                            send_channels_cfg: channels(),
                            ..Default::default()
                        },
                    })
                    .unwrap()
            })
            .collect();

        let mut network = Self {
            server,
            client,
            client_ids: Vec::new(),
            connection_ids,
            unreliable_sent: 0,
            unreliable_lost: 0,
        };
        let start = Instant::now();
        while !network.all_connected(clients) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting for the connections"
            );
            network.update();
        }
        network.client_ids = network
            .server
            .world()
            .resource::<QuinnetServer>()
            .endpoint()
            .clients();
        network
    }

    fn all_connected(&self, clients: usize) -> bool {
        let client = self.client.world().resource::<QuinnetClient>();
        let server = self.server.world().resource::<QuinnetServer>();
        self.connection_ids.iter().all(|&id| {
            client.get_connection_by_id(id).unwrap().state() == ConnectionState::Connected
        }) && server.endpoint().clients().len() == clients
    }

    fn update(&mut self) {
        self.server.update();
        self.client.update();
    }

    /// Messages received on both sides since the last call.
    fn take_received(&mut self) -> Messages {
        let mut received = Messages::default();
        let mut server = self.server.world_mut().resource_mut::<QuinnetServer>();
        let endpoint = server.endpoint_mut();
        for &client_id in &self.client_ids {
            let connection = endpoint.connection_mut(client_id).unwrap();
            while let Ok((channel, _)) = connection.dequeue_undispatched_bytes_from_peer() {
                received.count(channel);
            }
        }
        let mut client = self.client.world_mut().resource_mut::<QuinnetClient>();
        for &connection_id in &self.connection_ids {
            let connection = client.get_connection_mut_by_id(connection_id).unwrap();
            while let Ok((channel, _)) = connection.dequeue_undispatched_bytes_from_peer() {
                received.count(channel);
            }
        }
        received
    }

    /// Sends `count` messages to each client.
    fn send_to_clients(&mut self, channel: ChannelId, payload: &Bytes, count: usize) {
        let mut server = self.server.world_mut().resource_mut::<QuinnetServer>();
        let endpoint = server.endpoint_mut();
        for &client_id in &self.client_ids {
            for _ in 0..count {
                endpoint
                    .send_payload_on(client_id, channel, payload.clone())
                    .unwrap();
            }
        }
    }

    /// Sends `count` messages to all clients with `broadcast_payload_on`.
    fn broadcast(&mut self, channel: ChannelId, payload: &Bytes, count: usize) {
        let mut server = self.server.world_mut().resource_mut::<QuinnetServer>();
        for _ in 0..count {
            server
                .endpoint_mut()
                .broadcast_payload_on(channel, payload.clone())
                .unwrap();
        }
    }

    /// Sends `count` messages from each client.
    fn send_to_server(&mut self, channel: ChannelId, payload: &Bytes, count: usize) {
        let mut client = self.client.world_mut().resource_mut::<QuinnetClient>();
        for &connection_id in &self.connection_ids {
            let connection = client.get_connection_mut_by_id(connection_id).unwrap();
            for _ in 0..count {
                connection
                    .send_payload_on(channel, payload.clone())
                    .unwrap();
            }
        }
    }

    /// Runs `frames` frames, each sending with `send_frame`, then waits for the `expected` messages.
    ///
    /// Returns the time until the last message arrived. Unreliable messages can be lost.
    fn run(
        &mut self,
        frames: usize,
        expected: Messages,
        send_frame: &impl Fn(&mut Self),
    ) -> Duration {
        let start = Instant::now();
        let mut last_arrival = start;
        let mut received = Messages::default();
        let mut frame = 0;
        loop {
            if frame < frames {
                send_frame(self);
                frame += 1;
            } else if received.reliable == expected.reliable
                && (received.unreliable == expected.unreliable
                    || last_arrival.elapsed() > UNRELIABLE_LOSS_DELAY)
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "only {} of {} reliable messages arrived",
                received.reliable,
                expected.reliable
            );
            self.update();
            let new = self.take_received();
            if new.total() > 0 {
                last_arrival = Instant::now();
                received.reliable += new.reliable;
                received.unreliable += new.unreliable;
            }
        }
        self.unreliable_sent += expected.unreliable;
        self.unreliable_lost += expected.unreliable - received.unreliable;
        last_arrival - start
    }
}

/// Measures one case, connecting `clients` clients first.
fn bench(
    group: &mut BenchmarkGroup<WallTime>,
    name: &str,
    clients: usize,
    frames: usize,
    expected: Messages,
    send_frame: impl Fn(&mut Network),
) {
    let mut network = Network::new(clients);
    group.throughput(Throughput::Elements(expected.total() as u64));
    group.bench_function(name, |bencher| {
        bencher.iter_custom(|iters| {
            (0..iters)
                .map(|_| network.run(frames, expected, &send_frame))
                .sum()
        })
    });
    if network.unreliable_lost > 0 {
        println!(
            "{name}: lost {} of {} unreliable messages",
            network.unreliable_lost, network.unreliable_sent
        );
    }
}

fn game(c: &mut Criterion) {
    let mut group = c.benchmark_group("game");

    let input = payload(32);
    let expected = Messages::reliable(60 * 5);
    bench(&mut group, "player_inputs", 1, 60, expected, |network| {
        network.send_to_server(ORDERED, &input, 5)
    });

    let snapshot = payload(KIB);
    let expected = Messages::unreliable(60 * 16);
    bench(&mut group, "state_snapshots", 16, 60, expected, |network| {
        network.send_to_clients(UNRELIABLE, &snapshot, 1)
    });

    let snapshot = payload(1160);
    let expected = Messages::unreliable(60 * 16);
    bench(
        &mut group,
        "full_packet_snapshots",
        16,
        60,
        expected,
        |network| network.send_to_clients(UNRELIABLE, &snapshot, 1),
    );

    let event = payload(128);
    let expected = Messages::reliable(60 * 16 * 20);
    bench(&mut group, "gameplay_events", 16, 60, expected, |network| {
        network.send_to_clients(ORDERED, &event, 20)
    });

    let small_event = payload(64);
    let asset = payload(4 * KIB);
    let expected = Messages {
        reliable: 60 * 16 * 11,
        unreliable: 60 * 16,
    };
    bench(&mut group, "mixed_frame", 16, 60, expected, |network| {
        network.send_to_clients(UNRELIABLE, &snapshot, 1);
        network.send_to_clients(ORDERED, &small_event, 10);
        network.send_to_clients(UNORDERED, &asset, 1);
    });

    let world_part = payload(512);
    let expected = Messages::reliable(2_000);
    bench(&mut group, "player_joining", 1, 1, expected, |network| {
        network.send_to_clients(ORDERED, &world_part, 2_000)
    });

    let chat = payload(256);
    let expected = Messages::reliable(16 * 200);
    bench(&mut group, "chat_burst", 16, 1, expected, |network| {
        network.send_to_server(ORDERED, &chat, 200)
    });

    group.finish();
}

fn channel_types(c: &mut Criterion) {
    let mut group = c.benchmark_group("channel_types");

    let tiny = payload(32);
    let expected = Messages::reliable(10_000);
    bench(&mut group, "ordered_10000x32B", 1, 1, expected, |network| {
        network.send_to_server(ORDERED, &tiny, 10_000)
    });
    bench(
        &mut group,
        "unordered_10000x32B",
        1,
        1,
        expected,
        |network| network.send_to_server(UNORDERED, &tiny, 10_000),
    );
    // Larger bursts overflow the socket's receive buffer, and many of their messages are lost.
    let small = payload(256);
    let expected = Messages::unreliable(500);
    bench(
        &mut group,
        "unreliable_500x256B",
        1,
        1,
        expected,
        |network| network.send_to_server(UNRELIABLE, &small, 500),
    );

    group.finish();
}

fn sizes(c: &mut Criterion) {
    let mut group = c.benchmark_group("sizes");

    let medium = payload(4 * KIB);
    let expected = Messages::reliable(1_000);
    bench(&mut group, "ordered_1000x4KiB", 1, 1, expected, |network| {
        network.send_to_server(ORDERED, &medium, 1_000)
    });

    let large = payload(64 * KIB);
    let expected = Messages::reliable(100);
    bench(&mut group, "ordered_100x64KiB", 1, 1, expected, |network| {
        network.send_to_server(ORDERED, &large, 100)
    });

    let very_large = payload(MIB);
    let expected = Messages::reliable(10);
    bench(&mut group, "ordered_10x1MiB", 1, 1, expected, |network| {
        network.send_to_server(ORDERED, &very_large, 10)
    });

    let expected = Messages::reliable(100);
    bench(
        &mut group,
        "unordered_100x64KiB",
        1,
        1,
        expected,
        |network| network.send_to_server(UNORDERED, &large, 100),
    );

    let small_event = payload(64);
    let expected = Messages::reliable(64 * 100);
    bench(
        &mut group,
        "broadcast_64_clients_100x64B",
        64,
        1,
        expected,
        |network| network.broadcast(ORDERED, &small_event, 100),
    );

    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(20).noise_threshold(0.05);
    targets = game, channel_types, sizes
}

criterion_main!(benches);

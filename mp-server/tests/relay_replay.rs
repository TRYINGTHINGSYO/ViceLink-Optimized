// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use vicelink_mp_proto::{Hello, MP_VERSION, Packet, Payload, PlayerState, PlayerStateMsg, caps};
use vicelink_mp_server::{Config, server::Server};

fn addr(n: u8) -> SocketAddr {
    ([127, 0, 0, 1], 31000 + n as u16).into()
}

#[test]
fn lost_welcome_retry_and_three_peer_relay() {
    let t = Instant::now();
    let mut server = Server::new(Config::default(), t);
    for n in 1..=3 {
        let hello = Packet::new(
            1,
            0,
            0,
            10,
            Payload::Hello(Hello {
                nonce: n as u32,
                mp_version: MP_VERSION.into(),
                player_name: format!("Peer{n}"),
                caps: caps::ALL_V3,
                password: String::new(),
            }),
        )
        .encode()
        .unwrap();
        let now = t + Duration::from_millis(n as u64 * 300);
        // Discard first response to simulate losing the welcome.
        let _ = server.on_datagram(addr(n), &hello, now);
        let retry = server.on_datagram(addr(n), &hello, now + Duration::from_millis(200));
        assert!(retry.iter().any(|(dst, b)| *dst == addr(n)
            && matches!(Packet::decode(b).unwrap().payload, Payload::Welcome(_))));
        assert_eq!(server.roster().len(), n as usize);
    }
    let mut elapsed = Duration::ZERO;
    for seq in 2..=10002u16 {
        for n in 1..=3 {
            let msg = Packet::new(
                seq,
                0,
                0,
                seq as u32 * 40,
                Payload::PlayerState(PlayerStateMsg {
                    player_id: 0,
                    state: PlayerState {
                        pos: [n as f32, 0., 0.],
                        ..Default::default()
                    },
                }),
            )
            .encode()
            .unwrap();
            let now = t + Duration::from_millis(1200 + seq as u64 * 40);
            let start = Instant::now();
            let out = server.on_datagram(addr(n), &msg, now);
            elapsed += start.elapsed();
            if seq % 1000 == 0 {
                // Duplicate movement after a lost ACK must not be broadcast twice.
                assert!(server.on_datagram(addr(n), &msg, now).is_empty());
            }
            if seq > 2 {
                let mut peers = Vec::new();
                for (dst, buf) in out {
                    if let Payload::PlayerState(state) = Packet::decode(&buf).unwrap().payload {
                        assert_eq!(state.state.pos[0], n as f32);
                        peers.push(dst);
                    }
                }
                peers.sort();
                assert_eq!(
                    peers,
                    (1..=3).filter(|&p| p != n).map(addr).collect::<Vec<_>>(),
                    "sender {n} sequence {seq}"
                );
            }
        }
    }
    println!(
        "30003 datagrams, 60000 checked deliveries, {} ns/datagram",
        elapsed.as_nanos() / 30003
    );
}

// SPDX-License-Identifier: GPL-3.0-or-later
// Included inside net::tests to share its ephemeral local server and handshake helpers.
#[test]
fn delayed_guest_udp_both_directions() {
    use std::collections::VecDeque;
    let server = start_server(ServerConfig {
        name: "UDP timing lab".into(),
        port: alloc_net_test_port(),
        upnp: false,
        public: false,
        tunnel: false,
        player_tick_hz: 60,
        vehicle_tick_hz: 60,
        ..ServerConfig::default()
    })
    .unwrap();
    let relay = SocketAddr::from(([127, 0, 0, 1], server.port()));
    let shim = UdpSocket::bind("127.0.0.1:0").unwrap();
    let delayed_port = shim.local_addr().unwrap().port();
    shim.set_nonblocking(true).unwrap();
    // A localhost-only test shim delays every guest datagram 12 ms each way.
    let finish = Arc::new(AtomicBool::new(false));
    let done = finish.clone();
    let proxy = std::thread::spawn(move || {
        let mut buf = [0u8; MAX_PACKET_SIZE + 1];
        let mut pending = VecDeque::<(Instant, SocketAddr, Vec<u8>)>::new();
        let mut guest_addr = None;
        let start = Instant::now();
        while !done.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(12) {
            while let Ok((n, src)) = shim.recv_from(&mut buf) {
                let dest = if src == relay {
                    let Some(to) = guest_addr else { continue };
                    to
                } else {
                    if *guest_addr.get_or_insert(src) != src {
                        continue;
                    }
                    relay
                };
                pending.push_back((
                    Instant::now() + Duration::from_millis(12),
                    dest,
                    buf[..n].to_vec(),
                ));
            }
            while pending.front().is_some_and(|p| Instant::now() >= p.0) {
                let (_, to, bytes) = pending.pop_front().unwrap();
                shim.send_to(&bytes, to).unwrap();
            }
            std::thread::sleep(Duration::from_micros(400));
        }
    });
    let connect = |port, name: &str| {
        let target = JoinTarget::Udp {
            host: "127.0.0.1".into(),
            port,
            display: format!("127.0.0.1:{port}"),
        };
        let c = NetClient::connect(target, name.into(), NetConfig::default(), None, None).unwrap();
        let welcome = wait_connected(c.queues(), Duration::from_secs(3));
        assert_eq!(welcome.player_tick_hz, 60);
        c
    };
    let a = connect(server.port(), "Host");
    let b = connect(delayed_port, "Guest");
    let clients = [&a, &b];
    let senders = [a.outbound_sender(), b.outbound_sender()];
    let mut times: [Vec<Instant>; 2] = [vec![], vec![]];
    let mut samples: [Vec<f64>; 2] = [vec![], vec![]];
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(2450) {
        let elapsed = start.elapsed().as_millis();
        for i in 0..2 {
            let n = times[i].len();
            let interval = if i == 0 { 20 } else { 50 };
            if elapsed < 2250 && elapsed >= (n * interval) as u128 {
                times[i].push(Instant::now());
                senders[i].send_player_state(PlayerState {
                    pos: [n as f32, 1.0, 2.0],
                    ..PlayerState::default()
                });
            }
            // Compare with stock using the same observation point (consumer sees queue item).
            while let Some(msg) = clients[1 - i].queues().inbound_states.pop() {
                if let InboundMsg::PlayerState { msg, .. } = msg {
                    samples[i]
                        .push(times[i][msg.state.pos[0] as usize].elapsed().as_secs_f64() * 1000.0);
                }
            }
        }
        std::thread::sleep(Duration::from_micros(400));
    }
    for (i, data) in samples.iter_mut().enumerate() {
        data.sort_by(f64::total_cmp);
        assert!(data.len() > times[i].len() * 9 / 10);
        println!(
            "UDP,{},sent={},rx={},p50_ms={:.2},p95_ms={:.2},max_ms={:.2}",
            ["host_to_guest", "guest_to_host"][i],
            times[i].len(),
            data.len(),
            data[data.len() / 2],
            data[data.len() * 95 / 100],
            data.last().unwrap()
        );
    }
    for client in clients {
        let us = client.queues().peer_echo_us.load(Ordering::Relaxed);
        println!("ECHO,roundtrip_ms={:.2}", us as f64 / 1000.0);
        assert!(
            (24_000..1_500_000).contains(&us),
            "expected both delayed legs, measured {us} us"
        );
    }
    a.leave();
    b.leave();
    finish.store(true, Ordering::Relaxed);
    proxy.join().unwrap();
    server.stop().unwrap();
}

#[test]
fn mixed_backlog_keeps_discrete_edges_and_keyframe_dependencies() {
    let old = Instant::now();
    let now = old + Duration::from_millis(450);
    let state = PlayerState::default();
    let mut jumping = state;
    jumping.state_id = vicelink_mp_proto::PlayerDiscreteState::Jumping;
    let pose = |flags| {
        OutboundState::PlayerPose(PlayerPoseMsg {
            flags,
            ..Default::default()
        })
    };
    let batch = vec![
        (old, OutboundState::PlayerState(state)),
        (old, pose(0)),
        (old, OutboundState::PlayerState(state)),
        (old, OutboundState::PlayerState(jumping)),
        (old, pose(pose_flag::KEYFRAME)),
        (old, pose(0)),
        (now, OutboundState::PlayerState(state)),
    ];
    assert_eq!(
        &superseded(&batch, now)[..batch.len()],
        &[true, true, false, false, false, false, false]
    );
}

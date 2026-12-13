// SPDX-License-Identifier: GPL-3.0-or-later
#[test]
fn direct_handshake_lab() {
    exercise_join(false);
}

#[test]
fn direct_handshake_lab_loss() {
    exercise_join(true);
}

fn exercise_join(loss: bool) {
    use vicelink_mp_proto::InfoRequest;
    let ip: IpAddr = std::env::var("VL_TEST_IP")
        .unwrap_or_else(|_| "127.0.0.1".into())
        .parse()
        .unwrap();
    let server = start_server(ServerConfig {
        name: "Direct UDP lab".into(),
        port: 0,
        upnp: false,
        public: false,
        tunnel: false,
        password: "test".into(),
        ..ServerConfig::default()
    })
    .unwrap();
    let addr = SocketAddr::new(ip, server.port());
    let limit = Duration::from_secs(3);
    let probe = UdpSocket::bind((ip, 0)).unwrap();
    probe.set_read_timeout(Some(limit)).unwrap();
    let payload = Payload::InfoRequest(InfoRequest { nonce: 123 });
    let bytes = Packet {
        header: ReliableChannel::new().build_header(payload.packet_type(), 0),
        payload,
    }
    .encode()
    .unwrap();
    probe.send_to(&bytes, addr).unwrap();
    let mut buf = [0; MAX_PACKET_SIZE + 1];
    let (n, src) = probe.recv_from(&mut buf).unwrap();
    assert_eq!(src, addr);
    assert!(
        matches!(Packet::decode(&buf[..n]).unwrap().payload,Payload::InfoResponse(i) if i.nonce==123)
    );
    let join = |addr: SocketAddr, password: &str| {
        NetClient::connect(
            crate::session::parse_join_target(&addr.to_string()).unwrap(),
            "Player".into(),
            NetConfig {
                password: password.into(),
                ..NetConfig::default()
            },
            None,
            None,
        )
        .unwrap()
    };
    let bad = join(addr, "wrong");
    let start = Instant::now();
    loop {
        if let Some(NetEvent::Disconnected(s)) = bad.queues().inbound_events.pop() {
            assert!(s.to_lowercase().contains("password"), "{s}");
            break;
        }
        assert!(start.elapsed() < limit);
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(bad);
    let start = Instant::now();
    let a = join(addr, "test");
    let first = wait_connected(a.queues(), limit);
    let elapsed = start.elapsed();

    let shim = UdpSocket::bind((ip, 0)).unwrap();
    let dest = if loss {
        shim.local_addr().unwrap()
    } else {
        addr
    };
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let proxy = std::thread::spawn(move || {
        shim.set_read_timeout(Some(Duration::from_millis(30)))
            .unwrap();
        let mut guest = None;
        let mut drops = 0;
        while loss && !stop.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(10) {
            let Ok((n, src)) = shim.recv_from(&mut buf) else {
                continue;
            };
            let to = if src == addr {
                guest.unwrap()
            } else {
                guest.get_or_insert(src);
                addr
            };
            match Packet::decode(&buf[..n]).unwrap().payload {
                Payload::Hello(_) if drops == 0 => {
                    drops += 1;
                    continue;
                }
                Payload::Welcome(_) if drops == 1 => {
                    drops += 1;
                    continue;
                }
                _ => {}
            }
            shim.send_to(&buf[..n], to).unwrap();
        }
        drops
    });
    let t = Instant::now();
    let b = join(dest, "test");
    let tx = b.outbound_sender();
    for n in 0..512 {
        tx.send_player_state(PlayerState {
            pos: [n as f32, 1., 2.],
            ..Default::default()
        });
    }
    if loss {
        assert!(tx.send_reliable_event(EventPayload::Chat {
            text: "queued".into()
        }));
    }
    let second = wait_connected(b.queues(), limit);
    println!(
        "direct {addr} first={elapsed:?} second={:?} loss={loss}",
        t.elapsed()
    );
    assert_ne!(first.player_id, second.player_id);
    assert_eq!(server.roster().len(), 2);
    let mut chat = !loss;
    let mut moved = [false; 2];
    let clients = [&a, &b];
    let mut ack = [false; 2];
    for c in clients {
        assert!(c.outbound_sender().send_reliable_event(EventPayload::Chat {
            text: "ready".into()
        }));
    }
    while t.elapsed() < limit && !(chat && moved == [true; 2] && ack == [true; 2]) {
        for (i, c) in clients.iter().enumerate() {
            c.outbound_sender().send_player_state(PlayerState {
                pos: [i as f32, 1., 2.],
                ..Default::default()
            });
            while let Some(m) = c.queues().inbound_states.pop() {
                if let InboundMsg::PlayerState { msg, .. } = m {
                    moved[i] |= msg.state.pos[0] == (1 - i) as f32;
                }
            }
            while let Some(e) = c.queues().inbound_events.pop() {
                if let NetEvent::Message(InboundMsg::ReliableEvent(ev)) = e {
                    if let EventPayload::Chat { text } = ev.payload {
                        chat |= i == 0 && text == "queued";
                        ack[i] |= text == "ready"
                            && ev.sender_id != [first.player_id, second.player_id][i];
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    b.leave();
    a.leave();
    done.store(true, Ordering::Relaxed);
    assert_eq!(proxy.join().unwrap(), if loss { 2 } else { 0 });
    server.stop().unwrap();
    assert!(
        chat && moved == [true; 2] && ack == [true; 2],
        "queued={chat} movement={moved:?} post_join={ack:?}"
    );
}

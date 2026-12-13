#[test]
fn vehicle_timing_lab() {
    use vicelink_game::vehicle::math::{project_remote_pose, quat_angle_deg};
    let stock = std::env::var_os("VL_STOCK_TIMELINE").is_some();
    for (class, fps, receive_fps, speed) in [
        (GameVehicleClass::Road, 50, 18, 30.0f32),
        (GameVehicleClass::Plane, 24, 50, 85.0f32),
    ] {
        world::clear();
        let mut tx = VehiclesModule::new(None);
        let mut rx = VehiclesModule::new(None);
        let mut info = start_info(2);
        if !stock {
            info.vehicle_tick_hz = 60;
        }
        tx.on_session_start(&info);
        rx.on_session_start(&start_info(1));
        rx.on_roster_change(
            &RosterChange::Synced,
            &[RosterPlayer {
                id: 2,
                name: "Guest".into(),
                ping_ms: 40,
            }],
        );
        let base = Instant::now();
        rx.session_epoch = base;
        let queues = Arc::new(NetQueues::new());
        let outbound = queues.outbound_sender();
        let mut snap = sample_snapshot(0x1122_0000, 0xAABB, class);
        let mut events = std::collections::VecDeque::new();
        let mut seq = 0u16;
        let rot = |t: f32| [0.0, 0.0, (0.075 * t).sin(), (0.075 * t).cos()];
        for n in 0..10 * fps {
            let secs = n as f64 / fps as f64;
            let t = base + Duration::from_secs_f64(secs);
            snap.transform.pos = [speed * secs as f32, 0.0, 25.0];
            snap.rot = rot(secs as f32);
            snap.lin_vel = [speed, 0.0, 0.0];
            let input = LocalVehicleInput {
                local_ped: 0x1234_0000,
                vehicle_entity: snap.entity,
                local_pos: snap.transform.pos,
                seat: Some(0),
                snapshot: Some(snap.clone()),
                ..LocalVehicleInput::default()
            };
            tx.step_local_input(&input, &outbound, t, 0, None, None);
            while let Some(out) = queues.outbound_states.pop() {
                if let crate::net::OutboundState::VehicleState(state) = out {
                    seq += 1;
                    events.push_back((
                        t + Duration::from_millis(20),
                        seq,
                        (secs * 1000.0) as u32,
                        state,
                    ));
                }
            }
        }
        let mut worst = 0.0f32;
        let mut angular = 0.0f32;
        let mut samples = 0;
        for n in 0..10 * receive_fps {
            let secs = n as f64 / receive_fps as f64;
            let t = base + Duration::from_secs_f64(secs);
            while events.front().is_some_and(|e| e.0 <= t) {
                let (arrival, id, ms, state) = events.pop_front().unwrap();
                assert!(rx.on_vehicle_state_at(id, ms, state, if stock { t } else { arrival }));
            }
            if secs < 1.0 {
                continue;
            }
            let latest = rx.remotes.values().next().unwrap().buffer.latest().unwrap();
            let st = &latest.state;
            let age = ((rx.now_ms(t) - latest.send_local_ms) * 0.001) as f32;
            let (pos, q, _, _) =
                project_remote_pose(st.pos, st.rot, st.lin_vel, st.ang_vel, age, 0.25);
            worst = worst.max((pos[0] - speed * secs as f32).abs());
            angular = angular.max(quat_angle_deg(q, rot(secs as f32)));
            samples += 1;
        }
        println!(
            "VEH,{class:?},tx_hz={:.1},samples={samples},max_m={worst:.3},max_deg={angular:.3}",
            seq as f64 / 10.0
        );
        if !stock {
            assert_eq!(seq as i32, fps * 10);
            assert!(worst < 0.1 && angular < 0.2);
        }
    }
}

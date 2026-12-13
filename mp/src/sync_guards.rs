// SPDX-License-Identifier: GPL-3.0-or-later
use crate::driver::SessionDriver;
use crate::net::{InboundMsg, NetEvent, NetQueues};
use crate::session::WelcomeInfo;
use crate::sync::players::track::{PlayerTrack, SendCadence, build_outbound_player_state};
use crate::sync::{SyncModule, SyncRegistry, TickCtx};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vicelink_game::{budget::FrameBudget, ped::LocalPedState, rva::RvaTable};
use vicelink_mp_proto::{Packet, Payload, PlayerState, PlayerStateMsg, pflag};

#[test]
fn idle_wakeup_and_long_gap_skip_missed_slots() {
    let mut cadence = SendCadence::new(30);
    let start = Instant::now();
    let at = |n| start + Duration::from_millis(n);
    let idle = PlayerState::default();
    cadence.mark_sent(start, idle);
    assert!(cadence.should_send(at(200), &idle));
    cadence.mark_sent(at(200), idle);
    let mut moving = idle;
    moving.vel[0] = 3.0;
    assert!(cadence.should_send(at(201), &moving));
    cadence.mark_sent(at(201), moving);
    moving.pos[0] = 3.0;
    assert!(cadence.should_send(at(2234), &moving));
    cadence.mark_sent(at(2234), moving);
    moving.pos[0] = 3.1;
    assert!(!cadence.should_send(at(2234), &moving));
    moving.flags |= pflag::AIMING;
    assert!(cadence.should_send(at(2235), &moving));
}

#[test]
fn optional_read_errors_do_not_kill_position_updates() {
    let mut local = LocalPedState {
        pos: [1.0, 2.0, 3.0],
        vel: [f32::NAN; 3],
        aim_target: Some([f32::INFINITY; 3]),
        ..Default::default()
    };
    let good = build_outbound_player_state(&local, None);
    assert!(good.is_valid() && good.aim_target.is_none());
    assert_eq!(good.pos, local.pos);
    local.pos[1] = f32::NAN;
    assert!(!build_outbound_player_state(&local, None).is_valid());
}

#[test]
fn prediction_respects_wrap_turn_stop_and_recovery() {
    let mut track = PlayerTrack::new();
    let start = Instant::now();
    for i in 0..10u32 {
        let ms = i * 20;
        let st = PlayerState {
            pos: [i as f32 * 0.08, 0.0, 0.0],
            vel: [4.0, 0.0, 0.0],
            heading_deg: (341.0 + i as f32 * 2.0) % 360.0,
            ..Default::default()
        };
        track.push(
            65530u16.wrapping_add(i as u16),
            (u32::MAX - 60).wrapping_add(ms),
            st,
            ms as f64,
            start + Duration::from_millis(ms as u64),
        );
    }
    let predicted = track.sample(220.0).unwrap();
    assert!(predicted.extrapolating && predicted.state.heading_deg < 3.0);
    let stop = PlayerState {
        pos: [0.8, 0.0, 0.0],
        ..Default::default()
    };
    track.push(4, 159, stop, 220.0, start + Duration::from_millis(220));
    let recovered = track.sample(240.0).unwrap();
    assert!(!recovered.snapped && recovered.state.pos[0] >= 0.8 && recovered.state.pos[0] < 0.95);
    for i in 1..=20 {
        track.sample(240.0 + 20.0 * i as f64).unwrap();
    }
    let held = track.sample(1000.0).unwrap();
    assert!((held.state.pos[0] - 0.8).abs() < 0.001 && held.state.vel == [0.0; 3]);
}

#[test]
fn reuse_keeps_wire_bytes_and_rejects_invalid_data() {
    let mut out = Vec::with_capacity(1200);
    let address = out.as_ptr();
    for i in 0..500 {
        let mut packet = Packet::new(
            i,
            0,
            0,
            i as u32,
            Payload::PlayerState(PlayerStateMsg {
                player_id: 2,
                state: PlayerState::default(),
            }),
        );
        packet.encode_into(&mut out).unwrap();
        assert_eq!(out.as_ptr(), address);
        assert_eq!(packet, Packet::decode(&out).unwrap());
        if i == 499 {
            packet.payload = Payload::AckOnly;
            assert!(packet.encode_into(&mut out).is_err() && out.is_empty());
        }
    }
}

#[derive(Default)]
struct Observed {
    states: Vec<(u16, u16, Instant)>,
    ticks: usize,
}

struct Sink(Arc<Mutex<Observed>>, bool);
impl SyncModule for Sink {
    fn name(&self) -> &'static str {
        "test"
    }
    fn motion_critical(&self) -> bool {
        self.1
    }
    fn on_tick(&mut self, _: &mut TickCtx<'_>) {
        self.0.lock().unwrap().ticks += 1;
    }
    fn on_timed_message(&mut self, m: &InboundMsg, t: Instant) {
        if let InboundMsg::PlayerState { seq, msg, .. } = m {
            self.0.lock().unwrap().states.push((msg.player_id, *seq, t));
        }
    }
}
#[test]
fn stalled_main_tick_drains_newest_per_peer_with_original_times() {
    let q = Arc::new(NetQueues::new());
    let first = Arc::new(Mutex::new(Observed::default()));
    let motion = Arc::new(Mutex::new(Observed::default()));
    let mut driver = SessionDriver::new(
        SyncRegistry::new(
            vec![
                Box::new(Sink(first.clone(), false)),
                Box::new(Sink(motion.clone(), true)),
            ],
            None,
        ),
        None,
    );
    driver.attach_direct(q.clone(), "test", "Host", true);
    q.inbound_events
        .try_push(NetEvent::Connected(WelcomeInfo {
            player_id: 1,
            session_token: 1,
            server_name: "test".into(),
            host_name: "Host".into(),
            max_players: 4,
            player_tick_hz: 60,
            vehicle_tick_hz: 60,
            traffic_tick_hz: 20,
            server_time_ms: 0,
            negotiated_caps: 0,
        }))
        .unwrap();
    let start = Instant::now();
    let enqueue = |id, seq| {
        q.inbound_states.push_at(
            start + Duration::from_millis(16 * seq as u64),
            InboundMsg::PlayerState {
                seq,
                timestamp_ms: 16 * seq as u32,
                msg: PlayerStateMsg {
                    player_id: id,
                    state: PlayerState::default(),
                },
            },
        );
    };
    for seq in 1..=200 {
        enqueue(2, seq);
        if seq % 10 == 0 {
            enqueue(3, seq);
        }
    }
    for _ in 1..=10 {
        enqueue(2, 111);
    }
    let mut budget = FrameBudget::with_cutoffs(0, 0, 0);
    driver.tick(
        None,
        0,
        &RvaTable::default(),
        &mut budget,
        None,
        start + Duration::from_secs(4),
    );
    assert!(q.inbound_states.is_empty());
    assert_eq!(first.lock().unwrap().ticks, 0);
    let seen = motion.lock().unwrap();
    assert_eq!(seen.ticks, 1);
    assert_eq!(seen.states.len(), 16);
    for peer in [2, 3] {
        assert_eq!(
            seen.states.iter().rfind(|m| m.0 == peer),
            Some(&(peer, 200, start + Duration::from_millis(3200)))
        );
    }
}

#[test]
fn same_ms_burst_replaces_curve_endpoint_without_clock_creep() {
    let mut tr = PlayerTrack::new();
    let t = Instant::now();
    for n in 1..=100 {
        let s = PlayerState {
            pos: [n as f32 * 0.01, 0., 0.],
            ..Default::default()
        };
        tr.push(n, 19, s, 10., t);
    }
    assert_eq!(tr.timestamp_anchor(), Some((19, 19.)));
    assert_eq!(tr.len(), 1);
    assert_eq!(tr.sample(11.).unwrap().state.pos[0], 1.);
}

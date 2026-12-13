// SPDX-License-Identifier: GPL-3.0-or-later
//! Reproducible packet timeline. No game, sleep, or wall-clock FPS dependency.
use crate::sync::players::track::{PlayerTrack, SendCadence};
use std::time::{Duration, Instant};
use vicelink_mp_proto::{Packet, Payload, PlayerDiscreteState, PlayerState, PlayerStateMsg, pflag};

fn percentile(x: &mut [f64], q: f64) -> f64 {
    x.sort_unstable_by(f64::total_cmp);
    x[((x.len() - 1) as f64 * q).round() as usize]
}

// Forward progress at 5 m/s is a built-in stopwatch. Y changes direction to expose prediction error.
fn state(ms: f64) -> PlayerState {
    let t = (ms * 0.003) as f32;
    PlayerState {
        pos: [(ms * 0.005) as f32, 2.0 * t.sin(), 1.0],
        vel: [5.0, 6.0 * t.cos(), 0.0],
        heading_deg: (6.0 * t.cos()).atan2(5.0).to_degrees().rem_euclid(360.0),
        flags: pflag::ON_FOOT,
        state_id: PlayerDiscreteState::Run,
        ..PlayerState::default()
    }
}

#[test]
fn movement_timeline() {
    // Use this switch ONLY when compiling this test into the unmodified beta.10 source.
    let stock = std::env::var_os("VL_STOCK_TIMELINE").is_some();
    let t0 = Instant::now();
    let at = |t: f64| t0 + Duration::from_secs_f64(t / 1000.0);
    for (label, fps, render, latency, jitter, loss) in [
        ("host", 50, 18, 8, 0, 0),
        ("client", 18, 50, 8, 0, 0),
        ("host45", 45, 30, 12, 0, 0),
        ("client24", 24, 55, 12, 0, 0),
        ("fixed30", 50, 24, 8, 0, 0),
        ("fast", 60, 60, 4, 0, 0),
        ("wan", 55, 24, 35, 20, 5),
        ("rough", 24, 50, 55, 45, 12),
        ("fps_dip", 50, 24, 20, 7, 2),
        ("silence", 50, 24, 12, 4, 0),
        ("render_pause", 50, 24, 12, 4, 0),
    ] {
        let hz = if stock || label == "fixed30" { 30 } else { 60 };
        let mut sender = SendCadence::new(hz);
        let mut track = PlayerTrack::new();
        let mut wire = Vec::new();
        let mut rng = 12345u32;
        let mut draw = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            rng
        };
        let mut tx = 0u16;
        let mut t = 0.0;
        while t < 30000.0 - 0.0001 {
            let st = state(t);
            let noise = (draw() % (2 * jitter + 1)) as f64 - jitter as f64;
            let dropped = draw() % 100 < loss;
            if sender.should_send(at(t), &st) {
                sender.mark_sent(at(t), st);
                tx += 1;
                if !dropped && !(label == "silence" && (10000.0..12000.0).contains(&t)) {
                    let pkt = Packet::new(
                        tx,
                        0,
                        0,
                        t as u32,
                        Payload::PlayerState(PlayerStateMsg {
                            player_id: 2,
                            state: st,
                        }),
                    );
                    wire.push((t + latency as f64 + noise, pkt.encode().unwrap()));
                }
            }
            let rate = if label == "fps_dip" && (9500.0..12500.0).contains(&t) {
                8
            } else {
                fps
            };
            t += 1000.0 / rate as f64;
        }
        wire.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = 0;
        let (mut age, mut err, mut buffer) = (vec![], vec![], vec![]);
        let mut recovery = None;
        let mut last_x = 0.0;
        let mut reverse = 0;
        let mut resume_age = 0.0;
        for frame in 0..render * 30 {
            let now = 3.7 + frame as f64 * 1000.0 / render as f64;
            if label == "render_pause" && (10000.0..12000.0).contains(&now) {
                continue;
            }
            let end = wire.partition_point(|(rx, _)| *rx <= now);
            // The stock player track uses game dispatch time. Sync uses mp-net ingress time.
            // With a paused renderer, model the retained tail for this one continuous stream.
            if !stock && end - cursor > 8 {
                cursor = end - 8;
            }
            while cursor < end {
                let (rx, bytes) = &wire[cursor];
                cursor += 1;
                let p = Packet::decode(bytes).unwrap();
                let Payload::PlayerState(m) = p.payload else {
                    unreachable!()
                };
                let stamp = if stock { now } else { *rx };
                track.push(
                    p.header.seq,
                    p.header.timestamp_ms,
                    m.state,
                    stamp,
                    at(stamp),
                );
            }
            if let Some(s) = track.sample(now) {
                let x = s.state.pos[0];
                let lag = now - x as f64 * 200.0;
                if now >= 2000.0 {
                    age.push(lag);
                    buffer.push(track.delay_ms());
                    let true_pos = state(now).pos;
                    err.push(f64::from(
                        (x - true_pos[0]).hypot(s.state.pos[1] - true_pos[1]),
                    ));
                    if x + 0.001 < last_x {
                        reverse += 1;
                    }
                }
                if now >= 12000.0 && recovery.is_none() {
                    if resume_age == 0.0 {
                        resume_age = lag;
                    }
                    if lag < 80.0 {
                        recovery = Some(now - 12000.0);
                    }
                }
                last_x = x;
            }
        }
        let p95 = percentile(&mut age, 0.95);
        println!(
            "SYNC,{label},{fps},{render},{latency},{jitter},{loss},{:.2},{:.2},{:.2},{p95:.2},{:.3},{reverse},{resume_age:.2},{:.2}",
            tx as f64 / 30.0,
            percentile(&mut buffer, 0.50),
            percentile(&mut age, 0.50),
            percentile(&mut err, 0.95),
            recovery.unwrap_or(-1.0)
        );
        if !stock {
            assert!(tx as f64 / 30.0 >= f64::from(fps.min(hz as i32)) - 0.2 || label == "fps_dip");
            if jitter == 0 {
                assert!(p95 - latency as f64 <= 40.0, "{label}: {p95}");
            }
            if label == "silence" || label == "render_pause" {
                assert!(recovery.unwrap() < 250.0);
            }
        }
    }
}

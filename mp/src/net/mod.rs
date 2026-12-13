// SPDX-License-Identifier: GPL-3.0-or-later
//! Off-thread networking worker (`mp-net`) for GotTwoApples MP v3.
//!
//! Per `docs/research/mp2/s5-perf.md` §4:
//! - Owns the UDP socket or WinHTTP WebSocket (`WsClient`) exclusively on the `mp-net` thread.
//! - Performs DNS resolution, `HELLO`/`WELCOME`/`REFUSE` handshake, `ReliableChannel` ack/resend/
//!   reordering, NTP-style `PING`/`PONG` RTT measurement, roster reassembly, and packet encode/
//!   decode completely off the game and UI threads.
//! - Exchanges decoded messages with the game thread exclusively via bounded non-blocking queues
//!   (`BoundedRingQueue`) with drop-oldest backpressure on state streams.

pub mod queue;
mod wake;
use wake::Wake;
pub mod ws_client;

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use vicelink_mp_proto::{
    Bye, ByeReason, DecodeError, EntityAdmitRequest, EntityAdmitted, EntityDespawn,
    EntityListDigest, EntityOwnerChange, EntityStateMsg, EventPayload, Hello, MAX_PACKET_SIZE,
    MP_VERSION, Packet, Payload, Ping, PlayerPoseMsg, PlayerState, PlayerStateMsg, Pong,
    ReliableChannel, ReliableEvent, VehicleState, caps, version_mismatch_message,
};
use vicelink_mp_server::{RosterAssembler, SessionEvent, decode_session_event};

use crate::logger::LogHandle;
use crate::net::queue::BoundedRingQueue;
use crate::net::ws_client::{WsClient, WsEvent};
use crate::profiler::MpProfiler;
use crate::session::{JoinTarget, RosterPlayer, WelcomeInfo};

/// Default handshake timeout before giving up on an unresponsive server (10 s).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default connected silence timeout before declaring lost connection (10 s).
pub const DEFAULT_LOST_TIMEOUT: Duration = Duration::from_secs(10);
/// Interval between `HELLO` retransmits while connecting.
const HELLO_RESEND_INTERVAL: Duration = Duration::from_millis(250);
/// Default interval between client-initiated `PING` probes for RTT measurement.
pub const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(1);
/// Maintenance cadence for reliable retransmits, delayed ACKs, pings, and timeouts.
const MAINTENANCE_INTERVAL: Duration = Duration::from_millis(20);
/// Idle wait slice on `mp-net` when waiting for UDP RX or outbound wakeups.
const NET_WAIT_SLICE: Duration = Duration::from_millis(2);
/// Maximum time to hold an unpiggybacked ACK before emitting `AckOnly`.
const DELAYED_ACK_MAX: Duration = Duration::from_millis(40);

/// Default bounded capacity for inbound unreliable state snapshots (drop-oldest).
pub const INBOUND_STATE_CAPACITY: usize = 256;
/// Default bounded capacity for inbound lifecycle / reliable / roster events.
pub const INBOUND_EVENT_CAPACITY: usize = 256;
/// Default bounded capacity for outbound unreliable state snapshots (drop-oldest).
pub const OUTBOUND_STATE_CAPACITY: usize = 128;
/// Default bounded capacity for outbound reliable events & control messages.
pub const OUTBOUND_EVENT_CAPACITY: usize = 256;

static NONCE_COUNTER: AtomicU32 = AtomicU32::new(1);

fn next_nonce() -> u32 {
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mix = seq
        .wrapping_mul(0x9E37_79B9)
        ^ pid.rotate_left(13)
        ^ 0xA5A5_5A5A;
    mix.max(1)
}

/// Decoded inbound gameplay message dispatched from `mp-net` to `SyncModule::on_message`.
#[derive(Clone, Debug)]
pub enum InboundMsg {
    PlayerState {
        seq: u16,
        timestamp_ms: u32,
        msg: PlayerStateMsg,
    },
    PlayerPose {
        seq: u16,
        timestamp_ms: u32,
        msg: PlayerPoseMsg,
    },
    VehicleState {
        seq: u16,
        timestamp_ms: u32,
        state: VehicleState,
    },
    ReliableEvent(ReliableEvent),
    EntityAdmitted(EntityAdmitted),
    EntityState {
        seq: u16,
        timestamp_ms: u32,
        msg: EntityStateMsg,
    },
    EntityOwnerChange(EntityOwnerChange),
    EntityDespawn(EntityDespawn),
    EntityListDigest(EntityListDigest),
}

/// Decoded session lifecycle, roster, RTT, or reliable gameplay event from `mp-net` to the game thread.
#[derive(Clone, Debug)]
pub enum NetEvent {
    Connected(WelcomeInfo),
    Disconnected(String),
    RttUpdated {
        rtt_ms: u32,
        clock_offset_ms: i64,
    },
    PlayerJoined {
        player_id: u16,
        name: String,
    },
    PlayerLeft {
        player_id: u16,
        name: String,
        reason: ByeReason,
    },
    RosterUpdated(Vec<RosterPlayer>),
    /// beta.5 server notices: whispers, emotes, nearby chat, server lines, spawn points.
    ServerNotice(SessionEvent),
    Message(InboundMsg),
}

/// Outbound unreliable state snapshot sent from the game thread to `mp-net` (drop-oldest queue).
#[derive(Clone, Debug)]
pub enum OutboundState {
    PlayerState(PlayerState),
    PlayerPose(PlayerPoseMsg),
    VehicleState(VehicleState),
    EntityState(EntityStateMsg),
}

/// Outbound reliable gameplay event or session control command from the game thread to `mp-net`.
#[derive(Clone, Debug)]
pub enum OutboundEvent {
    Reliable(EventPayload),
    EntityAdmitRequest(EntityAdmitRequest),
    /// Owner removes one of its shared peds (NPC sync, beta.8).
    EntityDespawn(EntityDespawn),
    Leave,
}

/// Point-in-time network queue depth and byte-count snapshot for 5-second `profile.log` output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetStatsSnapshot {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub packets_in: u64,
    pub packets_out: u64,
    pub poses_in: u64,
    pub poses_out: u64,
    pub pose_bytes_in: u64,
    pub pose_bytes_out: u64,
    pub inbound_event_depth: usize,
    pub inbound_state_depth: usize,
    pub outbound_event_depth: usize,
    pub outbound_state_depth: usize,
    pub inbound_state_high_water: usize,
    pub outbound_state_high_water: usize,
    pub inbound_drops: u64,
    pub outbound_drops: u64,
}

/// Shared bounded queues, wakeup primitive, and atomic telemetry connecting `mp-net` and the game thread.
pub struct NetQueues {
    pub inbound_events: BoundedRingQueue<NetEvent>,
    pub inbound_states: BoundedRingQueue<InboundMsg>,
    pub outbound_events: BoundedRingQueue<OutboundEvent>,
    pub outbound_states: BoundedRingQueue<OutboundState>,
    /// Last observed full network round trip, including both client workers.
    #[cfg(test)]
    peer_echo_us: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    packets_in: AtomicU64,
    packets_out: AtomicU64,
    poses_in: AtomicU64,
    poses_out: AtomicU64,
    pose_bytes_in: AtomicU64,
    pose_bytes_out: AtomicU64,
    wake: Option<Wake>,
    wake_lock: Mutex<()>,
    wake_cv: Condvar,
}

impl NetQueues {
    /// Creates queues with the default bounded capacities.
    pub fn new() -> Self {
        Self::with_capacities(
            INBOUND_EVENT_CAPACITY,
            INBOUND_STATE_CAPACITY,
            OUTBOUND_EVENT_CAPACITY,
            OUTBOUND_STATE_CAPACITY,
        )
    }

    /// Creates queues with explicit capacities (useful for backpressure unit tests).
    pub fn with_capacities(
        in_events: usize,
        in_states: usize,
        out_events: usize,
        out_states: usize,
    ) -> Self {
        Self {
            inbound_events: BoundedRingQueue::new(in_events),
            inbound_states: BoundedRingQueue::new(in_states),
            outbound_events: BoundedRingQueue::new(out_events),
            outbound_states: BoundedRingQueue::new(out_states),
            #[cfg(test)]
            peer_echo_us: AtomicU64::new(0),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            packets_in: AtomicU64::new(0),
            packets_out: AtomicU64::new(0),
            poses_in: AtomicU64::new(0),
            poses_out: AtomicU64::new(0),
            pose_bytes_in: AtomicU64::new(0),
            pose_bytes_out: AtomicU64::new(0),
            wake: Wake::new(false),
            wake_lock: Mutex::new(()),
            wake_cv: Condvar::new(),
        }
    }

    /// Returns a cheaply cloneable non-blocking [`OutboundSender`] for `TickCtx` / sync modules.
    pub fn outbound_sender(self: &Arc<Self>) -> OutboundSender {
        OutboundSender {
            queues: Arc::clone(self),
        }
    }

    /// Wakes `mp-net` immediately when outbound work or shutdown arrives.
    #[inline]
    pub fn wake_net(&self) {
        if let Some(event) = &self.wake { event.signal(); }
        self.wake_cv.notify_one();
    }

    fn wait_briefly(&self, dur: Duration) {
        if let Ok(guard) = self.wake_lock.lock() {
            let _ = self.wake_cv.wait_timeout(guard, dur);
        }
    }

    #[inline]
    fn record_rx(&self, bytes: usize) {
        self.bytes_in.fetch_add(bytes as u64, Ordering::Relaxed);
        self.packets_in.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    fn record_tx(&self, bytes: usize) {
        self.bytes_out.fetch_add(bytes as u64, Ordering::Relaxed);
        self.packets_out.fetch_add(1, Ordering::Relaxed);
    }

    #[inline]
    fn record_pose_rx(&self, bytes: usize) {
        self.poses_in.fetch_add(1, Ordering::Relaxed);
        self.pose_bytes_in.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    #[inline]
    fn record_pose_tx(&self, bytes: usize) {
        self.poses_out.fetch_add(1, Ordering::Relaxed);
        self.pose_bytes_out.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// Snapshots cumulative byte/packet counters and current/high-water queue depths.
    pub fn stats_snapshot(&self) -> NetStatsSnapshot {
        NetStatsSnapshot {
            bytes_in: self.bytes_in.load(Ordering::Relaxed),
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            packets_in: self.packets_in.load(Ordering::Relaxed),
            packets_out: self.packets_out.load(Ordering::Relaxed),
            poses_in: self.poses_in.load(Ordering::Relaxed),
            poses_out: self.poses_out.load(Ordering::Relaxed),
            pose_bytes_in: self.pose_bytes_in.load(Ordering::Relaxed),
            pose_bytes_out: self.pose_bytes_out.load(Ordering::Relaxed),
            inbound_event_depth: self.inbound_events.len(),
            inbound_state_depth: self.inbound_states.len(),
            outbound_event_depth: self.outbound_events.len(),
            outbound_state_depth: self.outbound_states.len(),
            inbound_state_high_water: self.inbound_states.take_high_water(),
            outbound_state_high_water: self.outbound_states.take_high_water(),
            inbound_drops: self.inbound_events.dropped_count()
                + self.inbound_states.dropped_count(),
            outbound_drops: self.outbound_events.dropped_count()
                + self.outbound_states.dropped_count(),
        }
    }
}

impl std::fmt::Debug for NetQueues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetQueues")
            .field("in_ev", &self.inbound_events.len())
            .field("in_st", &self.inbound_states.len())
            .field("out_ev", &self.outbound_events.len())
            .field("out_st", &self.outbound_states.len())
            .finish()
    }
}

impl Default for NetQueues {
    fn default() -> Self {
        Self::new()
    }
}

/// Non-blocking outbound handle passed to `SyncModule::on_tick(&mut TickCtx)`.
///
/// Never blocks the game thread: state queues drop the oldest queued state when saturated.
#[derive(Clone)]
pub struct OutboundSender {
    queues: Arc<NetQueues>,
}

impl OutboundSender {
    /// Queues a local `PlayerState` for immediate transmission on `mp-net` (drop-oldest on full).
    /// Returns `true` if queued without dropping an older state.
    pub fn send_player_state(&self, state: PlayerState) -> bool {
        self.send_player_state_at(state, Instant::now())
    }

    pub(crate) fn send_player_state_at(&self, state: PlayerState, sample: Instant) -> bool {
        let evicted = self
            .queues
            .outbound_states
            .push_at(sample, OutboundState::PlayerState(state));
        self.queues.wake_net();
        !evicted
    }

    /// Queues a local `PlayerPoseMsg` for immediate unreliable transmission on `mp-net`
    /// (drop-oldest on full; zero socket work on the game thread).
    /// Returns `true` if queued without dropping an older state.
    pub fn send_player_pose(&self, pose: PlayerPoseMsg) -> bool {
        self.send_player_pose_at(pose, Instant::now())
    }

    pub(crate) fn send_player_pose_at(&self, pose: PlayerPoseMsg, sample: Instant) -> bool {
        let evicted = self
            .queues
            .outbound_states
            .push_at(sample, OutboundState::PlayerPose(pose));
        self.queues.wake_net();
        !evicted
    }

    /// Queues a `VehicleState` for immediate transmission on `mp-net` (drop-oldest on full).
    /// Returns `true` if queued without dropping an older state.
    pub fn send_vehicle_state(&self, state: VehicleState) -> bool {
        self.send_vehicle_state_at(state, Instant::now())
    }

    pub(crate) fn send_vehicle_state_at(&self, state: VehicleState, sample: Instant) -> bool {
        let evicted = self
            .queues
            .outbound_states
            .push_at(sample, OutboundState::VehicleState(state));
        self.queues.wake_net();
        !evicted
    }

    /// Queues a compact traffic `EntityStateMsg` for transmission (drop-oldest on full).
    /// Returns `true` if queued without dropping an older state.
    pub fn send_entity_state(&self, msg: EntityStateMsg) -> bool {
        // NPC states give way: past half the queue they are skipped, so they never push a
        // player's own movement out (drop-oldest would evict it). The next 3 Hz update follows.
        let q = &self.queues.outbound_states;
        if q.len() * 2 >= q.capacity() {
            return false;
        }
        let evicted = self
            .queues
            .outbound_states
            .push_drop_oldest(OutboundState::EntityState(msg));
        self.queues.wake_net();
        !evicted
    }

    /// Queues a reliable ordered gameplay event. Returns `false` only if the bounded reliable
    /// outbound queue is completely saturated (never blocks).
    pub fn send_reliable_event(&self, payload: EventPayload) -> bool {
        let ok = self
            .queues
            .outbound_events
            .try_push(OutboundEvent::Reliable(payload))
            .is_ok();
        if ok {
            self.queues.wake_net();
        }
        ok
    }

    /// Asks `mp-net` to leave the session (sends `Bye(Leaving)`), for sync modules that must end
    /// the session themselves (e.g. the mission lock refusing a session started mid-mission).
    /// `mp-net` then reports `NetEvent::Disconnected`, so the session and the registry end
    /// normally and the control thread stops the in-process server if we were hosting.
    /// Returns `false` only if the outbound event queue is saturated.
    pub fn send_leave(&self) -> bool {
        let ok = self.queues.outbound_events.try_push(OutboundEvent::Leave).is_ok();
        if ok {
            self.queues.wake_net();
        }
        ok
    }

    /// Queues an `EntityAdmitRequest`. Returns `false` if the outbound event queue is full.
    pub fn send_entity_admit_request(&self, req: EntityAdmitRequest) -> bool {
        let ok = self
            .queues
            .outbound_events
            .try_push(OutboundEvent::EntityAdmitRequest(req))
            .is_ok();
        if ok {
            self.queues.wake_net();
        }
        ok
    }

    /// Queues a client `EntityDespawn` for one of our shared peds. Returns `false` if the
    /// outbound event queue is full.
    pub fn send_entity_despawn(&self, d: EntityDespawn) -> bool {
        let ok = self.queues.outbound_events.try_push(OutboundEvent::EntityDespawn(d)).is_ok();
        if ok {
            self.queues.wake_net();
        }
        ok
    }

    /// Current outbound queue depths `(events, states)`.
    pub fn queue_depths(&self) -> (usize, usize) {
        (
            self.queues.outbound_events.len(),
            self.queues.outbound_states.len(),
        )
    }

    /// Cumulative outbound drops due to backpressure.
    pub fn dropped_count(&self) -> u64 {
        self.queues.outbound_events.dropped_count() + self.queues.outbound_states.dropped_count()
    }
}

/// Configuration for [`NetClient::connect`].
#[derive(Clone, Debug)]
pub struct NetConfig {
    pub connect_timeout: Duration,
    pub lost_timeout: Duration,
    pub ping_interval: Duration,
    pub caps: u32,
    pub mp_version: String,
    /// Server password sent in `HELLO` (empty = none).
    pub password: String,
    pub queues: Option<Arc<NetQueues>>,
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            lost_timeout: DEFAULT_LOST_TIMEOUT,
            ping_interval: DEFAULT_PING_INTERVAL,
            caps: caps::ALL_V3,
            mp_version: MP_VERSION.to_owned(),
            password: String::new(),
            queues: None,
        }
    }
}

/// Running client connection handle owning the background `mp-net` worker thread.
pub struct NetClient {
    queues: Arc<NetQueues>,
    stop: Arc<AtomicBool>,
    leave_requested: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl NetClient {
    /// True once the `mp-net` worker thread has exited (disconnect, timeout, server gone, or a
    /// leave requested by a sync module). The control thread then releases this client.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Spawns the `mp-net` worker thread to connect to `target` as `player_name`.
    pub fn connect(
        target: JoinTarget,
        player_name: String,
        cfg: NetConfig,
        logger: Option<LogHandle>,
        profiler: Option<&'static MpProfiler>,
    ) -> Result<Self, String> {
        let queues = cfg.queues.clone().unwrap_or_else(|| Arc::new(NetQueues::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let leave_requested = Arc::new(AtomicBool::new(false));

        let q_bg = Arc::clone(&queues);
        let stop_bg = Arc::clone(&stop);
        let leave_bg = Arc::clone(&leave_requested);

        let thread = std::thread::Builder::new()
            .name("mp-net".into())
            .spawn(move || {
                run_net_thread(target, player_name, cfg, q_bg, stop_bg, leave_bg, logger, profiler);
            })
            .map_err(|e| format!("Could not start mp-net thread: {e}"))?;

        Ok(Self {
            queues,
            stop,
            leave_requested,
            thread: Some(thread),
        })
    }

    /// Returns the shared bounded queues for draining inbound messages or polling telemetry.
    pub fn queues(&self) -> &Arc<NetQueues> {
        &self.queues
    }

    /// Returns a cloneable non-blocking [`OutboundSender`].
    pub fn outbound_sender(&self) -> OutboundSender {
        self.queues.outbound_sender()
    }

    /// Signals a clean leave (`Bye(Leaving)`) and waits for `mp-net` to exit cleanly.
    pub fn leave(mut self) {
        self.leave_inner(true);
    }

    /// Clean leave that never blocks the caller: signals `Bye(Leaving)` now and lets a short-lived
    /// reaper thread wait for `mp-net` to exit. Used by the menu thread, which must stay
    /// responsive even when the old connection is stuck (e.g. still connecting to an address
    /// that does not answer).
    pub fn leave_in_background(self) {
        if self.is_finished() {
            self.leave();
            return;
        }
        self.leave_requested.store(true, Ordering::Release);
        let _ = self.queues.outbound_events.try_push(OutboundEvent::Leave);
        self.queues.wake_net();
        let spawned = std::thread::Builder::new()
            .name("mp-net-reaper".into())
            .spawn(move || self.leave());
        // If even a thread cannot be spawned, `Drop` of the moved client already signalled stop.
        drop(spawned);
    }

    /// Non-blocking stop signal safe under `DllMain` loader lock (does not join threads).
    pub fn signal_stop(&self) {
        self.leave_requested.store(true, Ordering::Release);
        let _ = self.queues.outbound_events.try_push(OutboundEvent::Leave);
        self.stop.store(true, Ordering::Release);
        self.queues.wake_net();
    }

    /// Clean shutdown with optional thread join.
    pub fn shutdown(mut self, join: bool) {
        self.leave_inner(join);
    }

    fn leave_inner(&mut self, join: bool) {
        self.leave_requested.store(true, Ordering::Release);
        let _ = self.queues.outbound_events.try_push(OutboundEvent::Leave);
        self.queues.wake_net();
        if !join {
            self.stop.store(true, Ordering::Release);
            self.queues.wake_net();
            return;
        }
        if let Some(h) = self.thread.take() {
            // Give `mp-net` a brief window to flush `Bye(Leaving)` before forcing stop.
            let deadline = Instant::now() + Duration::from_millis(250);
            while !h.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.stop.store(true, Ordering::Release);
            self.queues.wake_net();
            let _ = h.join();
        }
    }
}

impl Drop for NetClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.queues.wake_net();
    }
}

// ---------------------------------------------------------------------------
// Transport abstraction owned strictly by `mp-net`
// ---------------------------------------------------------------------------

enum Transport {
    Udp {
        sock: UdpSocket,
        readable: Option<Wake>,
        remote: SocketAddr,
    },
    Ws {
        client: WsClient,
        rx: Receiver<WsEvent>,
        ready: bool,
    },
}

impl Transport {
    fn open(target: &JoinTarget, cfg: &NetConfig, queues: &Arc<NetQueues>) -> Result<Self, String> {
        match target {
            JoinTarget::Udp { .. } => {
                let mut remote = target.resolve_udp_addr()?;
                if let SocketAddr::V6(v6) = remote && let Some(ip) = v6.ip().to_ipv4_mapped() {
                    remote = SocketAddr::from((ip, v6.port()));
                }
                let bind_addr = match remote.ip() {
                    IpAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
                    IpAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
                };
                let sock = UdpSocket::bind(bind_addr)
                    .map_err(|e| format!("UDP socket bind failed: {e}"))?;
                sock.set_nonblocking(true)
                    .map_err(|e| format!("UDP non-blocking setup failed: {e}"))?;
                // Select a stable route and kernel peer filter before sending HELLO.
                // No FD_READ registration until the server has echoed our nonce.
                sock.connect(remote).map_err(|e| format!("UDP route to {remote} failed: {e}"))?;
                let readable = None;
                Ok(Self::Udp { sock, remote, readable })
            }
            JoinTarget::Ws(ws_url) => {
                let timeout_ms = cfg
                    .connect_timeout
                    .as_millis()
                    .min(u128::from(u32::MAX)) as u32;
                let q_wake = Arc::clone(queues);
                let (client, rx) = WsClient::connect(ws_url.clone(), timeout_ms, move || {
                    q_wake.wake_net();
                })?;
                Ok(Self::Ws {
                    client,
                    rx,
                    ready: false,
                })
            }
        }
    }

    fn is_ready(&self) -> bool {
        match self {
            Self::Udp { .. } => true,
            Self::Ws { ready, .. } => *ready,
        }
    }

    fn is_udp(&self) -> bool {
        matches!(self, Self::Udp { .. })
    }

    fn send(&self, bytes: &[u8], queues: &NetQueues) -> bool {
        let ok = match self {
            Self::Udp { sock, .. } => sock.send(bytes).is_ok(),
            Self::Ws { client, ready, .. } => *ready && client.try_send(bytes),
        };
        if ok {
            queues.record_tx(bytes.len());
        }
        ok
    }

    fn shutdown(self) {
        if let Self::Ws { client, .. } = self {
            client.shutdown(true);
        }
    }
}

enum Phase {
    Connecting {
        started: Instant,
        next_hello: Instant,
        nonce: u32,
    },
    Connected {
        player_id: u16,
        session_token: u32,
        negotiated_caps: u32,
        last_rx: Instant,
        last_tx: Instant,
        next_ping_at: Instant,
        pending_ping: Option<(u32, Instant)>,
    },
}

/// Bound work in the rare case that the worker fell behind. Streams are interleaved,
/// so comparing adjacent queue entries would miss nearly every driving/pose update.
fn superseded(batch: &[(Instant, OutboundState)], now: Instant) -> [bool; OUTBOUND_STATE_CAPACITY] {
    let mut skip = [false; OUTBOUND_STATE_CAPACITY];
    if batch.len() < 2 || now.saturating_duration_since(batch[0].0) < Duration::from_millis(60) {
        return skip;
    }
    let mut next_player: Option<&PlayerState> = None;
    let mut next_vehicle = None;
    let mut keyframe = false;
    for (i, (at, item)) in batch.iter().enumerate().rev() {
        let stale = now.saturating_duration_since(*at) >= Duration::from_millis(60);
        skip[i] = match item {
            OutboundState::PlayerState(a) => {
                let redundant = next_player.is_some_and(|b| a.state_id == b.state_id
                    && a.flags == b.flags && a.shots == b.shots && a.model_hash == b.model_hash
                    && a.vehicle_net_id == b.vehicle_net_id && a.seat == b.seat);
                next_player = Some(a);
                stale && redundant
            }
            OutboundState::VehicleState(a) => {
                let redundant = next_vehicle == Some(a.net_id) && a.radio.is_none();
                next_vehicle = Some(a.net_id);
                stale && redundant
            }
            OutboundState::PlayerPose(p) => {
                let redundant = keyframe;
                keyframe |= p.flags & vicelink_mp_proto::pose_flag::KEYFRAME != 0;
                stale && redundant
            }
            OutboundState::EntityState(_) => false,
        };
    }
    skip
}

#[derive(Default)]
struct MovementWindow {
    tx: u32,
    rx: u32,
    fail: u32,
    max_queue: Duration,
    coalesced: u32,
    npc_skips: u32,
    peer_echo: Option<(u16, u64)>,
}

fn bye_reason_text(reason: ByeReason) -> String {
    match reason {
        ByeReason::Leaving => "Disconnected by server.".to_owned(),
        ByeReason::Timeout => "Connection timed out.".to_owned(),
        ByeReason::Kicked => "You were kicked from the server.".to_owned(),
        ByeReason::ServerShutdown => "The server shut down.".to_owned(),
        ByeReason::Error => "Disconnected due to server error.".to_owned(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_net_thread(
    target: JoinTarget,
    player_name: String,
    cfg: NetConfig,
    queues: Arc<NetQueues>,
    stop: Arc<AtomicBool>,
    leave_requested: Arc<AtomicBool>,
    logger: Option<LogHandle>,
    profiler: Option<&'static MpProfiler>,
) {
    if let Some(ref log) = logger {
        log.important(format!(
            "mp-net connecting to {} as '{}'",
            target.display(),
            player_name
        ));
    }

    let mut transport = match Transport::open(&target, &cfg, &queues) {
        Ok(t) => t,
        Err(err) => {
            if let Some(ref log) = logger {
                log.warn(format!("mp-net transport open failed: {err}"));
            }
            let _ = queues.inbound_events.try_push(NetEvent::Disconnected(err));
            return;
        }
    };

    let epoch = Instant::now();
    let mut reliable = ReliableChannel::new();
    let mut roster_asm = RosterAssembler::new();
    let mut next_ping_nonce = 1u32;
    let mut echo_origin: Option<Instant> = None;

    let now = Instant::now();
    let mut phase = Phase::Connecting {
        started: now,
        next_hello: now,
        nonce: next_nonce(),
    };
    let mut next_maint = now + MAINTENANCE_INTERVAL;

    let mut udp_buf = [0u8; MAX_PACKET_SIZE + 1];
    let mut out_ev_scratch: Vec<OutboundEvent> = Vec::with_capacity(32);
    let mut out_st_scratch: Vec<(Instant, OutboundState)> = Vec::with_capacity(OUTBOUND_STATE_CAPACITY);
    let mut stats = MovementWindow::default();
    let mut next_report = epoch + Duration::from_secs(5);

    let now_ms_of = |t: Instant| t.saturating_duration_since(epoch).as_millis() as u64;

    let mut attempts = 0u32;
    let mut sent = 0u32;
    let mut responses = 0u32;
    let mut malformed = 0u32;
    let mut stale_nonce = 0u32;
    let mut rx_errors = 0u32;
    if let Transport::Udp { sock, remote, .. } = &transport
        && let Some(log) = &logger
    {
        log.important(format!("[join] UDP {:?} -> {remote} handshake=poll", sock.local_addr()));
    }
    let mut packet_buf = Vec::with_capacity(MAX_PACKET_SIZE);
    let mut send_packet = |transport: &Transport,
                       reliable: &mut ReliableChannel,
                       payload: Payload,
                       now: Instant,
                       queues: &NetQueues|
     -> Option<usize> {
        let hdr = reliable.build_header(payload.packet_type(), now_ms_of(now));
        let pkt = Packet {
            header: hdr,
            payload,
        };
        if pkt.encode_into(&mut packet_buf).is_ok()
            && transport.send(&packet_buf, queues)
        {
            Some(packet_buf.len())
        } else {
            None
        }
    };

    let disconnect_and_exit = |reason: String, emit: bool| {
        if let Some(ref log) = logger {
            log.important(format!("mp-net disconnected: {reason}"));
        }
        if emit {
            // Ensure disconnect reason is always delivered even if inbound event queue was busy.
            queues
                .inbound_events
                .push_drop_oldest(NetEvent::Disconnected(reason));
        }
    };

    while !stop.load(Ordering::Acquire) {
        let iter_start = profiler.and_then(|p| p.is_enabled().then(Instant::now));
        let mut did_work = false;
        let now = Instant::now();

        // 1. Check leave request / outbound control commands first.
        out_ev_scratch.clear();
        let mut user_left = leave_requested.load(Ordering::Acquire);
        // A command accepted during a retry must survive until we have a player ID.
        let ev_n = if matches!(phase, Phase::Connected { .. }) {
            queues.outbound_events.drain_into(&mut out_ev_scratch, 64)
        } else {
            user_left |= !queues.outbound_events.is_empty()
                && queues.outbound_events.contains_where(|v| matches!(v, OutboundEvent::Leave));
            0
        };
        if ev_n > 0 {
            did_work = true;
            for cmd in out_ev_scratch.drain(..) {
                match cmd {
                    OutboundEvent::Leave => {
                        user_left = true;
                    }
                    OutboundEvent::Reliable(payload) => {
                        if let Phase::Connected {
                            player_id,
                            ref mut last_tx,
                            ..
                        } = phase
                        {
                            reliable.enqueue(player_id, payload);
                            for pkt in reliable.poll_send(now_ms_of(now)) {
                                if let Ok(bytes) = pkt.encode()
                                    && transport.send(&bytes, &queues)
                                {
                                    *last_tx = now;
                                }
                            }
                        }
                    }
                    OutboundEvent::EntityAdmitRequest(req) => {
                        if let Phase::Connected {
                            ref mut last_tx, ..
                        } = phase
                            && send_packet(
                                &transport,
                                &mut reliable,
                                Payload::EntityAdmitRequest(req),
                                now,
                                &queues,
                            )
                            .is_some()
                        {
                            *last_tx = now;
                        }
                    }
                    OutboundEvent::EntityDespawn(d) => {
                        if let Phase::Connected {
                            ref mut last_tx, ..
                        } = phase
                            && send_packet(&transport, &mut reliable, Payload::EntityDespawn(d), now, &queues)
                                .is_some()
                        {
                            *last_tx = now;
                        }
                    }
                }
            }
        }

        if user_left {
            if let Phase::Connected { session_token, .. } = phase {
                let bye = Payload::Bye(Bye {
                    reason: ByeReason::Leaving,
                    session_token,
                });
                let repeats = if transport.is_udp() { 2 } else { 1 };
                for _ in 0..repeats {
                    let _ = send_packet(&transport, &mut reliable, bye.clone(), now, &queues);
                }
            }
            if let Some(ref log) = logger {
                log.info("mp-net clean leave complete");
            }
            // A leave asked for by a sync module (not by the user / control thread) must still end
            // the session on the game thread, so report it like any other disconnect.
            if !leave_requested.load(Ordering::Acquire) {
                queues
                    .inbound_events
                    .push_drop_oldest(NetEvent::Disconnected("Left the session".into()));
            }
            break;
        }

        // 2. Drain outbound unreliable states when connected.
        if let Phase::Connected {
            player_id,
            negotiated_caps,
            ref mut last_tx,
            ..
        } = phase
        {
            out_st_scratch.clear();
            let st_n = queues.outbound_states.drain_timed_into(&mut out_st_scratch, OUTBOUND_STATE_CAPACITY);
            if st_n > 0 {
                did_work = true;
                // Never replay a long train of obsolete coordinates after worker starvation.
                // Keep discrete edges, ordered sparse poses, radio records and separate vehicles.
                let skip = superseded(&out_st_scratch, now);
                for (i, (captured, st)) in out_st_scratch.drain(..).enumerate() {
                    if skip[i] { stats.coalesced += 1; continue; }
                    match st {
                        OutboundState::PlayerState(state) => {
                            let payload =
                                Payload::PlayerState(PlayerStateMsg { player_id, state });
                            stats.max_queue = stats.max_queue.max(now.saturating_duration_since(captured));
                            if send_packet(&transport, &mut reliable, payload, captured, &queues).is_some() {
                                stats.tx += 1;
                                *last_tx = now;
                            } else {
                                stats.fail += 1;
                            }
                        }
                        OutboundState::PlayerPose(mut pose) => {
                            // Never send PacketType::PlayerPose to servers that did not negotiate PED_POSE.
                            if (negotiated_caps & caps::PED_POSE) == 0 {
                                continue;
                            }
                            pose.player_id = player_id;
                            if let Some(sent_bytes) = send_packet(
                                &transport,
                                &mut reliable,
                                Payload::PlayerPose(pose),
                                captured,
                                &queues,
                            ) {
                                queues.record_pose_tx(sent_bytes);
                                *last_tx = now;
                            }
                        }
                        OutboundState::VehicleState(mut vstate) => {
                            vstate.owner_id = player_id;
                            if send_packet(
                                &transport,
                                &mut reliable,
                                Payload::VehicleState(vstate),
                                captured,
                                &queues,
                            )
                            .is_some()
                            {
                                *last_tx = now;
                            }
                        }
                        OutboundState::EntityState(msg) => {
                            if send_packet(
                                &transport,
                                &mut reliable,
                                Payload::EntityState(msg),
                                captured,
                                &queues,
                            )
                            .is_some()
                            {
                                *last_tx = now;
                            }
                        }
                    }
                }
            }
            // Voice frames from the mp-voice thread, only to servers that negotiated VOICE.
            if (negotiated_caps & caps::VOICE) != 0 {
                while let Some(v) = crate::voice::take_outgoing() {
                    did_work = true;
                    if send_packet(&transport, &mut reliable, Payload::Voice(v), now, &queues).is_some() {
                        *last_tx = now;
                    }
                }
            }
        }

        // 3. Handshake HELLO transmissions while Connecting.
        if let Phase::Connecting {
            started,
            ref mut next_hello,
            nonce,
        } = phase
        {
            if now.saturating_duration_since(started) >= cfg.connect_timeout {
                let secs = cfg.connect_timeout.as_secs().max(1);
                if let Some(log) = &logger {
                    log.warn(format!("[join] timeout HELLO={sent}/{attempts} received={responses} malformed={malformed} stale_nonce={stale_nonce} rx_errors={rx_errors}"));
                }
                disconnect_and_exit(
                    format!("Connection timed out (no response after {secs} s)."),
                    true,
                );
                break;
            }
            if transport.is_ready() && now >= *next_hello {
                did_work = true;
                let hello = Payload::Hello(Hello {
                    nonce,
                    mp_version: cfg.mp_version.clone(),
                    player_name: player_name.clone(),
                    caps: cfg.caps,
                    password: cfg.password.clone(),
                });
                // Control path owns its bytes. Never feed HELLO into state coalescing.
                let header = reliable.build_header(hello.packet_type(), now_ms_of(now));
                let bytes = match (Packet { header, payload: hello }).encode() {
                    Ok(b) => b,
                    Err(e) => {
                        disconnect_and_exit(format!("Cannot encode HELLO: {e}"), true);
                        break;
                    }
                };
                attempts += 1;
                let result = match &transport {
                    Transport::Udp { sock, .. } => sock.send(&bytes).map(|n| {
                        queues.record_tx(n);
                        n == bytes.len()
                    }),
                    _ => Ok(transport.send(&bytes, &queues)),
                };
                let ok = matches!(result, Ok(true));
                sent += u32::from(ok);
                if (attempts == 1 || attempts % 10 == 0 || (!ok && attempts <= 3))
                    && let Some(log) = &logger
                {
                    log.important(format!("[join] HELLO attempt={attempts} sent={sent} result={result:?} received={responses}"));
                }
                *next_hello = now + if attempts <= 2 && transport.is_udp() {
                    Duration::from_millis(100)
                } else { HELLO_RESEND_INTERVAL };
            }
        }

        // 4. Receive inbound datagrams from UDP or WS transport.
        let mut terminal_disconnect: Option<String> = None;

        for _ in 0..128 {
            let maybe_datagram: Option<(Instant, std::borrow::Cow<'_, [u8]>)> = match &mut transport {
                Transport::Udp { sock, .. } => match sock.recv(&mut udp_buf) {
                    Ok(n) => {
                        // Connected UDP only accepts the selected peer IP and port.
                        if n <= MAX_PACKET_SIZE {
                            Some((Instant::now(), std::borrow::Cow::Borrowed(&udp_buf[..n])))
                        } else {
                            continue;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => None,
                    Err(e) => {
                        if matches!(phase, Phase::Connecting { .. }) {
                            rx_errors += 1;
                            if rx_errors == 1 && let Some(log) = &logger {
                                log.warn(format!("[join] UDP receive error: {e}"));
                            }
                        }
                        if e.kind() == ErrorKind::ConnectionReset { continue; }
                        None
                    }
                },
                Transport::Ws { rx, ready, .. } => match rx.try_recv() {
                    Ok(WsEvent::Connected) => {
                        *ready = true;
                        did_work = true;
                        if let Phase::Connecting {
                            ref mut next_hello, ..
                        } = phase
                        {
                            // Trigger immediate HELLO right after HTTP 101 upgrade.
                            *next_hello = Instant::now();
                        }
                        continue;
                    }
                    Ok(WsEvent::Datagram { received_at, bytes }) => Some((received_at, std::borrow::Cow::Owned(bytes))),
                    Ok(WsEvent::Closed(reason)) => {
                        terminal_disconnect = Some(reason);
                        break;
                    }
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        terminal_disconnect = Some("Tunnel transport closed.".to_owned());
                        break;
                    }
                },
            };

            let Some((rx_time, raw)) = maybe_datagram else {
                break;
            };
            did_work = true;
            queues.record_rx(raw.len());

            if matches!(phase, Phase::Connecting { .. }) { responses += 1; }
            let pkt = match Packet::decode(&raw) {
                Ok(p) => p,
                Err(DecodeError::VersionMismatch { found, expected }) => {
                    terminal_disconnect = Some(version_mismatch_message(expected, found));
                    break;
                }
                Err(e) => {
                    if matches!(phase, Phase::Connecting { .. }) {
                        malformed += 1;
                        if malformed == 1 && let Some(log) = &logger {
                            log.warn(format!("[join] invalid reply: {e}"));
                        }
                    }
                    continue;
                }
            };

            let rx_ms = now_ms_of(rx_time);

            match pkt.payload {
                Payload::Welcome(w) => {
                    if let Phase::Connecting { nonce, .. } = phase
                        && w.nonce == nonce
                    {
                        reliable.process_header(&pkt.header, rx_ms);
                        if let Transport::Udp { sock, readable, .. } = &mut transport {
                            *readable = queues.wake.as_ref().and_then(|_| Wake::attach(sock));
                            if let Some(log) = &logger {
                                log.important(format!("[join] WELCOME after {attempts} HELLO(s), event_rx={}", readable.is_some()));
                            }
                        }
                        let info = WelcomeInfo::from(w);
                        if let Some(ref log) = logger {
                            log.important(format!(
                                "mp-net connected: id={} server='{}' host='{}' max={}",
                                info.player_id, info.server_name, info.host_name, info.max_players
                            ));
                        }
                        let pid = info.player_id;
                        let tok = info.session_token;
                        let negotiated_caps = info.negotiated_caps;
                        queues
                            .inbound_events
                            .push_drop_oldest(NetEvent::Connected(info));

                        // Send an immediate Ping so RTT populates right away.
                        let pnonce = next_ping_nonce;
                        next_ping_nonce = (next_ping_nonce.wrapping_add(1) & 0x7fff_ffff).max(1);
                        let ping_pkt = Payload::Ping(Ping {
                            client_time_ms: rx_ms as u32,
                            nonce: pnonce,
                        });
                        let _ = send_packet(&transport, &mut reliable, ping_pkt, rx_time, &queues);

                        if negotiated_caps & caps::PEER_ECHO != 0 { echo_origin = Some(rx_time); }
                        phase = Phase::Connected {
                            player_id: pid,
                            session_token: tok,
                            negotiated_caps,
                            last_rx: rx_time,
                            last_tx: rx_time,
                            next_ping_at: rx_time + cfg.ping_interval,
                            pending_ping: Some((pnonce, rx_time)),
                        };
                    } else if matches!(phase, Phase::Connecting { .. }) {
                        stale_nonce += 1;
                    }
                }
                Payload::Refuse(refuse) => {
                    reliable.process_header(&pkt.header, rx_ms);
                    terminal_disconnect = Some(refuse.display_message().to_owned());
                    break;
                }
                Payload::Bye(bye) => {
                    if matches!(phase, Phase::Connected { .. }) {
                        reliable.process_header(&pkt.header, rx_ms);
                        terminal_disconnect = Some(bye_reason_text(bye.reason));
                        break;
                    }
                }
                Payload::Ping(ping) => {
                    if let Phase::Connected {
                        ref mut last_rx,
                        ref mut last_tx,
                        ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        let ts = rx_ms as u32;
                        let pong = Payload::Pong(Pong {
                            client_time_ms: ping.client_time_ms,
                            server_rx_ms: ts,
                            server_tx_ms: ts,
                            nonce: ping.nonce,
                        });
                        if send_packet(&transport, &mut reliable, pong, rx_time, &queues).is_some()
                        {
                            *last_tx = rx_time;
                        }
                    }
                }
                Payload::Pong(pong) => {
                    if let Phase::Connected {
                        ref mut last_rx,
                        ref mut pending_ping,
                        ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        if pong.nonce & 0xffff_0000 == vicelink_mp_proto::PEER_ECHO_TAG
                            && let Some(at) = echo_origin
                            && now_ms_of(at) as u32 == pong.client_time_ms
                            && rx_time.saturating_duration_since(at) < Duration::from_secs(2)
                        {
                            echo_origin = None;
                            let us = rx_time.saturating_duration_since(at).as_micros() as u64;
                            stats.peer_echo = Some((pong.nonce as u16, us));
                            #[cfg(test)]
                            queues.peer_echo_us.store(us, Ordering::Relaxed);
                        } else if let Some((expected_nonce, _)) = *pending_ping
                            && expected_nonce == pong.nonce
                        {
                            *pending_ping = None;
                            let sample = pong.compute_sample(rx_ms as u32);
                            let _ = queues.inbound_events.try_push(NetEvent::RttUpdated {
                                rtt_ms: sample.rtt_ms,
                                clock_offset_ms: sample.clock_offset_ms,
                            });
                        }
                    }
                }
                Payload::AckOnly => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                    }
                }
                Payload::ReliableEvents(msg) => {
                    if let Phase::Connected {
                        ref mut last_rx,
                        ref mut last_tx,
                        ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        let delivered = reliable.on_receive(&pkt.header, &msg.events, rx_ms);
                        for ev in delivered {
                            if let Some(sev) = decode_session_event(&ev) {
                                match sev {
                                    SessionEvent::PlayerJoined { player_id, name } => {
                                        let _ = queues.inbound_events.try_push(
                                            NetEvent::PlayerJoined { player_id, name },
                                        );
                                    }
                                    SessionEvent::PlayerLeft {
                                        player_id,
                                        name,
                                        reason,
                                    } => {
                                        let _ = queues.inbound_events.try_push(
                                            NetEvent::PlayerLeft {
                                                player_id,
                                                name,
                                                reason,
                                            },
                                        );
                                    }
                                    SessionEvent::RosterPart {
                                        generation,
                                        part,
                                        parts,
                                        entries,
                                    } => {
                                        if let Some(full) =
                                            roster_asm.push(generation, part, parts, entries)
                                        {
                                            let players: Vec<RosterPlayer> =
                                                full.into_iter().map(RosterPlayer::from).collect();
                                            let _ = queues
                                                .inbound_events
                                                .try_push(NetEvent::RosterUpdated(players));
                                        }
                                    }
                                    other => {
                                        let _ = queues.inbound_events.try_push(NetEvent::ServerNotice(other));
                                    }
                                }
                            } else {
                                let _ = queues
                                    .inbound_events
                                    .try_push(NetEvent::Message(InboundMsg::ReliableEvent(ev)));
                            }
                        }
                        // Acknowledge reliable events promptly so server stops retransmitting.
                        if let Some(ack_pkt) = reliable.poll_ack_packet(rx_ms)
                            && let Ok(bytes) = ack_pkt.encode()
                            && transport.send(&bytes, &queues)
                        {
                            *last_tx = rx_time;
                        }
                    }
                }
                // Relayed unreliable states: header.seq belongs to the remote player, NOT the
                // server's ReliableChannel, so do NOT pass header to `reliable.process_header`.
                Payload::PlayerState(msg) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        stats.rx += 1;
                        queues.inbound_states.push_at(rx_time, InboundMsg::PlayerState {
                            seq: pkt.header.seq,
                            timestamp_ms: pkt.header.timestamp_ms,
                            msg,
                        });
                    }
                }
                Payload::Voice(msg) => {
                    if let Phase::Connected { ref mut last_rx, .. } = phase {
                        *last_rx = rx_time;
                        crate::voice::on_incoming(&msg);
                    }
                }
                Payload::PlayerPose(msg) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        queues.record_pose_rx(raw.len());
                        queues.inbound_states.push_at(rx_time, InboundMsg::PlayerPose {
                            seq: pkt.header.seq,
                            timestamp_ms: pkt.header.timestamp_ms,
                            msg,
                        });
                    }
                }
                Payload::VehicleState(state) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        queues.inbound_states.push_at(rx_time, InboundMsg::VehicleState {
                            seq: pkt.header.seq,
                            timestamp_ms: pkt.header.timestamp_ms,
                            state,
                        });
                    }
                }
                Payload::EntityState(msg) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        if queues.inbound_states.len() * 2 >= queues.inbound_states.capacity() {
                            stats.npc_skips += 1;
                            continue;
                        }
                        queues.inbound_states.push_at(rx_time, InboundMsg::EntityState {
                            seq: pkt.header.seq,
                            timestamp_ms: pkt.header.timestamp_ms,
                            msg,
                        });
                    }
                }
                Payload::EntityAdmitted(m) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        let _ = queues
                            .inbound_events
                            .try_push(NetEvent::Message(InboundMsg::EntityAdmitted(m)));
                    }
                }
                Payload::EntityOwnerChange(m) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        let _ = queues
                            .inbound_events
                            .try_push(NetEvent::Message(InboundMsg::EntityOwnerChange(m)));
                    }
                }
                Payload::EntityDespawn(m) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        let _ = queues
                            .inbound_events
                            .try_push(NetEvent::Message(InboundMsg::EntityDespawn(m)));
                    }
                }
                Payload::EntityListDigest(m) => {
                    if let Phase::Connected {
                        ref mut last_rx, ..
                    } = phase
                    {
                        *last_rx = rx_time;
                        reliable.process_header(&pkt.header, rx_ms);
                        let _ = queues
                            .inbound_events
                            .try_push(NetEvent::Message(InboundMsg::EntityListDigest(m)));
                    }
                }
                // Client ignores client-only or unconnected query packets.
                Payload::Hello(_)
                | Payload::InfoRequest(_)
                | Payload::InfoResponse(_)
                | Payload::EntityAdmitRequest(_) => {}
            }
        }

        if let Some(reason) = terminal_disconnect {
            disconnect_and_exit(reason, true);
            break;
        }

        // 5. Periodic maintenance: reliable resends, delayed ACKs, client pings, lost-conn check.
        let now_after = Instant::now();
        if now_after >= next_maint {
            next_maint = now_after + MAINTENANCE_INTERVAL;
            if now_after >= next_report {
                if let Some(log) = &logger {
                    if let Some((id, us)) = stats.peer_echo {
                        log.info(format!("[sync-echo] peer={id} worker_roundtrip_ms={:.2}", us as f64 / 1000.0));
                    }
                    log.info(format!(
                        "[sync-net] window_ms={} player_tx={} player_rx={} tx_fail={} max_tx_queue_us={} coalesced={} npc_skips={} state_drops_total={}/{}",
                        5000 + now_after.duration_since(next_report).as_millis(), stats.tx, stats.rx,
                        stats.fail, stats.max_queue.as_micros(), stats.coalesced, stats.npc_skips,
                        queues.inbound_states.dropped_count(), queues.outbound_states.dropped_count()));
                }
                stats = MovementWindow::default();
                next_report = now_after + Duration::from_secs(5);
            }
            if let Phase::Connected {
                last_rx,
                ref mut last_tx,
                negotiated_caps,
                ref mut next_ping_at,
                ref mut pending_ping,
                ..
            } = phase
            {
                if now_after.saturating_duration_since(last_rx) >= cfg.lost_timeout {
                    let secs = cfg.lost_timeout.as_secs().max(1);
                    disconnect_and_exit(
                        format!("Lost connection to server (no response for {secs} s)."),
                        true,
                    );
                    break;
                }

                let ms = now_ms_of(now_after);
                let resends = reliable.poll_send(ms);
                if !resends.is_empty() {
                    did_work = true;
                    for pkt in resends {
                        if let Ok(bytes) = pkt.encode()
                            && transport.send(&bytes, &queues)
                        {
                            *last_tx = now_after;
                        }
                    }
                }

                if now_after >= *next_ping_at {
                    did_work = true;
                    let pnonce = next_ping_nonce;
                    next_ping_nonce = (next_ping_nonce.wrapping_add(1) & 0x7fff_ffff).max(1);
                    let ping = Payload::Ping(Ping {
                        client_time_ms: ms as u32,
                        nonce: pnonce,
                    });
                    if send_packet(&transport, &mut reliable, ping, now_after, &queues).is_some() {
                        *last_tx = now_after;
                        *pending_ping = Some((pnonce, now_after));
                        if negotiated_caps & caps::PEER_ECHO != 0 { echo_origin = Some(now_after); }
                    }
                    *next_ping_at = now_after + cfg.ping_interval;
                }

                if reliable.needs_ack()
                    && now_after.saturating_duration_since(*last_tx) >= DELAYED_ACK_MAX
                    && let Some(ack_pkt) = reliable.poll_ack_packet(ms)
                    && let Ok(bytes) = ack_pkt.encode()
                    && transport.send(&bytes, &queues)
                {
                    did_work = true;
                    *last_tx = now_after;
                }
            }
        }

        if let (Some(prof), Some(t0)) = (profiler, iter_start)
            && did_work
        {
            let us = t0.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
            prof.record_net_worker_us(us);
        }

        if !did_work {
            let signalled = match (&transport, &queues.wake) {
                (Transport::Udp { sock, readable: Some(rx), .. }, Some(work)) => rx.wait(sock, work),
                _ => false,
            };
            if !signalled { queues.wait_briefly(NET_WAIT_SLICE); }
        }
    }

    transport.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicelink_mp_proto::{BoneRotation, pose_flag};
    use vicelink_mp_server::{Config as ServerConfig, start as start_server};
    use std::sync::atomic::AtomicU16;

    #[test]
    fn npc_states_never_push_player_movement_out_of_the_queue() {
        let q = Arc::new(NetQueues::with_capacities(4, 4, 4, 4));
        let out = OutboundSender { queues: q.clone() };
        assert!(out.send_entity_state(EntityStateMsg { entries: Vec::new() }));
        assert!(out.send_player_state(PlayerState::default()));
        assert!(!out.send_entity_state(EntityStateMsg { entries: Vec::new() }), "half full: NPC state skipped");
        assert_eq!(q.outbound_states.len(), 2);
        assert_eq!(q.outbound_states.dropped_count(), 0, "nothing evicted");
    }

    static NET_TEST_PORT_CURSOR: AtomicU16 = AtomicU16::new(10);

    include!("udp_lab.rs");
    include!("connect_lab.rs");

    fn alloc_net_test_port() -> u16 {
        let Ok(base_s) = std::env::var("HANGAR_PORT_BASE") else {
            return 0;
        };
        let Ok(base) = base_s.parse::<u16>() else {
            return 0;
        };
        let count = std::env::var("HANGAR_PORT_COUNT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&c| c > 0)
            .unwrap_or(20);
        let offset = NET_TEST_PORT_CURSOR.fetch_add(1, Ordering::Relaxed) % count;
        base + offset
    }

    fn wait_connected(queues: &NetQueues, timeout: Duration) -> WelcomeInfo {
        let deadline = Instant::now() + timeout;
        let mut scratch = Vec::new();
        while Instant::now() < deadline {
            scratch.clear();
            queues.inbound_events.drain_into(&mut scratch, 32);
            for ev in scratch.drain(..) {
                if let NetEvent::Connected(info) = ev {
                    return info;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for NetEvent::Connected");
    }

    #[test]
    fn player_pose_queues_drop_oldest_without_blocking() {
        let queues = Arc::new(NetQueues::with_capacities(4, 4, 4, 4));
        let outbound = queues.outbound_sender();

        let t0 = Instant::now();
        for seq in 0..20u16 {
            let pose = PlayerPoseMsg {
                pose_seq: seq,
                sender_timestamp_ms: u32::from(seq) * 33,
                flags: pose_flag::DELTA,
                bones: vec![BoneRotation::new(seq % 64, [0.0, 0.0, 0.0, 1.0])],
                ..PlayerPoseMsg::default()
            };
            let no_drop = outbound.send_player_pose(pose);
            assert_eq!(no_drop, seq < 4);
        }
        assert!(t0.elapsed() < Duration::from_millis(50));
        assert_eq!(queues.outbound_states.len(), 4);
        assert_eq!(queues.outbound_states.dropped_count(), 16);

        let mut out_drained = Vec::with_capacity(8);
        queues.outbound_states.drain_into(&mut out_drained, 8);
        let out_seqs: Vec<u16> = out_drained
            .into_iter()
            .map(|s| match s {
                OutboundState::PlayerPose(p) => p.pose_seq,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(out_seqs, vec![16, 17, 18, 19]);

        for seq in 0..20u16 {
            let evicted = queues.inbound_states.push_drop_oldest(InboundMsg::PlayerPose {
                seq,
                timestamp_ms: u32::from(seq) * 33,
                msg: PlayerPoseMsg {
                    player_id: 2,
                    pose_seq: seq,
                    ..PlayerPoseMsg::default()
                },
            });
            assert_eq!(evicted, seq >= 4);
        }
        assert_eq!(queues.inbound_states.len(), 4);
        assert_eq!(queues.inbound_states.dropped_count(), 16);

        let mut in_drained = Vec::with_capacity(8);
        queues.inbound_states.drain_into(&mut in_drained, 8);
        let in_seqs: Vec<u16> = in_drained
            .into_iter()
            .map(|m| match m {
                InboundMsg::PlayerPose { msg, .. } => msg.pose_seq,
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(in_seqs, vec![16, 17, 18, 19]);
    }

    #[test]
    fn player_pose_net_client_roundtrip_updates_profiler_counters() {
        let server = start_server(ServerConfig {
            name: "Net Pose Lab".into(),
            port: alloc_net_test_port(),
            max_players: 4,
            ..ServerConfig::default()
        })
        .expect("start mp-server");
        let target = JoinTarget::Udp {
            host: "127.0.0.1".into(),
            port: server.port(),
            display: format!("127.0.0.1:{}", server.port()),
        };

        let alice = NetClient::connect(target.clone(), "Alice".into(), NetConfig::default(), None, None)
            .expect("connect Alice");
        let bob = NetClient::connect(target, "Bob".into(), NetConfig::default(), None, None)
            .expect("connect Bob");

        let w_alice = wait_connected(alice.queues(), Duration::from_secs(2));
        let w_bob = wait_connected(bob.queues(), Duration::from_secs(2));
        assert_ne!(w_alice.negotiated_caps & caps::PED_POSE, 0);
        assert_ne!(w_bob.negotiated_caps & caps::PED_POSE, 0);

        let pose = PlayerPoseMsg {
            player_id: 0,
            pose_seq: 7,
            sender_timestamp_ms: 4242,
            model_hash: 0xFBF1_DAE4_1545_B75D,
            bone_set_id: 0x560,
            flags: pose_flag::KEYFRAME,
            bones: (0..155u16)
                .map(|i| BoneRotation::new(i, [0.0, 0.0, 0.0, 1.0]))
                .collect(),
            ..PlayerPoseMsg::default()
        };
        let expected_wire_bytes = pose.wire_packet_size() as u64;
        assert!(alice.outbound_sender().send_player_pose(pose));

        let mut received = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut scratch = Vec::new();
        while Instant::now() < deadline && received.is_none() {
            scratch.clear();
            bob.queues().inbound_states.drain_into(&mut scratch, 32);
            for msg in scratch.drain(..) {
                if let InboundMsg::PlayerPose { msg: p, .. } = msg {
                    received = Some(p);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let got = received.expect("Bob did not receive Alice's PlayerPose via mp-net");
        assert_eq!(got.player_id, w_alice.player_id);
        assert_eq!(got.pose_seq, 7);
        assert_eq!(got.sender_timestamp_ms, 4242);
        assert_eq!(got.bones.len(), 155);

        let alice_stats = alice.queues().stats_snapshot();
        assert_eq!(alice_stats.poses_out, 1);
        assert_eq!(alice_stats.pose_bytes_out, expected_wire_bytes);
        assert_eq!(alice_stats.poses_in, 0);

        let bob_stats = bob.queues().stats_snapshot();
        assert_eq!(bob_stats.poses_in, 1);
        assert_eq!(bob_stats.pose_bytes_in, expected_wire_bytes);
        assert_eq!(bob_stats.poses_out, 0);

        alice.leave();
        bob.leave();
        server.stop().unwrap();
    }

    #[test]
    fn player_pose_outbound_suppressed_when_server_lacks_ped_pose_cap() {
        let server = start_server(ServerConfig {
            name: "Legacy No-Pose Server".into(),
            port: alloc_net_test_port(),
            max_players: 4,
            server_caps: caps::ALL_V3 & !caps::PED_POSE,
            ..ServerConfig::default()
        })
        .expect("start legacy mp-server");
        let target = JoinTarget::Udp {
            host: "127.0.0.1".into(),
            port: server.port(),
            display: format!("127.0.0.1:{}", server.port()),
        };

        let alice = NetClient::connect(target, "Alice".into(), NetConfig::default(), None, None)
            .expect("connect Alice");
        let w_alice = wait_connected(alice.queues(), Duration::from_secs(2));
        assert_eq!(w_alice.negotiated_caps & caps::PED_POSE, 0);

        assert!(alice.outbound_sender().send_player_pose(PlayerPoseMsg {
            pose_seq: 1,
            flags: pose_flag::KEYFRAME,
            bones: vec![BoneRotation::new(0, [0.0, 0.0, 0.0, 1.0])],
            ..PlayerPoseMsg::default()
        }));
        std::thread::sleep(Duration::from_millis(50));

        let stats = alice.queues().stats_snapshot();
        assert_eq!(stats.poses_out, 0, "must not transmit PlayerPose without PED_POSE cap");
        assert_eq!(stats.pose_bytes_out, 0);

        alice.leave();
        server.stop().unwrap();
    }
}

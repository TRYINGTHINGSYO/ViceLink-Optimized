# ViceLink change inventory

Current base is NextMP main `c722d07` (0.16.0). Both beta.10 snapshots start from `9093ad3`. The two builds overlap. Build 2 includes the playback changes from Build 1.

| Revision | Preserved work and disposition |
|---|---|
| `archive/sync-build-1` | Recovered 22 Rust and Cargo changes from the original source ZIP, plus the stock comparison test patch and timing CSV. Superseded for joins. |
| `optimized-beta.10` and `archive/sync-build-2` | Original `6c9745e` preserved. The second ZIP adds or changes six files in the server, net worker, queue, handshake lab and runtime. The public branch also splits two synthetic URL strings in tests and adds documentation. |
| `archive/0.14.0-port` and `fix/join-and-sync` | Existing port `7ad1adc` carries both builds. Reuses newer upstream behavior and reserves bit 17 for PEER_ECHO so the ECONOMY bit remains intact. No protocol version bump. |
| `v0.14.0-opt.1` | Marks the modified runtime and credit, remaps local compiler paths, updates example addresses and aligns the vehicle relay test with real client IDs. |

## 0.16.0 integration

This build combines optimized joins, event-driven UDP and queue handling with upstream distance-based relaying, vehicle handoff hysteresis, UI updates and server restart notices. Peer echo now negotiates bit 18 because upstream uses bit 17. Keep all participants on matching versions. The player track uses the upstream median clock and motion-only cadence estimate with the fork's 16–125 ms buffer, Hermite interpolation and 80–160 ms velocity fade.

The 0.14.0 player track used a minimum-transit clock and an arrival variation filter. Running those alongside the upstream median clock would double-correct timestamps. They remain on the 0.14.0 release branch. The new track uses the upstream 64-sample window and percentile estimator for jitter. The first combined build let the entire measured interval contribute to the buffer. At 18 FPS this produced 53.58 ms P95 age with an 8 ms link and failed the 40 ms overhead target. The optimized 40 ms cap on the interval term is retained. Timing tests exercise the custom buffer and fade bounds alongside the upstream idle, burst and offset checks. In the server relay, per-recipient throttling happens before transferring the buffer to a single recipient. The peer echo regression checks the capability mask. The invite-address fixture in mp-server/src/main.rs uses a documentation range.

## Custom implementation

- **Join.** Stock and Build 1 could remove reliable commands before WELCOME and miss HELLO errors. Build 2 connects UDP to the selected endpoint, separates control encoding, retries HELLO at 100 ms twice then 250 ms, keeps the nonce and authentication checks, and waits for acceptance before consuming commands. Leave remains responsive. The historical two-PC timeout has no confirmed root cause.
- **Network.** `mp/src/net/{mod,queue,wake}.rs` combine outbound work with Winsock read readiness after acceptance and bounded polling during join. Reusable wire buffers, tagged timing, short backlog handling and drop counters reduce stale traffic. `mp/Cargo.toml` enables Windows API features. `mp-server/src/{lib,server}.rs` handle relay buffer reuse, diagnostics and probe routing. `crates/vicelink-mp-proto/src/{lib,wire}.rs` add negotiated capability, tagged echo and encode-into support.
- **Latency.** Exactly two participating peers and a capable relay are required. A tagged round trip uses one worker clock and is distinct from server ping. One outstanding probe per origin, at most once per second. No clock-sync substitution.
- **Dispatch.** `mp/src/{driver,session,host}.rs` preserve timestamps, reuse session snapshots and bound per-tick work. Compact the newest eight player samples and two per owned vehicle under backlog. Filter stale sequences and preserve ordered pose, radio and event dependencies. Prioritize motion under budget exhaustion, including the closest remote copy. Extra game-thread work is a trade-off. Direct sessions advertise a 60 Hz ceiling and tunnels 30 Hz.
- **Playback.** `mp/src/sync/mod.rs` skips missed send slots without drift. `players.rs`, `players/pose.rs` and `players/track.rs` preserve idle transitions and discrete edges, tolerate missing optional reads, handle same-time bursts, adapt delay over 16–125 ms, use Hermite curves, short-arc heading and aim blending. Prediction fades between 80 and 160 ms and stops, with bounded corrections and discontinuity handling. Missing valid positions or game ticks still stalls movement.
- **Vehicles.** `mp/src/sync/vehicles.rs` timestamps capture and dispatch, estimates both relay legs from the roster, caps the one-way estimate at 100 ms and reuses the priority list. No changes to server ownership rules.
- **Testing.** `mp/src/lib.rs` wires in the harnesses. `sync_bench.rs`, `sync_guards.rs`, `net/udp_lab.rs`, `net/connect_lab.rs` and `sync/vehicles/timing_lab.rs` exercise jitter, reordering, loss, idle wakeup, budget starvation, buffer reuse, pose dependencies, driving, aircraft and two workers with a local server. `mp-server/tests/integration.rs` now uses a sender-prefixed vehicle ID and retains the 5 ms assertions. In 0.14.0 a missed vehicle relay occurred during an earlier run. A zero prefix can also be accepted, so the fixture change does not establish the cause. In six isolated repetitions per binary, the previous fixture passed six and the current fixture passed five. One new run missed the first player update. Both full runs of the final suite passed. Keep the timing and delivery assertions enabled.
- **Publication.** `mp/src/runtime.rs` identifies the build. `master/src/model.rs` and `mp/src/master.rs` split synthetic malformed URLs. Config, HTTP, heartbeat and session tests use documentation ranges. Master deployment examples require an operator-selected PROXY_SUBNET instead of a fixed local subnet. No live service changes.

## Historical measurements

Beta.10 synthetic movement used 30-second trajectories with two seconds of warmup. At 8 ms constant one-way delay, median age went from 131.59 to 24.00 ms at 50 → 18 FPS and 119.79 to 40.49 ms at 18 → 50 FPS. Over a two-second blackout the shorter prediction horizon raised P95 age from 377.03 to 487.03 ms. Constant motion simulations measured maximum projected road error of 1.112 → 0.029 m and aircraft error of 2.241 → 0.045 m. Neither run measures rendered motion or collisions.

With 12 ms synthetic guest delay each way, real local UDP worker-to-consumer medians in ms were 20.47 / 20.18 stock, 13.28 / 13.31 Build 1 and 13.50 / 13.49 Build 2. Build 2 delivered 158 samples. Simulated peer RTT was 25.88–26.05 ms. The Build 2 loss lab dropped the first HELLO and WELCOME and delivered queued chat. Tests on local interfaces never crossed a physical network.

Original DLL SHA-256 prefixes are `7354789a8badeb0` (Build 1), `7a15199ce0183cd` (Build 2) and `6038e1f3488aa0d` (stock beta.10). The physical-comparison kit, capture helpers, raw network data and private logs remain outside the repository. A capture alone does not verify gameplay latency.

Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples

## All files changed against upstream

The maintainer script handles builds, validation, packaging, SHA-256 checks, staging and upstream comparisons. The workflow runs release checks for pushes and pull requests. Templates and guides cover contributions and rollback. Recheck this list with `git diff --name-only upstream-clean HEAD` when updating the baseline.

- `.github/ISSUE_TEMPLATE/optimized.md`
- `.github/PULL_REQUEST_TEMPLATE.md`
- `.github/workflows/windows.yml`
- `CHANGELOG.md`
- `CONTRIBUTING.md`
- `DEVELOPMENT.md`
- `INSTALL.md`
- `INVENTORY.md`
- `README.md`
- `crates/vicelink-mp-proto/src/lib.rs`
- `crates/vicelink-mp-proto/src/wire.rs`
- `maintenance/project.py`
- `maintenance/version.txt`
- `master/deploy/Dockerfile`
- `master/deploy/README.md`
- `master/deploy/docker-compose.yml`
- `master/src/config.rs`
- `master/src/http.rs`
- `master/src/model.rs`
- `mp-server/src/heartbeat.rs`
- `mp-server/src/lib.rs`
- `mp-server/src/main.rs`
- `mp-server/src/server.rs`
- `mp-server/tests/integration.rs`
- `mp/Cargo.toml`
- `mp/src/config.rs`
- `mp/src/driver.rs`
- `mp/src/host.rs`
- `mp/src/lib.rs`
- `mp/src/master.rs`
- `mp/src/net/connect_lab.rs`
- `mp/src/net/mod.rs`
- `mp/src/net/queue.rs`
- `mp/src/net/udp_lab.rs`
- `mp/src/net/wake.rs`
- `mp/src/runtime.rs`
- `mp/src/session.rs`
- `mp/src/sync/mod.rs`
- `mp/src/sync/players.rs`
- `mp/src/sync/players/pose.rs`
- `mp/src/sync/players/track.rs`
- `mp/src/sync/vehicles.rs`
- `mp/src/sync/vehicles/timing_lab.rs`
- `mp/src/sync_bench.rs`
- `mp/src/sync_guards.rs`

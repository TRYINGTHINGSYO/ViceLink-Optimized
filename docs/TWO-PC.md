# Same-LAN two-PC join and relay check

Use two disposable installations on a private LAN. Record game, loader, DLL hash and server revision.
Keep both peers on identical versions. Test stock 0.16.0 first, then the candidate. Repeat with host roles reversed.
Disable public listing and tunneling. Keep firewall protections in place. Record the actual connection path.
Use synchronized clocks, reset logs and record the test ID on both machines.

1. For each pair, run ten cold joins and ten reconnects. Measure join request to welcome and first remote pose separately. Record timed-out trials in the denominator.
2. Drive together at close range for two minutes. Change vehicle appearance, have the guest leave and rejoin, check cached appearance and make another live change. Record stale state and recovery time.
3. In a separate run disconnect the guest network for two seconds and restore it. Record whether rejoin is needed. Stop if the game hangs.
4. Record trial, version, roles, FPS, RTT, retries, timeout phase, median and p95 successful join times, and missing updates. Redact addresses, player names and tokens. Compare identical routes and distances. Distance thinning is distinct from packet loss.

The automated replay uses simulated time and drops a welcome. It measures server dispatch only.
Run cargo test --release --locked -p vicelink-mp-server --test relay_replay -- --nocapture.
For comparison place the identical test file in a clean upstream-clean export. No production edits are needed.

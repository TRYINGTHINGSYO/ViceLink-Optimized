# ViceLink Optimized

**v0.16.0-opt.1 · Experimental · Windows x64**

Modified by TRYINGTHINGSYO from [NextMP and the Vice Link contributors](https://git.gtahub.st/NextMP/ViceLink) at `c722d07`.

Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples

A multiplayer mod for GTA VI with a modified UDP worker, movement playback and embedded server. This build targets **0.16.0, protocol 4** on Xbox Series game build **1.0.2.1** under LarpCity or VODKA. Match versions across the session.

[**Download the experimental update**](https://github.com/TRYINGTHINGSYO/ViceLink-Optimized/releases/tag/v0.16.0-opt.1) · [Install and roll back](INSTALL.md) · [All releases](https://github.com/TRYINGTHINGSYO/ViceLink-Optimized/releases) · [File inventory](INVENTORY.md) · [Changelog](CHANGELOG.md)

![Upstream ViceLink preview](docs/brand/vice-link-banner.png)

## Custom changes

This build combines optimized joins, event-driven UDP and queue handling with upstream distance-based relaying, vehicle handoff hysteresis, UI updates and server restart notices. Peer echo now negotiates bit 18 because upstream uses bit 17. Keep all participants on matching versions. The player track uses the upstream median clock and motion-only cadence estimate with the fork's 16–125 ms buffer, Hermite interpolation and 80–160 ms velocity fade.

- Queue reliable events through WELCOME, retry early HELLOs and record join errors. Use socket readiness and outbound work events after the handshake.
- Reuse encoding buffers, relay payloads and snapshots. Preserve capture and arrival timestamps. Compact stale movement independently per player and vehicle while keeping ordered events and dependent poses.
- Prioritize player and vehicle updates under frame pressure. Schedule fresh samples up to 60 Hz on direct sessions or 30 Hz in tunnel mode. Retain valid positions when optional input fails.
- Adapt playback delay to cadence and jitter, interpolate positions and heading, cap prediction and smooth corrections. Use both relay legs for vehicles and measure optional peer RTT in negotiated two-player sessions.
- Exercise loss, handshake recovery, stalls, movement and driving with synthetic traces and real local sockets.

## Installation

Use a separate working 0.16.0 setup. Stop all clients and back up the DLL and data. Replace only mods/ViceLink.dll on each test PC. Keep the original beta.10 installation intact.

## Measurements and limitations

Historical **beta.10** tests used synthetic movement and loopback UDP. With 8 ms one-way delay and 50 → 18 FPS, median position age was 131.59 ms on stock and 24.00 ms on Build 1. With 12 ms injected one-way delay, median host-to-guest worker time was 20.47 ms stock, 13.28 ms Build 1 and 13.50 ms Build 2. These endpoints exclude rendering. During a two-second blackout, Build 1's bounded prediction increased P95 age from 377.03 ms to 487.03 ms. [Method and trade-offs](INVENTORY.md).

In 0.14.0, a local three-client relay test intermittently missed packets during repeated runs. Both full release suites passed after updating the fixture. Two-PC join timeouts remain unconfirmed. Prioritizing movement can add game-thread work. No measured live latency improvement is claimed for 0.16.0.

## Build from source

Install Python 3.11+, Git and Visual Studio 2022 with Desktop development with C++ and a Windows SDK. Install stable Rust for x86_64-pc-windows-msvc and Node.js 22+. Cargo uses the pinned lockfile.

```powershell
python maintenance/project.py build
python maintenance/project.py test
```

## Next checks and contributions

Priorities are synchronized two-PC recordings, controlled loss and jitter, low-FPS join recovery and vehicle ownership handoff. Compare direct UDP and tunnel mode separately.

Start a focused branch from develop. Include reproducible tests and separate simulator evidence from gameplay observations. Follow the [development guide](DEVELOPMENT.md) and [contribution guidelines](CONTRIBUTING.md). Keep game content, settings and raw connection logs out of submissions.

[Upstream documentation](https://git.gtahub.st/NextMP/ViceLink) · [License](LICENSE) · [Additional terms](LICENSE-ATTRIBUTION.md) · [Notices](NOTICE.md) · [Authors](AUTHORS.md)

Unofficial community modification. Use your own copy of the game. No affiliation with Rockstar Games or Take-Two Interactive.


## Credits & license

- **[GotTwoApples](https://github.com/TideOPL/GotTwoApples)** by **TideOPL** and **Andy** ([AUTHORS.md](AUTHORS.md)): Vice Link is built from their development version. Thank you!
- **[menyoo-dx12](https://github.com/joeplenty/menyoo-dx12)** by **joeplenty**: parts of the game layer (MIT).
- **[VISE](https://github.com/letilav0/VISE)** by **letilav0**: natives research (MIT).
- **[Kerosene](https://github.com/ACDevkit/Kerosene)** by ACDevkit and contributors: the character list and the body-switch technique (MIT).
- **SparkIV** by **reditec** and contributors: the readers for the game's archives and textures that build the icons are ports of its code (GPL-3.0).
- **[cloudflared](https://github.com/cloudflare/cloudflared)** by **Cloudflare, Inc.**: the tunnel client in the FULL zip (Apache-2.0, unmodified and signed by Cloudflare).

Vice Link is free software under the **GNU General Public License v3.0 or later**. See [LICENSE](LICENSE), [NOTICE.md](NOTICE.md) and [LICENSES/](LICENSES/).

**Credit required** ([LICENSE-ATTRIBUTION.md](LICENSE-ATTRIBUTION.md), GPL-3.0 §7(b)/(c)): anyone who shares this project or a work based on it must keep the line *"Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples"* and mark modified versions as modified.

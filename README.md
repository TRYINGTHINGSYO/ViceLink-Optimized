# ViceLink Optimized Sync Build 2 · 1.0.2 beta.10

This is a modified source fork of [NextMP/ViceLink](https://git.gtahub.st/NextMP/ViceLink) based on `9093ad3`. For the other version, see [the 0.14.0 port](https://github.com/TRYINGTHINGSYO/ViceLink-Optimized/tree/main). Use matching multiplayer versions across the session. The upstream download links below point to stock releases.

- Keep reliable commands queued until the server accepts the join. Retry the first UDP handshake packets at 100 ms intervals, then return to the regular retry interval.
- Wake the network worker when UDP data or local work arrives. Preserve capture times and discard superseded movement samples when queues back up.
- Measure round-trip time through the other player when both clients and the server support it.

This branch preserves the original Build 2 code. Its join diagnostics can include network addresses. Redact logs before sharing.

## Build and test on Windows x64

Use the stable Rust MSVC toolchain and Visual Studio C++ build tools. From the repository root, run

```powershell
cargo build --release --locked -p vicelink-mp
cargo test --release --locked --workspace -- --test-threads=1
```

The direct UDP tests run two clients and a server locally. The loss test drops the first HELLO and WELCOME and checks that queued chat and movement still arrive.

Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples

---

<p align="center"><img src="docs/brand/vice-link-banner.png" alt="Vice Link" width="100%"></p>

<h1 align="center">Vice Link</h1>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-1.0.2--beta.8-ff78aa">
  <img alt="game build" src="https://img.shields.io/badge/game%20build-1.0.2.1-6ee6ff">
  <img alt="loaders" src="https://img.shields.io/badge/runs%20on-LarpCity%20%7C%20VODKA-8a5cff">
  <img alt="status" src="https://img.shields.io/badge/status-beta%20(testing)-ffd26e">
  <img alt="license" src="https://img.shields.io/badge/license-GPL--3.0--or--later-lightgrey">
</p>

**Vice Link is an open-source multiplayer mod for the Xbox Series game build `1.0.2.1` running on PC.**
Play together with friends: shared world, cars, chat, voice, PvP and 1v1 duels, on your own server or through a private link.

> **Works with:** **LarpCity** and **VODKA** (both used in real sessions).
> **Status:** beta. Features new in beta.5 to beta.8 are **still being tested**; see [Status](#status).

> **Disclaimer**
> - Unofficial fan project. **Not** affiliated with, endorsed by or associated with Rockstar Games or Take-Two Interactive.
> - This repository **contains no game files, game assets or copyrighted game disassembly**. You **must own the game**.
> - Don't use it to harm, harass or grief other players.

---

## Contents

| | |
|---|---|
| [Install](#install) | First install and updates |
| [Controls](#controls) | Keys and controller |
| [Features](#features) | What the mod does |
| [Status](#status) | What works, what is in testing, known issues |
| [Hosting](#hosting) | In game, dedicated server, server list |
| [Reporting bugs](#reporting-bugs) | Which logs to send |
| [Building from source](#building-from-source) | Rust toolchain, tests |
| [Credits & license](#credits--license) | |

---

## Install

Download from **[Releases](https://git.gtahub.st/NextMP/ViceLink/releases)**. Pick **one** zip:

| File | For |
|---|---|
| `ViceLink-v1.0.2-beta.8-FULL.zip` | **First install.** Everything, including the official `cloudflared.exe` for hosting through a link. |
| `ViceLink-v1.0.2-beta.8-UPDATE.zip` | **Update from an earlier Vice Link.** Keeps your settings, friends and character. |
| `SHA256SUMS.txt` | Checksums to confirm your download is the original, unmodified file. |
| `ViceLink-v1.0.2-beta.8-source.zip` | The source code of this release. |

### First install (game closed)

1. Open your launcher folder: **LarpCity**, the folder that has `bin\` in it; **VODKA**, the folder that has `vodka.exe` in it.
2. Copy the `mods` folder from the FULL zip into it.
3. Start the game and press **F11** (controller: **RB + D-pad Right**).

### Update (game closed)

1. Copy the `mods` folder from the UPDATE zip over your launcher folder (replace the files when asked).
2. Start the game. Your settings, friends and character stay as they were.

> **Everyone in a session should run the same version.**

### Check your download

```powershell
Get-FileHash .\ViceLink-v1.0.2-beta.8-FULL.zip   # compare with SHA256SUMS.txt
```

---

## Controls

| Action | Keyboard | Controller |
|---|---|---|
| Menu (Server Browser, Host, Join, Players, Settings, Profile) | `F11` | `RB + D-pad Right` |
| Chat | `]` | — |
| Scoreboard (hold) | `~` | — |
| Voice (hold, or Open Mic in Settings) | `N` | — |
| Aimed player's page (1v1, teleport, friend) | `G` | — |
| Accept / decline a 1v1 | `Y` / `X` | — |

Every key can be changed in **Settings**.

---

## Features

### 🌴 Vice City, together
Drive, fly, sail or just walk the streets with your friends. Everyone sees the same cars, outfits, weather, time of day and even the same radio station. Want quieter streets? One switch clears the traffic.

### 🧍 Be anyone
Pick your own character from about 1,400 people in the game and keep your look. Jason and Lucia are always kept safe.

### 🔫 Fight
- **Free-for-all PvP** with every weapon in the game, plus a kill feed.
- **1v1 duels:** aim at a player, press `G`, and challenge them. A 3-2-1 countdown, a private arena, a live score, and a big VICTORY at the end. The host picks the kills, the time and the arena size.

### 🎙️ Talk
Chat, private messages, and **voice chat in stereo**: you hear your friends from where they stand.

### 🌐 Play your way
- Find games in the in-game **Server Browser**, or host your own and share a link. Your IP stays private.
- Add friends with a code like `Name#1234`, and jump to them with `/tp`, car and passengers included.
- **New:** see the same people on the street as your friends.

### ✅ Sign in with Fluxer (optional)
Get a **verified** name on servers and keep your **stats** (kills, deaths, duel wins) online. Your password stays with Fluxer, and everything works without an account too.

Full history: [CHANGELOG.md](CHANGELOG.md).

---

## Status

| Area | State |
|---|---|
| Player and vehicle sync, chat, Server Browser, hosting by link | ✅ Used in real sessions (LarpCity and VODKA) |
| PvP (shots, damage, weapons on copies, kill feed) | 🧪 In testing (fixed from test logs in beta.2–4) |
| MP character, respawn at spawn points, death screen, notifications, scoreboard key | 🧪 In testing (beta.5–6) |
| Chat commands, admins, Light World | 🧪 In testing (beta.6) |
| Proximity voice chat | 🧪 In testing (beta.6) |
| Teleport in a vehicle, 1v1 duels and their settings, stereo voice, stats, new name and look | 🧪 In testing (beta.7, built and unit-tested, not yet played) |
| Weapons and shots on copies, fist fights, getting out of cars, hair and face | 🧪 Rebuilt from test logs in beta.10, not yet played |
| Shared NPCs and zones (`shared_npcs`, off by default) | 🧪 Played once: needs safer limits (beta.9), off while tested |
| Accounts and server list on Cloudflare | 🧪 Server list live; Fluxer sign-in waits for the app setup |

**Known limits**
- Only game build `1.0.2.1` (the game addresses are build-specific).
- Duels need an MP character. Jason and Lucia respawn at the hospital, which would end a duel.
- With the **Duel Set** option, its weapons stay in your inventory after the duel: this game build has no proven call that removes one weapon, and a wrong guess could take your own weapons too. That's why your own weapons are the default.
- The invite chime is made by the mod (no game UI sound could be confirmed for this build).
- A copy shooting from a car fires but does not lean out of the window.
- Weapon icons need `icons.rgba`, built from your own game files. It isn't shipped, so without it weapons show as text.

---

## Hosting

- **In game:** **Host** in the menu. With Cloudflare Tunnel on (the default) you get a link to send to friends.
- **Dedicated server:** run `server\vicelink-server.exe`. The first start writes `server.ini` next to it (PvP, teleport mode, spawn points, duels, admin password, voice range). Docker: [mp-server/deploy/README.md](mp-server/deploy/README.md).
- **Your own server list:** `vicelink-master` (`master/`) or the Cloudflare Worker in [`cloud/`](cloud/README.md).

---

## Reporting bugs

Close the game, then send from **every** player's PC:

```
mods\ViceLink\ViceLink.log
mods\ViceLink\profile.log      (the host's is enough)
```

Say what you did, what you expected, and the time it happened. Tags in the log: `[duel]`, `[combat]`, `[character]`, `[teleport]`, `[voice]`, `[world]`.

---

## Building from source

Requires the Rust MSVC toolchain on Windows. The server and the master service also build on Linux.

```powershell
# Mod (target\release\ViceLink.dll), server and server list
cargo build --release -p vicelink-mp -p vicelink-mp-server -p vicelink-master

# All tests (single-threaded: tests share global state)
cargo test --release --workspace -- --test-threads=1
```

| Path | Contents |
|---|---|
| `mp/` | The mod (`ViceLink.dll`): network, sync, HUD, menu, duels, voice |
| `mp-server/` | Dedicated server (`vicelink-server`), tunnel bridge, Docker deploy |
| `master/` | Server-list service (`vicelink-master`) |
| `cloud/` | Cloudflare Worker + D1: server list, Fluxer sign-in, profiles |
| `crates/vicelink-mp-proto` | Wire protocol v3 |
| `crates/vicelink-game` | Game memory, entities, vehicles, peds, pose |
| `crates/vicelink-hookhub` | Shared tick, Present and skinning hooks |
| `crates/vicelink-mp-ui` | Menu and HUD drawing |
| `config/rvas.json` | Game addresses for build `1.0.2.1` |

The crate names keep the upstream `gottwoapples-` prefix so the history stays easy to follow; the files they build are named Vice Link.

---

## Credits & license

- **[GotTwoApples](https://github.com/TideOPL/GotTwoApples)** by **TideOPL** and **Andy** ([AUTHORS.md](AUTHORS.md)): Vice Link is built from their development version. Thank you!
- **[menyoo-dx12](https://github.com/joeplenty/menyoo-dx12)** by **joeplenty**: parts of the game layer (MIT).
- **[VISE](https://github.com/letilav0/VISE)** by **letilav0**: natives research (MIT).
- **[Kerosene](https://github.com/ACDevkit/Kerosene)** by ACDevkit and contributors: the character list and the body-switch technique (MIT).
- **[cloudflared](https://github.com/cloudflare/cloudflared)** by **Cloudflare, Inc.**: the tunnel client in the FULL zip (Apache-2.0, unmodified and signed by Cloudflare).

Vice Link is free software under the **GNU General Public License v3.0 or later**. See [LICENSE](LICENSE), [NOTICE.md](NOTICE.md) and [LICENSES/](LICENSES/).

**Credit required** ([LICENSE-ATTRIBUTION.md](LICENSE-ATTRIBUTION.md), GPL-3.0 §7(b)/(c)): anyone who shares this project or a work based on it must keep the line *"Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples"* and mark modified versions as modified.

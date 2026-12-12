<p align="center"><img src="docs/brand/vice-link-banner.png" alt="Vice Link" width="100%"></p>

<h1 align="center">Vice Link</h1>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-1.0.2--beta.7-ff78aa">
  <img alt="game build" src="https://img.shields.io/badge/game%20build-1.0.2.1-6ee6ff">
  <img alt="loaders" src="https://img.shields.io/badge/runs%20on-LarpCity%20%7C%20VODKA-8a5cff">
  <img alt="status" src="https://img.shields.io/badge/status-beta%20(testing)-ffd26e">
  <img alt="license" src="https://img.shields.io/badge/license-GPL--3.0--or--later-lightgrey">
</p>

**Vice Link is an open-source multiplayer mod for the Xbox Series game build `1.0.2.1` running on PC.**
Play together with friends: shared world, cars, chat, voice, PvP and 1v1 duels, on your own server or through a private link.

> **Works with:** **LarpCity** and **VODKA** (both used in real sessions).
> **Status:** beta. Features new in beta.5 to beta.7 are **still being tested**; see [Status](#status).
> **Based on:** [GotTwoApples](https://github.com/TideOPL/GotTwoApples) by TideOPL and contributors. This is a **modified version** (see [NOTICE.md](NOTICE.md)).

> **Disclaimer**
> - Unofficial fan project. **Not** affiliated with, endorsed by or associated with Rockstar Games or Take-Two Interactive.
> - This repository **contains no game files, game assets or copyrighted game disassembly**. You **must own the game**.
> - Don't use it to harm, harass or grief other players.

---

## Contents

| | |
|---|---|
| [Install](#install) | First install and updating from GotTwoApples MP |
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
| `ViceLink-v1.0.2-beta.7-FULL.zip` | **First install.** Everything, including the official `cloudflared.exe` for hosting through a link. |
| `ViceLink-v1.0.2-beta.7-UPDATE.zip` | **You already have GotTwoApples MP or Vice Link.** Keeps your settings, friends and character. |
| `SHA256SUMS.txt` | Checksums to confirm your download is the original, unmodified file. |
| `ViceLink-v1.0.2-beta.7-source.zip` | The source code of this release. |

### First install (game closed)

1. Open your launcher folder: **LarpCity**, the folder that has `bin\` in it; **VODKA**, the folder that has `vodka.exe` in it.
2. Copy the `mods` folder from the FULL zip into it.
3. Start the game and press **F11** (controller: **RB + D-pad Right**).

### Update from GotTwoApples MP (game closed)

1. Delete the old `mods\GotTwoApplesMP.dll`.
2. Copy the `mods` folder from the UPDATE zip over your launcher folder.
3. Start the game. Vice Link copies `mp.ini`, friends, your character and `cloudflared.exe` from `mods\GotTwoApplesMP\` to `mods\ViceLink\` (it never overwrites). Once everything works you can delete the old folder.

> Forgot step 1? Nothing breaks: Vice Link renames the old DLL to `.disabled` and stays off for that one session. Restart the game.
> **Everyone in a session should run the same version.**

### Check your download

```powershell
Get-FileHash .\ViceLink-v1.0.2-beta.7-FULL.zip   # compare with SHA256SUMS.txt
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

Every key can be changed in **Settings** (or in `mods\ViceLink\mp.ini`). The `G`, `Y` and `X` keys reach the game as usual, except while they mean something to the mod: `G` while a `[G] Name` hint shows, `Y` / `X` while an invite waits.

---

## Features

**Playing together**
- Players on foot and in any vehicle (cars, bikes, boats, planes, helicopters), with 1:1 on-foot animation.
- Outfits and car looks (liveries, extras, mods); lights, siren, horn, engine, doors and indicators; passengers.
- The host's time of day, weather and radio station.
- **Empty World** removes traffic so everyone sees the same streets. **Light World** keeps shops, gangs and parked cars.
- No police and no random street events while in a session (both can be turned back on).

**Your character**
- Pick your own MP character (about 1,400 people, 6 categories, saved looks). Jason and Lucia are never deleted, only hidden.
- After a death you come back as the same character, at the nearest spawn point.

**Fighting**
- PvP with every weapon in the game (218), fair damage scaled to the victim's health, kill feed with weapon icons, death screen.
- **1v1 duels:** aim at a player and press `G`, or `/duel <player>`. An invite card with a chime and a timer appears, and you answer with `Y` or `X`. Then:
  - a 3-2-1-FIGHT countdown;
  - your own weapons with endless ammo (or the same weapon set for both, if the host picks it);
  - only the two of you can hurt each other;
  - first to 10 kills wins, within 30 minutes (when time runs out, the most kills wins; equal is a draw);
  - a score bar with the time left, and a VICTORY / DEFEAT / DRAW card at the end;
  - the arena is 60 m; respawns stay inside it;
  - the host changes kills, time, arena size and weapons in **Host Settings → 1v1 Duel Settings**, even during a session.
- Your kills, deaths and 1v1 results are counted on the **Account** page (and on your online profile when signed in).

**Talking**
- Text chat with whispers (`/w`, `/r`), `/me`, nearby chat (`/l`) and notifications.
- Proximity voice chat in stereo (you hear where people are): hold to talk or Open Mic. The mic opens only while you talk.

**Getting around**
- `/tp <player>` (the server decides: off / ask / on). It works in a vehicle when you drive, and everyone in the car comes along.

**Servers and friends**
- An in-game Server Browser, password-protected servers and friend codes (`Name#1234`).
- Admins: `/login`, `/kick`, `/ban`, `/announce`, and spawn points.
- Hosting through **Cloudflare Tunnel** gives a `https://….trycloudflare.com` link, so your IP stays private.
- Vice Link's own server list on Cloudflare (`cloud/`).

**Sign in with Fluxer (optional)**
- In the menu: **Account → Sign in with Fluxer**. Your browser opens Fluxer's own page; approve, and the game signs you in.
- What you get:
  - a **verified** mark next to your name on servers (in `/players`), so nobody can pass as you;
  - your **stats** (kills, deaths, 1v1 wins / losses / draws) on your online profile, not only on this PC.
- Your password is typed only on Fluxer's site; Vice Link never sees it. Only a sign-in token is kept on your PC (`mods\ViceLink\account.dat`), and **Sign Out** removes it.
- Everything else works the same without an account.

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
| Shared NPCs and zones (`npc_sync`, off by default) | 🧪 Built and tested without the game, not played yet |
| Accounts and server list on Cloudflare | 🧪 Server list live; Fluxer sign-in waits for the app setup |

**Known limits**
- Only game build `1.0.2.1` (the game addresses are build-specific).
- Duels need an MP character. Jason and Lucia respawn at the hospital, which would end a duel.
- With the **Duel Set** option, its weapons stay in your inventory after the duel: this game build has no proven call that removes one weapon, and a wrong guess could take your own weapons too. That's why your own weapons are the default.
- The invite chime is made by the mod (no game UI sound could be confirmed for this build).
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
cargo build --release -p gottwoapples-mp -p gottwoapples-mp-server -p gottwoapples-master

# All tests (single-threaded: tests share global state)
cargo test --release --workspace -- --test-threads=1
```

| Path | Contents |
|---|---|
| `mp/` | The mod (`ViceLink.dll`): network, sync, HUD, menu, duels, voice |
| `mp-server/` | Dedicated server (`vicelink-server`), tunnel bridge, Docker deploy |
| `master/` | Server-list service (`vicelink-master`) |
| `cloud/` | Cloudflare Worker + D1: server list, Fluxer sign-in, profiles |
| `crates/gottwoapples-mp-proto` | Wire protocol v3 |
| `crates/gottwoapples-game` | Game memory, entities, vehicles, peds, pose |
| `crates/gottwoapples-hookhub` | Shared tick, Present and skinning hooks |
| `crates/gottwoapples-mp-ui` | Menu and HUD drawing |
| `config/rvas.json` | Game addresses for build `1.0.2.1` |

The crate names keep the upstream `gottwoapples-` prefix so the history stays easy to follow; the files they build are named Vice Link.

---

## Credits & license

- **[GotTwoApples](https://github.com/TideOPL/GotTwoApples)** by **TideOPL** and **Andy** ([AUTHORS.md](AUTHORS.md)): the project Vice Link is based on.
- **[menyoo-dx12](https://github.com/joeplenty/menyoo-dx12)** by **joeplenty**: parts of the game layer (MIT).
- **[VISE](https://github.com/letilav0/VISE)** by **letilav0**: natives research (MIT).
- **[Kerosene](https://github.com/ACDevkit/Kerosene)** by ACDevkit and contributors: the character list and the body-switch technique (MIT).
- **[cloudflared](https://github.com/cloudflare/cloudflared)** by **Cloudflare, Inc.**: the tunnel client in the FULL zip (Apache-2.0, unmodified and signed by Cloudflare).

Vice Link is free software under the **GNU General Public License v3.0 or later**. See [LICENSE](LICENSE), [NOTICE.md](NOTICE.md) and [LICENSES/](LICENSES/).

**Credit required** ([LICENSE-ATTRIBUTION.md](LICENSE-ATTRIBUTION.md), GPL-3.0 §7(b)/(c)): anyone who shares this project or a work based on it must keep the line *"Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples"* and mark modified versions as modified.

// SPDX-License-Identifier: GPL-3.0-or-later
//! The mod's side of the server economy (0.14.0, `caps::ECONOMY`, `mp-server/src/server/economy.rs`).
//!
//! The server owns the money, the saved weapons and the weapons lying on the ground; this
//! module only carries out what it says on our character and tells it what we did:
//! - `GiveWeapon` / `TakeWeapon` lines go into queues the game thread works off one per tick.
//! - Attachments of the weapon in hand are read and sent (`WeaponMods`), and put on the copies of
//!   other players.
//! - A weapon that leaves our hands while alive was dropped: the server is told (`/drop`) and
//!   everyone else sees a label where it lies and can take it with the pickup key (`/pickup`).
//!   If someone else was faster and we take our own one from the ground again, it goes.

use std::collections::{BTreeMap, HashMap, VecDeque};
#[cfg(not(test))]
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use vicelink_mp_server::SessionEvent;

/// Key that picks up a weapon lying near us: E (the game's own pickup key).
pub const PICKUP_VK: i32 = 0x45;
/// Closer than the server's 5 m, so a press it would refuse is never sent.
pub const PICKUP_REACH_M: f32 = 3.5;
/// Labels of weapons on the ground show up to this far away.
pub const LABEL_REACH_M: f32 = 30.0;
/// Our own drop is ours to take back while we stand this close to it.
const RECLAIM_REACH_M: f32 = 6.0;
/// A weapon the server gave or took is not a drop or pickup for this long.
const EXPECT_FOR: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct DropInfo {
    pub owner: u16,
    pub weapon: u32,
    pub pos: [f32; 3],
    pub keys: Vec<u32>,
}

#[derive(Default)]
struct State {
    on: bool,
    me: u16,
    balance: (i64, i64),
    grants: VecDeque<(u32, Vec<u32>)>,
    takes: VecDeque<u32>,
    drops: BTreeMap<u32, DropInfo>,
    /// Weapons of ours someone else picked up: if they turn up in our hands, they go.
    lost: Vec<u32>,
    /// Weapons the server just gave (gain) or took (loss): not ours to report.
    expected: Vec<(u32, Instant)>,
    /// Remote players' attachments by weapon.
    remote_mods: HashMap<u16, HashMap<u32, Vec<u32>>>,
    /// What was last put on each copy: (ped, weapon, keys).
    copy_applied: HashMap<u16, (u64, u32, Vec<u32>, Instant)>,
    /// Our attachments as last sent, by weapon.
    sent_mods: HashMap<u32, Vec<u32>>,
    /// A grant with attachments waiting to be in hand: (weapon, keys, until).
    pending_mods: Option<(u32, Vec<u32>, Instant)>,
    mods_read_at: Option<Instant>,
    pickup_was_down: bool,
}

#[cfg(not(test))]
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

// Tests run in parallel threads: each gets its own state, so a test here never shows money in
// another test's menu.
#[cfg(test)]
thread_local! {
    static STATE: std::cell::RefCell<State> = std::cell::RefCell::default();
}

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn on_connected(me: u16) {
    with(|s| {
        *s = State::default();
        s.me = me;
    });
}

pub fn reset() {
    with(|s| *s = State::default());
}

/// `(cash, bank)` once the server sent our balance.
pub fn balance() -> Option<(i64, i64)> {
    with(|s| s.on.then_some(s.balance))
}

/// Takes an economy notice from the server; `false` when it is not one.
pub fn on_notice(ev: &SessionEvent) -> bool {
    with(|s| {
        match ev {
            SessionEvent::Balance { cash, bank } => {
                s.on = true;
                s.balance = (*cash, *bank);
            }
            SessionEvent::GiveWeapon { weapon, keys } => s.grants.push_back((*weapon, keys.clone())),
            SessionEvent::TakeWeapon { weapon } => s.takes.push_back(*weapon),
            SessionEvent::DropSpawn { id, owner, weapon, pos, keys } => {
                s.drops.insert(*id, DropInfo { owner: *owner, weapon: *weapon, pos: *pos, keys: keys.clone() });
            }
            SessionEvent::DropGone { id, taker } => {
                if let Some(d) = s.drops.remove(id)
                    && d.owner == s.me
                    && *taker != s.me
                {
                    s.lost.push(d.weapon);
                }
            }
            _ => return false,
        }
        true
    })
}

/// A remote player's attachments for `weapon`.
pub fn on_remote_mods(player: u16, weapon: u32, keys: Vec<u32>) {
    with(|s| {
        s.remote_mods.entry(player).or_default().insert(weapon, keys);
    });
}

pub fn on_remote_left(player: u16) {
    with(|s| {
        s.remote_mods.remove(&player);
        s.copy_applied.remove(&player);
    });
}

/// Attachments to put on `player`'s copy `ped` now holding `weapon`, once per weapon change
/// (and again after a second when it did not take).
pub fn copy_mods_due(player: u16, ped: u64, weapon: u32, now: Instant) -> Option<Vec<u32>> {
    with(|s| {
        let keys = s.remote_mods.get(&player)?.get(&weapon)?.clone();
        if keys.is_empty() {
            return None;
        }
        if let Some((p, w, k, at)) = s.copy_applied.get(&player)
            && *p == ped
            && *w == weapon
            && (*k == keys || now.saturating_duration_since(*at) < Duration::from_secs(1))
        {
            return None;
        }
        s.copy_applied.insert(player, (ped, weapon, Vec::new(), now));
        Some(keys)
    })
}

pub fn copy_mods_applied(player: u16, ped: u64, weapon: u32, keys: Vec<u32>, now: Instant) {
    with(|s| {
        s.copy_applied.insert(player, (ped, weapon, keys, now));
    });
}

/// Next weapon the server gave us (with attachments).
pub fn next_grant(now: Instant) -> Option<(u32, Vec<u32>)> {
    with(|s| {
        let g = s.grants.pop_front()?;
        s.expected.push((g.0, now));
        if !g.1.is_empty() {
            s.pending_mods = Some((g.0, g.1.clone(), now + Duration::from_secs(5)));
        }
        Some(g)
    })
}

/// Next weapon the server took (`0`: all of them).
pub fn next_take(now: Instant) -> Option<u32> {
    with(|s| {
        let w = s.takes.pop_front()?;
        s.expected.push((w, now));
        Some(w)
    })
}

/// Attachments still to put on a granted weapon once it is in hand.
pub fn pending_mods(now: Instant) -> Option<(u32, Vec<u32>)> {
    with(|s| {
        if s.pending_mods.as_ref().is_some_and(|p| now >= p.2) {
            s.pending_mods = None;
        }
        s.pending_mods.as_ref().map(|p| (p.0, p.1.clone()))
    })
}

pub fn pending_mods_done() {
    with(|s| s.pending_mods = None);
}

/// Whether our attachments are due to be read again (every 2 s while on).
pub fn mods_read_due(now: Instant) -> bool {
    with(|s| {
        if !s.on || s.mods_read_at.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(2)) {
            return false;
        }
        s.mods_read_at = Some(now);
        true
    })
}

/// `true` when `keys` on `weapon` differ from what was last sent (and remembers them).
pub fn mods_changed(weapon: u32, keys: &[u32]) -> bool {
    with(|s| {
        if s.sent_mods.get(&weapon).is_some_and(|k| k == keys) {
            return false;
        }
        s.sent_mods.insert(weapon, keys.to_vec());
        true
    })
}

/// What changed in our carried weapons means: commands for the server, and weapons to take
/// off again (ours that someone else picked up). `alive` is false while dead or changing bodies.
pub fn on_local_loadout(before: &[u32], after: &[u32], pos: [f32; 3], alive: bool, now: Instant) -> (Vec<String>, Vec<u32>) {
    with(|s| {
        s.expected.retain(|(_, t)| now.saturating_duration_since(*t) < EXPECT_FOR);
        let mut cmds = Vec::new();
        let mut remove = Vec::new();
        if !s.on || before.is_empty() {
            return (cmds, remove);
        }
        let expected = |w: u32| s.expected.iter().any(|&(e, _)| e == w || e == 0);
        for &w in after.iter().filter(|w| !before.contains(w)) {
            if expected(w) {
                continue;
            }
            if let Some(i) = s.lost.iter().position(|&l| l == w) {
                s.lost.remove(i);
                remove.push(w);
                continue;
            }
            let own = s.drops.iter().find(|(_, d)| d.owner == s.me && d.weapon == w && dist(d.pos, pos) <= RECLAIM_REACH_M).map(|(id, _)| *id);
            if let Some(id) = own {
                cmds.push(format!("/pickup {id}"));
            }
        }
        if alive {
            for &w in before.iter().filter(|w| !after.contains(w)) {
                // Thrown weapons run out when used; that is not a drop.
                if expected(w) || crate::weapons::class_of(w) == Some(crate::weapons::WeaponClass::Thrown) {
                    continue;
                }
                let keys = s.sent_mods.get(&w).cloned().unwrap_or_default();
                cmds.push(drop_command(w, pos, &keys));
            }
        }
        (cmds, remove)
    })
}

fn drop_command(weapon: u32, pos: [f32; 3], keys: &[u32]) -> String {
    let keys: Vec<String> = keys.iter().take(vicelink_mp_server::MAX_LINE_KEYS).map(|k| format!("{k:x}")).collect();
    format!("/drop {weapon:x} {:.1},{:.1},{:.1} {}", pos[0], pos[1], pos[2], keys.join(",")).trim_end().to_owned()
}

/// `/pickup <id>` for the nearest weapon of someone else within reach, on a fresh press of the
/// pickup key (never while the menu or chat is open).
pub fn poll_pickup(pos: [f32; 3], key_down: bool, ui_open: bool) -> Option<String> {
    with(|s| {
        let pressed = key_down && !s.pickup_was_down;
        s.pickup_was_down = key_down;
        if !s.on || !pressed || ui_open {
            return None;
        }
        s.drops
            .iter()
            .filter(|(_, d)| d.owner != s.me)
            .map(|(id, d)| (*id, dist(d.pos, pos)))
            .filter(|&(_, m)| m <= PICKUP_REACH_M)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| format!("/pickup {id}"))
    })
}

/// Labels for weapons on the ground near `pos` (not our own: we see the real one).
pub fn drop_labels(pos: [f32; 3]) -> Vec<(String, [f32; 3])> {
    with(|s| {
        s.drops
            .values()
            .filter(|d| d.owner != s.me && dist(d.pos, pos) <= LABEL_REACH_M)
            .map(|d| (format!("{} [E]", crate::weapons::display_name(d.weapon)), [d.pos[0], d.pos[1], d.pos[2] + 0.4]))
            .collect()
    })
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
    fn drops_pickups_and_reclaims_follow_the_server() {
        let t = Instant::now();
        on_connected(1);
        let pistol = 0x1B06_D571;
        assert!(on_notice(&SessionEvent::Balance { cash: 50, bank: 7 }));
        assert_eq!(balance(), Some((50, 7)));

        // Server gives a weapon: it arrives in our hands, which is not a pickup or a drop.
        assert!(on_notice(&SessionEvent::GiveWeapon { weapon: pistol, keys: vec![] }));
        assert_eq!(next_grant(t), Some((pistol, vec![])));
        assert_eq!(on_local_loadout(&[5], &[5, pistol], [0.0; 3], true, t), (vec![], vec![]));

        // Later we drop it: the server hears about it with our attachments.
        assert!(mods_changed(pistol, &[0xab, 0xcd]));
        assert!(!mods_changed(pistol, &[0xab, 0xcd]));
        let later = t + Duration::from_secs(30);
        let (cmds, _) = on_local_loadout(&[5, pistol], &[5], [1.0, 2.0, 3.0], true, later);
        assert_eq!(cmds, vec![format!("/drop {pistol:x} 1.0,2.0,3.0 ab,cd")]);
        // Dead: losing weapons is not dropping them.
        assert!(on_local_loadout(&[5], &[], [0.0; 3], false, later).0.is_empty());

        // The server says it lies there: we see no label for our own, others' show and can be taken.
        on_notice(&SessionEvent::DropSpawn { id: 9, owner: 1, weapon: pistol, pos: [1.0, 2.0, 3.0], keys: vec![] });
        on_notice(&SessionEvent::DropSpawn { id: 10, owner: 2, weapon: 5, pos: [1.0, 2.0, 3.0], keys: vec![] });
        assert_eq!(drop_labels([0.0; 3]).len(), 1);
        assert_eq!(poll_pickup([1.0, 2.0, 3.0], true, false), Some("/pickup 10".into()));
        assert_eq!(poll_pickup([1.0, 2.0, 3.0], true, false), None, "held key is one press");

        // Taking our own one back tells the server.
        assert_eq!(on_local_loadout(&[5], &[5, pistol], [1.0, 2.0, 3.0], true, later).0, vec!["/pickup 9".to_string()]);
        // Someone else got it first: when it shows up with us again it goes.
        on_notice(&SessionEvent::DropGone { id: 9, taker: 2 });
        assert_eq!(on_local_loadout(&[5], &[5, pistol], [1.0, 2.0, 3.0], true, later).1, vec![pistol]);
        reset();
        assert_eq!(balance(), None);
    }
}

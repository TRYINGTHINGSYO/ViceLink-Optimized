// SPDX-License-Identifier: GPL-3.0-or-later
//! Money, saved weapons and dropped weapons (0.14.0, `caps::ECONOMY`).
//!
//! - Every player has money on the server (`cash` and `bank`), kept in `economy.txt` next to
//!   `server.ini` with the weapons they carry (and their attachments). The key is the Fluxer
//!   account the list service verified; a server that checks no accounts keys by player name.
//!   Unverified players on a server that checks accounts get money and weapons for this visit only.
//! - On join the saved weapons are put back on the character ([`SessionEvent::GiveWeapon`]). The
//!   player's own loadout reports then keep the file current; for [`RESTORE_GRACE`] after a join
//!   a report never removes a saved weapon (the restore is still arriving).
//! - Players: `/money`, `/pay`, `/deposit`, `/withdraw`. Admins: `/give`, `/take`, `/inv`.
//! - A dropped weapon (`/drop`, sent by the mod) lies on the server until someone near it sends
//!   `/pickup`: the first one gets it, everyone else sees it gone. Owners picking their own back
//!   keep it; if someone was faster the owner's copy is taken off ([`SessionEvent::TakeWeapon`]).
//!
//! [`SessionEvent::GiveWeapon`]: crate::SessionEvent::GiveWeapon
//! [`SessionEvent::TakeWeapon`]: crate::SessionEvent::TakeWeapon

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use vicelink_mp_proto::caps;
use vicelink_mp_proto::math::vec3_dist;

use super::weapon_names;
use super::{Datagram, Server};
use crate::session_events::{encode_balance, encode_drop_gone, encode_drop_spawn, encode_give_weapon, encode_take_weapon};

/// After a join, loadout reports only add to the saved weapons for this long.
pub const RESTORE_GRACE: Duration = Duration::from_secs(20);
/// A dropped weapon nobody picks up disappears after this.
pub const DROP_TTL: Duration = Duration::from_secs(600);
/// Reach for `/pickup` (server side, from the player's last position).
pub const PICKUP_REACH_M: f32 = 5.0;
/// A drop must be this close to where the player stands.
pub const DROP_REACH_M: f32 = 10.0;
pub const MAX_DROPS_PER_PLAYER: usize = 20;
pub const MAX_DROPS: usize = 200;
/// Most money one account may hold in `cash` or `bank`.
pub const MAX_MONEY: i64 = 1_000_000_000_000;

/// One account's saved state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub cash: i64,
    pub bank: i64,
    /// Weapons carried with their attachment keys.
    pub weapons: Vec<(u32, Vec<u32>)>,
}

/// All accounts, kept in a tab-separated text file (`key  cash  bank  weapon=k,k;weapon=`).
#[derive(Debug, Default)]
pub struct Ledger {
    accounts: BTreeMap<String, Account>,
    file: Option<PathBuf>,
}

impl Ledger {
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut l = Self { file, ..Self::default() };
        if let Some(text) = l.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
            l.accounts = text.lines().filter(|s| !s.starts_with(';')).filter_map(parse_line).collect();
        }
        l
    }

    pub fn len(&self) -> usize {
        self.accounts.len()
    }

    pub fn get(&self, key: &str) -> Account {
        self.accounts.get(key).cloned().unwrap_or_default()
    }

    /// Changes `key`'s account and writes the file when something changed.
    pub fn update(&mut self, key: &str, f: impl FnOnce(&mut Account)) {
        let mut a = self.get(key);
        f(&mut a);
        a.cash = a.cash.clamp(0, MAX_MONEY);
        a.bank = a.bank.clamp(0, MAX_MONEY);
        if self.accounts.get(key) != Some(&a) {
            self.accounts.insert(key.to_owned(), a);
            self.save();
        }
    }

    pub fn save(&self) {
        let Some(f) = &self.file else { return };
        let mut text = String::from("; Vice Link money and weapons per player: key, cash, bank, weapon=attachments;...\n");
        for (k, a) in &self.accounts {
            text.push_str(&format_line(k, a));
            text.push('\n');
        }
        // Write then rename, so a crash mid-write never loses the file.
        let tmp = f.with_extension("txt.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, f);
        }
    }
}

fn format_line(key: &str, a: &Account) -> String {
    let weapons: Vec<String> = a
        .weapons
        .iter()
        .map(|(w, keys)| format!("{w:x}={}", keys.iter().map(|k| format!("{k:x}")).collect::<Vec<_>>().join(",")))
        .collect();
    format!("{}\t{}\t{}\t{}", key.replace(['\t', '\n', '\r'], " "), a.cash, a.bank, weapons.join(";"))
}

fn parse_line(line: &str) -> Option<(String, Account)> {
    let mut f = line.split('\t');
    let key = f.next()?.trim().to_owned();
    let cash = f.next()?.trim().parse().ok()?;
    let bank = f.next()?.trim().parse().ok()?;
    let mut weapons = Vec::new();
    for item in f.next().unwrap_or("").split(';').filter(|s| !s.is_empty()) {
        let (w, keys) = item.split_once('=')?;
        let keys = keys.split(',').filter(|s| !s.is_empty()).map(|k| u32::from_str_radix(k, 16).ok()).collect::<Option<Vec<_>>>()?;
        weapons.push((u32::from_str_radix(w, 16).ok()?, keys));
    }
    (!key.is_empty()).then_some((key, Account { cash, bank, weapons }))
}

/// A weapon lying in the world.
#[derive(Clone, Debug)]
pub struct Drop {
    pub owner: u16,
    pub weapon: u32,
    pub keys: Vec<u32>,
    pub pos: [f32; 3],
    pub at: Instant,
}

/// Server-wide economy state.
#[derive(Debug, Default)]
pub struct Economy {
    pub ledger: Ledger,
    pub drops: BTreeMap<u32, Drop>,
    next_drop: u32,
}

impl Economy {
    pub fn new(file: Option<PathBuf>) -> Self {
        Self { ledger: Ledger::load(file), ..Self::default() }
    }
}

/// One connected player's economy state.
#[derive(Clone, Debug, Default)]
pub struct PlayerEcon {
    /// Ledger key (`fluxer:<name>` or `name:<name>`); `None` until known.
    pub key: Option<String>,
    /// Money for this visit when the player has no key.
    pub visit: Account,
    pub joined_at: Option<Instant>,
    /// Attachments the player last reported per weapon.
    pub mods: HashMap<u32, Vec<u32>>,
}

fn parse_amount(s: &str) -> Option<i64> {
    let v: i64 = s.trim().trim_start_matches('$').replace([',', '_'], "").parse().ok()?;
    (1..=MAX_MONEY).contains(&v).then_some(v)
}

fn money(v: i64) -> String {
    let digits = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}${out}", if v < 0 { "-" } else { "" })
}

impl Server {
    fn econ_on(&self, id: u16) -> bool {
        self.clients.iter().any(|c| c.id == id && c.caps & caps::ECONOMY != 0)
    }

    /// The player's account (saved or for this visit).
    fn account_of(&self, id: u16) -> Account {
        let Some(c) = self.clients.iter().find(|c| c.id == id) else { return Account::default() };
        match &c.econ.key {
            Some(k) => self.economy.ledger.get(k),
            None => c.econ.visit.clone(),
        }
    }

    fn update_account(&mut self, id: u16, f: impl FnOnce(&mut Account)) {
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return };
        match self.clients[i].econ.key.clone() {
            Some(k) => self.economy.ledger.update(&k, f),
            None => {
                let a = &mut self.clients[i].econ.visit;
                f(a);
                a.cash = a.cash.clamp(0, MAX_MONEY);
                a.bank = a.bank.clamp(0, MAX_MONEY);
            }
        }
    }

    fn send_balance(&mut self, id: u16, now: Instant) -> Vec<Datagram> {
        if !self.econ_on(id) {
            return Vec::new();
        }
        let a = self.account_of(id);
        self.send_event(id, 0, encode_balance(a.cash, a.bank), now)
    }

    /// The key a player's money is saved under, once it is known.
    fn econ_key_for(&self, id: u16) -> Option<String> {
        let c = self.clients.iter().find(|c| c.id == id)?;
        if self.cfg.accounts_url.is_empty() {
            Some(format!("name:{}", c.name.to_lowercase()))
        } else {
            c.account.as_ref().map(|a| format!("fluxer:{}", a.to_lowercase()))
        }
    }

    /// Joined (no accounts checked) or verified: load the saved account, send the balance and
    /// put the saved weapons back on the character, and every lying weapon.
    pub(super) fn econ_attach(&mut self, id: u16, now: Instant) -> Vec<Datagram> {
        let mut out = Vec::new();
        if !self.econ_on(id) {
            return out;
        }
        let key = self.econ_key_for(id);
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return out };
        if self.clients[i].econ.joined_at.is_none() {
            self.clients[i].econ.joined_at = Some(now);
            let drops: Vec<(u32, Drop)> = self.economy.drops.iter().map(|(k, d)| (*k, d.clone())).collect();
            for (did, d) in drops {
                out.extend(self.send_event(id, 0, encode_drop_spawn(did, d.owner, d.weapon, d.pos, &d.keys), now));
            }
        }
        if let Some(key) = key
            && self.clients[i].econ.key.as_ref() != Some(&key)
        {
            // What the visit earned before the account was known goes into the account.
            let visit = std::mem::take(&mut self.clients[i].econ.visit);
            self.clients[i].econ.key = Some(key.clone());
            self.clients[i].econ.joined_at = Some(now);
            self.economy.ledger.update(&key, |a| {
                a.cash = a.cash.saturating_add(visit.cash);
                a.bank = a.bank.saturating_add(visit.bank);
            });
            let saved = self.economy.ledger.get(&key);
            self.cfg.logger.info(format!(
                "[economy] {} (id={id}) account {key}: cash {}, bank {}, {} saved weapons",
                self.name_of(id),
                saved.cash,
                saved.bank,
                saved.weapons.len()
            ));
            for (w, keys) in &saved.weapons {
                out.extend(self.send_event(id, 0, encode_give_weapon(*w, keys), now));
            }
        }
        out.extend(self.send_balance(id, now));
        out
    }

    /// The player's carried weapons changed (their own `Loadout` report).
    pub(super) fn econ_on_loadout(&mut self, id: u16, weapons: &[u32], now: Instant) {
        let Some(c) = self.clients.iter().find(|c| c.id == id) else { return };
        let (mods, in_grace) = (c.econ.mods.clone(), c.econ.joined_at.is_none_or(|t| now.saturating_duration_since(t) < RESTORE_GRACE));
        self.update_account(id, |a| {
            let mut next: Vec<(u32, Vec<u32>)> = weapons
                .iter()
                .map(|w| (*w, mods.get(w).cloned().or_else(|| a.weapons.iter().find(|(s, _)| s == w).map(|(_, k)| k.clone())).unwrap_or_default()))
                .collect();
            if in_grace {
                next.extend(a.weapons.iter().filter(|(w, _)| !weapons.contains(w)).cloned());
            }
            a.weapons = next;
        });
    }

    /// The player's attachments on `weapon` (their own `WeaponMods` report).
    pub(super) fn econ_on_mods(&mut self, id: u16, weapon: u32, keys: &[u32]) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            c.econ.mods.insert(weapon, keys.to_vec());
        }
        self.update_account(id, |a| {
            if let Some(e) = a.weapons.iter_mut().find(|(w, _)| *w == weapon) {
                e.1 = keys.to_vec();
            }
        });
    }

    /// Lying weapons past [`DROP_TTL`] go away (called from `tick`).
    pub(super) fn econ_tick(&mut self, now: Instant) -> Vec<Datagram> {
        let expired: Vec<u32> = self.economy.drops.iter().filter(|(_, d)| now.saturating_duration_since(d.at) >= DROP_TTL).map(|(k, _)| *k).collect();
        let mut out = Vec::new();
        for id in expired {
            self.economy.drops.remove(&id);
            out.extend(self.econ_broadcast(encode_drop_gone(id, 0), now));
        }
        out
    }

    fn econ_broadcast(&mut self, ev: vicelink_mp_proto::EventPayload, now: Instant) -> Vec<Datagram> {
        let ids: Vec<u16> = self.clients.iter().filter(|c| c.caps & caps::ECONOMY != 0).map(|c| c.id).collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.send_event(id, 0, ev.clone(), now));
        }
        out
    }

    /// Economy chat commands; `None` when `cmd` is not one of them.
    pub(super) fn econ_command(&mut self, sender: u16, cmd: &str, rest: &str, admin: bool, now: Instant) -> Option<Vec<Datagram>> {
        let words: Vec<&str> = rest.split_whitespace().collect();
        Some(match cmd {
            "/money" | "/balance" | "/bank" => {
                let a = self.account_of(sender);
                let note = if self.clients.iter().any(|c| c.id == sender && c.econ.key.is_none()) { " (not saved: sign in to keep it)" } else { "" };
                let mut out = self.tell(sender, &format!("Cash {}, bank {}{note}", money(a.cash), money(a.bank)), now);
                out.extend(self.send_balance(sender, now));
                out
            }
            "/pay" => {
                let (who, amount) = super::commands::split_target_pub(rest);
                let (Some(to), Some(n)) = (self.find_player(&who), parse_amount(&amount)) else {
                    return Some(self.tell(sender, "Usage: /pay <player> <amount> (from your cash)", now));
                };
                if to == sender {
                    return Some(self.tell(sender, "That's you", now));
                }
                if self.account_of(sender).cash < n {
                    return Some(self.tell(sender, "You don't have that much cash", now));
                }
                self.update_account(sender, |a| a.cash -= n);
                self.update_account(to, |a| a.cash = a.cash.saturating_add(n));
                let (me, them) = (self.name_of(sender), self.name_of(to));
                self.cfg.logger.info(format!("[economy] {me} paid {them} {n}"));
                let mut out = self.tell(sender, &format!("You paid {them} {}", money(n)), now);
                out.extend(self.tell(to, &format!("{me} paid you {}", money(n)), now));
                out.extend(self.send_balance(sender, now));
                out.extend(self.send_balance(to, now));
                out
            }
            "/deposit" | "/withdraw" => {
                let Some(n) = words.first().and_then(|w| parse_amount(w)) else {
                    return Some(self.tell(sender, &format!("Usage: {cmd} <amount>"), now));
                };
                let a = self.account_of(sender);
                let deposit = cmd == "/deposit";
                if (deposit && a.cash < n) || (!deposit && a.bank < n) {
                    return Some(self.tell(sender, &format!("You don't have that much {}", if deposit { "cash" } else { "in the bank" }), now));
                }
                let d = if deposit { n } else { -n };
                self.update_account(sender, |a| {
                    a.cash -= d;
                    a.bank += d;
                });
                let mut out = self.tell(sender, &format!("{} {}", if deposit { "Deposited" } else { "Withdrew" }, money(n)), now);
                out.extend(self.send_balance(sender, now));
                out
            }
            "/give" | "/take" if admin => self.admin_give_take(sender, cmd == "/give", rest, now),
            "/inv" if admin => {
                let (who, _) = super::commands::split_target_pub(rest);
                let Some(id) = self.find_player(&who) else {
                    return Some(self.tell(sender, &format!("No player called '{who}' here"), now));
                };
                let a = self.account_of(id);
                let weapons: Vec<String> = a.weapons.iter().map(|(w, k)| if k.is_empty() { weapon_names::name(*w) } else { format!("{} (+{})", weapon_names::name(*w), k.len()) }).collect();
                let line = format!("{}: cash {}, bank {}, weapons: {}", self.name_of(id), money(a.cash), money(a.bank), if weapons.is_empty() { "none".into() } else { weapons.join(", ") });
                self.tell(sender, &line, now)
            }
            "/give" | "/take" | "/inv" => self.tell(sender, "Admins only (/login <password>)", now),
            "/drop" => self.on_drop(sender, &words, now),
            "/pickup" => self.on_pickup(sender, words.first().and_then(|w| w.parse().ok()), now),
            _ => return None,
        })
    }

    /// `/give <player> cash|bank <amount>`, `/give <player> weapon <name>`, and `/take` the same
    /// (`/take <player> weapon all` takes every weapon).
    fn admin_give_take(&mut self, sender: u16, give: bool, rest: &str, now: Instant) -> Vec<Datagram> {
        let cmd = if give { "/give" } else { "/take" };
        let usage = format!("Usage: {cmd} <player> cash|bank <amount>   {cmd} <player> weapon <name>{}", if give { "" } else { "|all" });
        let (who, after) = super::commands::split_target_pub(rest);
        let (what, arg) = after.split_once(char::is_whitespace).map_or((after.as_str(), ""), |(a, b)| (a, b.trim()));
        let Some(id) = self.find_player(&who) else {
            return self.tell(sender, &format!("No player called '{who}' here"), now);
        };
        let them = self.name_of(id);
        let me = self.name_of(sender);
        match what.to_lowercase().as_str() {
            "cash" | "money" | "bank" => {
                let Some(n) = parse_amount(arg) else { return self.tell(sender, &usage, now) };
                let bank = what.eq_ignore_ascii_case("bank");
                let d = if give { n } else { -n };
                self.update_account(id, |a| {
                    let v = if bank { &mut a.bank } else { &mut a.cash };
                    *v = v.saturating_add(d);
                });
                let place = if bank { "bank" } else { "cash" };
                self.cfg.logger.info(format!("[economy] admin {me} {cmd} {them} {place} {n}"));
                let mut out = self.tell(sender, &format!("{} {them} {} {place}", if give { "Gave" } else { "Took from" }, money(n)), now);
                if id != sender {
                    out.extend(self.tell(id, &format!("An admin {} {} {place}", if give { "gave you" } else { "took" }, money(n)), now));
                }
                out.extend(self.send_balance(id, now));
                out
            }
            "weapon" | "gun" => {
                if !self.econ_on(id) {
                    return self.tell(sender, &format!("{them}'s mod is too old for that"), now);
                }
                if !give && arg.eq_ignore_ascii_case("all") {
                    self.update_account(id, |a| a.weapons.clear());
                    self.cfg.logger.info(format!("[economy] admin {me} took every weapon from {them}"));
                    let mut out = self.send_event(id, 0, encode_take_weapon(0), now);
                    out.extend(self.tell(sender, &format!("Took every weapon from {them}"), now));
                    return out;
                }
                let w = match weapon_names::find(arg) {
                    Ok(w) => w,
                    Err(e) => return self.tell(sender, &e, now),
                };
                let name = weapon_names::name(w);
                self.cfg.logger.info(format!("[economy] admin {me} {cmd} {them} weapon {name}"));
                let mut out = if give {
                    self.update_account(id, |a| {
                        if !a.weapons.iter().any(|(s, _)| *s == w) {
                            a.weapons.push((w, Vec::new()));
                        }
                    });
                    self.send_event(id, 0, encode_give_weapon(w, &[]), now)
                } else {
                    self.update_account(id, |a| a.weapons.retain(|(s, _)| *s != w));
                    self.send_event(id, 0, encode_take_weapon(w), now)
                };
                out.extend(self.tell(sender, &format!("{} {them}: {name}", if give { "Gave" } else { "Took from" }), now));
                out
            }
            _ => self.tell(sender, &usage, now),
        }
    }

    /// `/drop <weapon hex> <x,y,z> [keys hex,...]` from the mod when its player dropped a weapon.
    fn on_drop(&mut self, sender: u16, words: &[&str], now: Instant) -> Vec<Datagram> {
        let parsed = (|| {
            let w = u32::from_str_radix(words.first()?, 16).ok().filter(|&w| w != 0)?;
            let p: Vec<f32> = words.get(1)?.split(',').map(|f| f.parse().ok()).collect::<Option<_>>()?;
            let pos: [f32; 3] = p.try_into().ok()?;
            let keys = words.get(2).map_or(Some(Vec::new()), |k| k.split(',').filter(|s| !s.is_empty()).map(|h| u32::from_str_radix(h, 16).ok()).collect::<Option<Vec<_>>>())?;
            (pos.iter().all(|v| v.is_finite()) && keys.len() <= vicelink_mp_proto::MAX_WEAPON_MODS).then_some((w, pos, keys))
        })();
        let Some((weapon, pos, keys)) = parsed else { return Vec::new() };
        let near = self.clients.iter().find(|c| c.id == sender).and_then(|c| c.pos()).is_some_and(|p| vec3_dist(p, pos) <= DROP_REACH_M);
        let mine = self.economy.drops.values().filter(|d| d.owner == sender).count();
        if !near || mine >= MAX_DROPS_PER_PLAYER || self.economy.drops.len() >= MAX_DROPS {
            self.cfg.logger.warn(format!("[economy] drop from {} refused (near={near}, theirs={mine}, all={})", self.name_of(sender), self.economy.drops.len()));
            return self.tell(sender, "That weapon could not be shared (too far or too many on the ground)", now);
        }
        self.economy.next_drop = self.economy.next_drop.wrapping_add(1).max(1);
        let id = self.economy.next_drop;
        self.economy.drops.insert(id, Drop { owner: sender, weapon, keys: keys.clone(), pos, at: now });
        self.update_account(sender, |a| a.weapons.retain(|(w, _)| *w != weapon));
        self.cfg.logger.info(format!("[economy] {} dropped {} (drop {id})", self.name_of(sender), weapon_names::name(weapon)));
        self.econ_broadcast(encode_drop_spawn(id, sender, weapon, pos, &keys), now)
    }

    /// `/pickup <id>`: the first player near it gets the weapon.
    fn on_pickup(&mut self, sender: u16, id: Option<u32>, now: Instant) -> Vec<Datagram> {
        let Some(id) = id else { return Vec::new() };
        let Some(d) = self.economy.drops.get(&id).cloned() else {
            // Too late. An owner who picked their own back in the game must give it up again.
            return Vec::new();
        };
        let at = self.clients.iter().find(|c| c.id == sender).and_then(|c| c.pos());
        if !at.is_some_and(|p| vec3_dist(p, d.pos) <= PICKUP_REACH_M) {
            return self.tell(sender, "Too far away to pick that up", now);
        }
        self.economy.drops.remove(&id);
        self.cfg.logger.info(format!("[economy] {} picked up {} (drop {id}, dropped by {})", self.name_of(sender), weapon_names::name(d.weapon), self.name_of(d.owner)));
        let mut out = self.econ_broadcast(encode_drop_gone(id, sender), now);
        if sender != d.owner {
            out.extend(self.send_event(sender, 0, encode_give_weapon(d.weapon, &d.keys), now));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ledger_lines_roundtrip() {
        let a = Account { cash: 12, bank: 3_000, weapons: vec![(0x362c_337e, vec![1, 0xabc]), (7, vec![])] };
        let line = format_line("fluxer:bob", &a);
        assert_eq!(parse_line(&line), Some(("fluxer:bob".into(), a)));
        assert_eq!(parse_line("x\t1\t2\t"), Some(("x".into(), Account { cash: 1, bank: 2, weapons: vec![] })));
        assert_eq!(parse_line("x\tnope\t2\t"), None);
    }

    #[test]
    fn ledger_saves_and_clamps() {
        let dir = std::env::temp_dir().join(format!("g2mp_econ_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("economy.txt");
        let _ = std::fs::remove_file(&f);
        let mut l = Ledger::load(Some(f.clone()));
        l.update("k", |a| {
            a.cash = -5;
            a.bank = MAX_MONEY + 1;
            a.weapons.push((9, vec![2]));
        });
        let back = Ledger::load(Some(f));
        assert_eq!(back.get("k"), Account { cash: 0, bank: MAX_MONEY, weapons: vec![(9, vec![2])] });
    }

    #[test]
    fn amounts_parse_and_print() {
        assert_eq!(parse_amount("$1,500"), Some(1500));
        assert_eq!(parse_amount("0"), None);
        assert_eq!(parse_amount("-4"), None);
        assert_eq!(money(1_234_567), "$1,234,567");
        assert_eq!(money(5), "$5");
    }
}

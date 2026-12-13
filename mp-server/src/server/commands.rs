// SPDX-License-Identifier: GPL-3.0-or-later
//! Chat commands (0.5.0): `/w` `/me` `/l` `/players` `/help`, and for admins (`/login`)
//! `/kick` `/ban` `/unban` `/announce`. Only clients that negotiated [`caps::SERVER_EXTRAS`] send
//! them, so an older server never relays a whisper to everyone. Replies and notices go out as
//! server (`sender_id == 0`) session events, which players can't fake. Message text is never
//! logged, only who talked to whom.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Instant;

use vicelink_mp_proto::math::vec3_dist;
use vicelink_mp_proto::{EventPayload, caps};

use super::{Datagram, Server};
use crate::config::TeleportMode;
use crate::session_events::{encode_emote, encode_info, encode_nearby, encode_teleport, encode_teleport_ask, encode_update_notice, encode_whisper};

/// How long a `/tp` ask waits for `/accept`.
pub const TELEPORT_ASK_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Wrong `/login` passwords before the player is kicked.
pub const MAX_LOGIN_FAILURES: u8 = 3;

const HELP: &str = "/w <player> <text>   /r <text>   /me <action>   /l <text> (nearby)   /players   /tp <player>   /duel <player>   /forfeit   /accept   /deny   /money   /pay <player> <amount>   /deposit <amount>   /withdraw <amount>";

/// Checks a ticket against the list service; returns the Fluxer name it vouches for.
pub type TicketVerifier = std::sync::Arc<dyn Fn(&str, &str) -> Result<String, String> + Send + Sync>;

/// `/auth` checks in flight. Each runs on its own short thread so the tick never waits on
/// the network; results come back through the channel and are applied in `tick`.
pub struct AccountChecks {
    tx: std::sync::mpsc::Sender<(u16, String, Result<String, String>)>,
    rx: std::sync::mpsc::Receiver<(u16, String, Result<String, String>)>,
    pub verifier: TicketVerifier,
}

impl Default for AccountChecks {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self { tx, rx, verifier: std::sync::Arc::new(verify_ticket_http) }
    }
}

/// `POST {accounts_url}/v1/auth/verify` (see `cloud/src/index.js`).
fn verify_ticket_http(accounts_url: &str, ticket: &str) -> Result<String, String> {
    let master = crate::heartbeat::parse_master_url(accounts_url)?;
    let body = format!("{{\"ticket\":\"{ticket}\"}}");
    let (status, resp) = crate::heartbeat::http_request(&master, "POST", "/v1/auth/verify", &[], Some(&body))?;
    match status {
        200 => json_str_field(&resp, "name").ok_or_else(|| "the list service sent no name".to_owned()),
        401 => Err("ticket is not valid or was already used".to_owned()),
        other => Err(format!("list service answered HTTP {other}")),
    }
}

/// Reads one string field from a flat JSON object (our own Worker's reply).
fn json_str_field(json: &str, key: &str) -> Option<String> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('\u{FFFD}'));
                }
                'n' | 'r' | 't' => out.push(' '),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}
const ADMIN_HELP: &str = "Admin: /kick <player> [reason]   /ban <player> [reason]   /unban <name>   /announce <text>   /give <player> cash|bank <amount>   /give <player> weapon <name>   /take <player> cash|bank|weapon ...   /inv <player>   /update-notice <seconds> <reason>   /update-cancel";

/// The sender id of commands typed in the server console. Never given to a player.
pub const CONSOLE_ID: u16 = 0;

/// Console commands run on the server thread (the rest are handled by the executable).
pub const CONSOLE_SERVER_COMMANDS: [&str; 13] =
    ["ban", "unban", "bans", "announce", "say", "give", "take", "inv", "money", "kick", "save", "update-notice", "update-cancel"];

/// Seconds left at which an update countdown tells everyone.
const NOTICE_MARKS: [u32; 8] = [60, 30, 10, 5, 4, 3, 2, 1];

/// A running `update-notice` countdown.
#[derive(Clone, Debug)]
pub struct RestartCountdown {
    pub ends: Instant,
    pub reason: String,
    /// First entry of [`NOTICE_MARKS`] not told yet.
    next: usize,
}

/// What a countdown wants at a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountdownStep {
    Wait,
    Notice(u32),
    Done,
}

impl RestartCountdown {
    /// Starts at `seconds` (1..=3600); the first notice goes out at once.
    pub fn new(now: Instant, seconds: u32, reason: &str) -> Self {
        let secs = seconds.clamp(1, 3600);
        Self { ends: now + std::time::Duration::from_secs(u64::from(secs)), reason: reason.to_owned(), next: 0 }
    }

    pub fn step(&mut self, now: Instant) -> CountdownStep {
        let left = self.ends.saturating_duration_since(now);
        if left.is_zero() {
            return CountdownStep::Done;
        }
        let left = left.as_secs() as u32 + u32::from(left.subsec_nanos() > 0);
        if self.next == 0 {
            // The opening notice, then only marks below it.
            while self.next < NOTICE_MARKS.len() && NOTICE_MARKS[self.next] >= left {
                self.next += 1;
            }
            return CountdownStep::Notice(left);
        }
        if self.next < NOTICE_MARKS.len() && left <= NOTICE_MARKS[self.next] {
            while self.next < NOTICE_MARKS.len() && NOTICE_MARKS[self.next] >= left {
                self.next += 1;
            }
            return CountdownStep::Notice(left);
        }
        CountdownStep::Wait
    }
}

/// Console replies and the update countdown.
#[derive(Debug, Default)]
pub struct Ops {
    /// Replies to the console command being run ([`CONSOLE_ID`]).
    console_out: Vec<String>,
    restart: Option<RestartCountdown>,
    /// The countdown reached 0: the executable shuts down like `stop`.
    shutdown_requested: bool,
}

/// Names (lowercase) and IPs refused at the door, kept in `bans.txt` (`name` or `ip:<addr>` lines).
#[derive(Clone, Debug, Default)]
pub struct Bans {
    names: BTreeSet<String>,
    ips: BTreeSet<IpAddr>,
    file: Option<PathBuf>,
}

impl Bans {
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut b = Self { file, ..Self::default() };
        if let Some(text) = b.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(';') && !l.starts_with('#')) {
                match line.strip_prefix("ip:").map(|ip| ip.trim().parse::<IpAddr>()) {
                    Some(Ok(ip)) => {
                        b.ips.insert(ip);
                    }
                    Some(Err(_)) => {}
                    None => {
                        b.names.insert(line.to_lowercase());
                    }
                }
            }
        }
        b
    }

    pub fn len(&self) -> usize {
        self.names.len() + self.ips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Loopback (tunnel, LAN bridge) addresses are never matched: everyone shares them.
    pub fn is_banned(&self, name: &str, ip: IpAddr) -> bool {
        self.names.contains(&name.to_lowercase()) || (!ip.is_loopback() && self.ips.contains(&ip))
    }

    fn add(&mut self, name: &str, ip: Option<IpAddr>) -> std::io::Result<()> {
        self.names.insert(name.to_lowercase());
        if let Some(ip) = ip.filter(|ip| !ip.is_loopback()) {
            self.ips.insert(ip);
        }
        self.save()
    }

    /// Removes `name` (and the IP banned with it is kept: unban by IP by editing the file).
    fn remove(&mut self, name: &str) -> std::io::Result<bool> {
        let gone = self.names.remove(&name.to_lowercase());
        if gone {
            self.save()?;
        }
        Ok(gone)
    }

    /// Every entry as written in the file.
    pub fn entries(&self) -> Vec<String> {
        self.names.iter().cloned().chain(self.ips.iter().map(|ip| format!("ip:{ip}"))).collect()
    }

    /// Writes the file (crash-safe).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(f) = &self.file else { return Ok(()) };
        let mut text = String::from("; Vice Link bans: one player name or ip:<address> per line\n");
        for n in &self.names {
            text.push_str(n);
            text.push('\n');
        }
        for ip in &self.ips {
            text.push_str(&format!("ip:{ip}\n"));
        }
        crate::fsutil::write_atomic(f, text.as_bytes())
    }
}

/// [`split_target`] for the other command modules.
pub(super) fn split_target_pub(rest: &str) -> (String, String) {
    split_target(rest)
}

/// Drops control characters and outer spaces.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned()
}

/// Splits `"name rest"` or `"\"two words\" rest"` into the player token and the rest.
fn split_target(rest: &str) -> (String, String) {
    let rest = rest.trim_start();
    if let Some(q) = rest.strip_prefix('"')
        && let Some((name, after)) = q.split_once('"')
    {
        return (name.to_owned(), after.trim().to_owned());
    }
    match rest.split_once(char::is_whitespace) {
        Some((a, b)) => (a.to_owned(), b.trim().to_owned()),
        None => (rest.to_owned(), String::new()),
    }
}

impl Server {
    /// A player by `#id`, id, exact name (case ignored) or a prefix only one name has.
    pub(super) fn find_player(&self, token: &str) -> Option<u16> {
        let t = token.trim().trim_start_matches('#');
        if t.is_empty() {
            return None;
        }
        if let Ok(id) = t.parse::<u16>()
            && self.clients.iter().any(|c| c.id == id)
        {
            return Some(id);
        }
        if let Some(c) = self.clients.iter().find(|c| c.name.eq_ignore_ascii_case(t)) {
            return Some(c.id);
        }
        let low = t.to_lowercase();
        let mut hits = self.clients.iter().filter(|c| c.name.to_lowercase().starts_with(&low));
        match (hits.next(), hits.next()) {
            (Some(c), None) => Some(c.id),
            _ => None,
        }
    }

    pub(super) fn name_of(&self, id: u16) -> String {
        if id == CONSOLE_ID {
            return "Server".to_owned();
        }
        self.clients.iter().find(|c| c.id == id).map_or_else(|| format!("Player {id}"), |c| c.name.clone())
    }

    /// Queues `payload` (stamped `stamp`) to player `id` and flushes it.
    pub(super) fn send_event(&mut self, id: u16, stamp: u16, payload: EventPayload, now: Instant) -> Vec<Datagram> {
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return Vec::new() };
        self.clients[i].reliable.enqueue(stamp, payload);
        self.flush_reliable_for(i, now)
    }

    /// Sends `who` the place next to `to`, if `to` has been seen somewhere.
    fn grant_teleport(&mut self, who: u16, to: u16, now: Instant) -> Vec<Datagram> {
        let Some(pos) = self.clients.iter().find(|c| c.id == to).and_then(|c| c.pos()) else {
            return self.tell(who, "Their position isn't known yet; try again in a moment", now);
        };
        self.cfg.logger.info(format!("[teleport] {} -> {}", self.name_of(who), self.name_of(to)));
        self.send_event(who, 0, encode_teleport(to, pos), now)
    }

    /// Applies finished `/auth` checks (called from `tick`).
    pub(super) fn finish_account_checks(&mut self, now: Instant) -> Vec<Datagram> {
        let mut out = Vec::new();
        while let Ok((id, asked_as, result)) = self.account_checks.rx.try_recv() {
            // The id may belong to someone else by now: only the same player gets it.
            let Some(c) = self.clients.iter_mut().find(|c| c.id == id && c.name == asked_as) else { continue };
            match result {
                Ok(account) => {
                    // Also drop bidi/zero-width marks, which `is_control` lets through.
                    let account: String = clean(&account)
                        .chars()
                        .filter(|c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'))
                        .take(32)
                        .collect();
                    self.cfg.logger.info(format!("[account] {asked_as} (id={id}) verified as Fluxer {account}"));
                    c.account = Some(account.clone());
                    out.extend(self.tell(id, &format!("Account verified: {account}"), now));
                    out.extend(self.econ_attach(id, now));
                }
                Err(e) => {
                    self.cfg.logger.warn(format!("[account] {asked_as} (id={id}) not verified: {e}"));
                    out.extend(self.tell(id, "Your account could not be verified", now));
                }
            }
        }
        out
    }

    pub(super) fn tell(&mut self, id: u16, text: &str, now: Instant) -> Vec<Datagram> {
        if id == CONSOLE_ID {
            self.ops.console_out.push(text.to_owned());
            return Vec::new();
        }
        self.send_event(id, 0, encode_info(text), now)
    }

    fn extras(&self, id: u16) -> bool {
        self.clients.iter().any(|c| c.id == id && c.caps & caps::SERVER_EXTRAS != 0)
    }

    /// Runs one `/command` from `sender`. Every outcome answers the sender with something.
    pub(super) fn run_command(&mut self, sender: u16, raw: &str, now: Instant) -> Vec<Datagram> {
        let raw = clean(raw);
        let (cmd, rest) = match raw.split_once(char::is_whitespace) {
            Some((c, r)) => (c.to_lowercase(), r.trim().to_owned()),
            None => (raw.to_lowercase(), String::new()),
        };
        let admin = sender == CONSOLE_ID || self.clients.iter().any(|c| c.id == sender && c.is_admin);
        let me = self.name_of(sender);
        if let Some(out) = self.econ_command(sender, &cmd, &rest, admin, now) {
            return out;
        }
        let mut out = Vec::new();
        match cmd.as_str() {
            "/w" | "/whisper" | "/msg" | "/pm" | "/tell" => {
                let (who, text) = split_target(&rest);
                if text.is_empty() {
                    return self.tell(sender, "Usage: /w <player> <text>", now);
                }
                let Some(to) = self.find_player(&who) else {
                    return self.tell(sender, &format!("No player called '{who}' here"), now);
                };
                if to == sender {
                    return self.tell(sender, "That's you", now);
                }
                let incoming = if self.extras(to) {
                    (0, encode_whisper(sender, false, &text))
                } else {
                    (sender, EventPayload::Chat { text: format!("(whisper) {text}") })
                };
                out.extend(self.send_event(to, incoming.0, incoming.1, now));
                out.extend(self.send_event(sender, 0, encode_whisper(to, true, &text), now));
                self.cfg.logger.info(format!("[chat] whisper {me} -> {}", self.name_of(to)));
            }
            "/me" => {
                if rest.is_empty() {
                    return self.tell(sender, "Usage: /me <action>", now);
                }
                let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
                for id in ids {
                    let ev = if self.extras(id) {
                        (0, encode_emote(sender, &rest))
                    } else {
                        (sender, EventPayload::Chat { text: format!("* {rest}") })
                    };
                    out.extend(self.send_event(id, ev.0, ev.1, now));
                }
            }
            "/l" | "/local" | "/near" | "/nearby" => {
                if rest.is_empty() {
                    return self.tell(sender, "Usage: /l <text> (heard within a short distance)", now);
                }
                let Some(at) = self.clients.iter().find(|c| c.id == sender).and_then(|c| c.pos()) else {
                    return self.tell(sender, "Your position isn't known yet; try again in a moment", now);
                };
                let reach = self.cfg.nearby_chat_m;
                let near: Vec<u16> = self
                    .clients
                    .iter()
                    .filter(|c| c.id != sender && c.pos().is_some_and(|p| vec3_dist(p, at) <= reach))
                    .map(|c| c.id)
                    .collect();
                for &id in &near {
                    let ev = if self.extras(id) {
                        (0, encode_nearby(sender, &rest))
                    } else {
                        (sender, EventPayload::Chat { text: format!("(nearby) {rest}") })
                    };
                    out.extend(self.send_event(id, ev.0, ev.1, now));
                }
                out.extend(self.send_event(sender, 0, encode_nearby(sender, &rest), now));
                if near.is_empty() {
                    out.extend(self.tell(sender, &format!("Nobody within {reach:.0} m heard that"), now));
                }
            }
            "/tp" | "/goto" => {
                let Some(to) = self.find_player(rest.trim()) else {
                    return self.tell(sender, &format!("No player called '{}' here", rest.trim()), now);
                };
                if to == sender {
                    return self.tell(sender, "That's you", now);
                }
                let mode = if admin { TeleportMode::On } else { self.cfg.teleport };
                match mode {
                    TeleportMode::Off => return self.tell(sender, "Teleport is off on this server", now),
                    TeleportMode::On => out.extend(self.grant_teleport(sender, to, now)),
                    TeleportMode::Ask => {
                        if !self.extras(to) {
                            return self.tell(sender, "They can't answer teleport asks (older mod)", now);
                        }
                        self.teleport_asks.insert(to, (sender, now));
                        out.extend(self.send_event(to, 0, encode_teleport_ask(sender), now));
                        let them = self.name_of(to);
                        out.extend(self.tell(sender, &format!("Asked {them}; waiting for them to accept"), now));
                        self.cfg.logger.info(format!("[teleport] {me} asked to go to {them}"));
                    }
                }
            }
            "/duel" | "/1v1" => out.extend(self.duel_command(sender, &rest, now)),
            "/duelrules" => out.extend(self.duel_rules(sender, &rest, admin, now)),
            "/forfeit" | "/giveup" => out.extend(self.end_duel_of(sender, "forfeited", now)),
            "/accept" | "/deny" if self.duel_answer_pending(sender, now) => {
                out.extend(self.duel_answer(sender, cmd == "/accept", now));
            }
            "/accept" | "/deny" => {
                let ask = self.teleport_asks.remove(&sender).filter(|(from, at)| {
                    now.saturating_duration_since(*at) <= TELEPORT_ASK_TTL && self.clients.iter().any(|c| c.id == *from)
                });
                let Some((from, _)) = ask else {
                    return self.tell(sender, "Nobody is asking to teleport to you", now);
                };
                let from_name = self.name_of(from);
                if cmd == "/accept" {
                    out.extend(self.grant_teleport(from, sender, now));
                    out.extend(self.tell(sender, &format!("{from_name} is on the way"), now));
                } else {
                    out.extend(self.tell(from, &format!("{me} said no to the teleport"), now));
                    out.extend(self.tell(sender, "Teleport refused", now));
                }
            }
            "/auth" => {
                if self.cfg.accounts_url.is_empty() {
                    // Mods send this on every join; a server that doesn't check stays quiet.
                    return Vec::new();
                }
                if rest.len() != 32 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return self.tell(sender, "Usage: /auth <ticket> (sent by the mod when you are signed in)", now);
                }
                let (url, ticket, tx, verify) =
                    (self.cfg.accounts_url.clone(), rest.to_ascii_lowercase(), self.account_checks.tx.clone(), self.account_checks.verifier.clone());
                let asked_as = me.clone();
                let spawned = std::thread::Builder::new().name("mp-account-check".into()).spawn(move || {
                    let _ = tx.send((sender, asked_as, verify(&url, &ticket)));
                });
                if spawned.is_err() {
                    return self.tell(sender, "Your account could not be verified", now);
                }
            }
            "/players" | "/who" => {
                let mut line = String::new();
                let list: Vec<String> = self
                    .clients
                    .iter()
                    .map(|c| match &c.account {
                        Some(a) if *a != c.name => format!("#{} {} [{a}] ({} ms)", c.id, c.name, c.ping_ms),
                        Some(_) => format!("#{} {} [verified] ({} ms)", c.id, c.name, c.ping_ms),
                        None => format!("#{} {} ({} ms)", c.id, c.name, c.ping_ms),
                    })
                    .collect();
                for item in list {
                    if line.len() + item.len() + 3 > 150 {
                        out.extend(self.tell(sender, &std::mem::take(&mut line), now));
                    }
                    if !line.is_empty() {
                        line.push_str(" | ");
                    }
                    line.push_str(&item);
                }
                if !line.is_empty() {
                    out.extend(self.tell(sender, &line, now));
                }
            }
            "/help" | "/?" => {
                out.extend(self.tell(sender, HELP, now));
                if admin {
                    out.extend(self.tell(sender, ADMIN_HELP, now));
                }
            }
            "/login" => {
                if self.cfg.admin_password.is_empty() {
                    return self.tell(sender, "This server has no admins", now);
                }
                if admin {
                    return self.tell(sender, "You are already admin", now);
                }
                if rest == self.cfg.admin_password {
                    if let Some(c) = self.clients.iter_mut().find(|c| c.id == sender) {
                        c.is_admin = true;
                    }
                    self.cfg.logger.info(format!("[admin] {me} (id={sender}) logged in as admin"));
                    out.extend(self.tell(sender, "You are admin now. /help lists your commands", now));
                } else {
                    let fails = self.clients.iter_mut().find(|c| c.id == sender).map_or(0, |c| {
                        c.login_failures = c.login_failures.saturating_add(1);
                        c.login_failures
                    });
                    self.cfg.logger.warn(format!("[admin] wrong /login password from {me} (id={sender}), {fails}/{MAX_LOGIN_FAILURES}"));
                    if fails >= MAX_LOGIN_FAILURES {
                        return self.kick(sender, Some("Too many wrong admin passwords"), now);
                    }
                    out.extend(self.tell(sender, "Wrong password", now));
                }
            }
            "/kick" | "/ban" if admin => {
                let (who, reason) = split_target(&rest);
                let Some(target) = self.find_player(&who) else {
                    return self.tell(sender, &format!("No player called '{who}' here"), now);
                };
                if target == sender {
                    return self.tell(sender, "You can't do that to yourself", now);
                }
                let name = self.name_of(target);
                let ban = cmd == "/ban";
                let note = match (ban, reason.is_empty()) {
                    (true, true) => "Banned by an admin".to_owned(),
                    (true, false) => format!("Banned: {reason}"),
                    (false, true) => "Kicked by an admin".to_owned(),
                    (false, false) => format!("Kicked: {reason}"),
                };
                if ban {
                    let ip = self.clients.iter().find(|c| c.id == target).map(|c| c.addr.ip());
                    if let Err(e) = self.bans.add(&name, ip) {
                        self.cfg.logger.error(format!("[admin] cannot save bans: {e}"));
                    }
                }
                self.cfg.logger.info(format!("[admin] {me} {} {name} (id={target}){}", if ban { "banned" } else { "kicked" }, if reason.is_empty() { String::new() } else { format!(": {reason}") }));
                out.extend(self.kick(target, Some(&note), now));
                let text = format!("{name} was {} by {me}", if ban { "banned" } else { "kicked" });
                let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
                for id in ids {
                    out.extend(self.tell(id, &text, now));
                }
            }
            "/unban" if admin => {
                let (who, _) = split_target(&rest);
                let text = match self.bans.remove(&who) {
                    Ok(true) => format!("{who} can join again"),
                    Ok(false) => format!("'{who}' is not banned"),
                    Err(e) => {
                        self.cfg.logger.error(format!("[admin] cannot save bans: {e}"));
                        format!("{who} can join again (not saved: {e})")
                    }
                };
                self.cfg.logger.info(format!("[admin] {me} /unban {who}"));
                out.extend(self.tell(sender, &text, now));
            }
            "/announce" if admin => {
                if rest.is_empty() {
                    return self.tell(sender, "Usage: /announce <text>", now);
                }
                self.cfg.logger.info(format!("[admin] {me} announced"));
                let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
                for id in ids {
                    out.extend(self.tell(id, &format!("[Server] {rest}"), now));
                }
            }
            "/update-notice" if admin => {
                let (secs, reason) = split_target(&rest);
                let Ok(secs) = secs.parse::<u32>() else {
                    return self.tell(sender, "Usage: /update-notice <seconds> <reason>", now);
                };
                let reason = if reason.is_empty() { "Server update".to_owned() } else { reason };
                self.cfg.logger.info(format!("[admin] {me} started an update countdown: {secs} s, {reason}"));
                self.ops.restart = Some(RestartCountdown::new(now, secs, &reason));
                out.extend(self.restart_tick(now));
                out.extend(self.tell(sender, "Countdown started (/update-cancel stops it)", now));
            }
            "/update-cancel" if admin => {
                if self.ops.restart.take().is_none() {
                    return self.tell(sender, "No update countdown is running", now);
                }
                self.cfg.logger.info(format!("[admin] {me} cancelled the update countdown"));
                let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
                for id in ids {
                    out.extend(self.send_event(id, 0, encode_update_notice(0, ""), now));
                    out.extend(self.tell(id, "[Server] Update cancelled", now));
                }
                out.extend(self.tell(sender, "Update countdown cancelled", now));
            }
            "/kick" | "/ban" | "/unban" | "/announce" | "/update-notice" | "/update-cancel" => {
                out.extend(self.tell(sender, "Admins only (/login <password>)", now));
            }
            _ => {
                out.extend(self.tell(sender, &format!("Unknown command {cmd}. Type /help"), now));
            }
        }
        out
    }
}

impl Server {
    /// Tells everyone a restart is coming. The single place restart notices go out (a later
    /// version may send a countdown event here instead of a chat line).
    pub fn broadcast_restart_notice(&mut self, seconds_left: u32, reason: &str, now: Instant) -> Vec<Datagram> {
        // The banner counts down by itself; each mark re-syncs it. Chat keeps a line only at 10 s and up.
        let text = format!("[Server] Server update in {seconds_left} s: {reason}");
        let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.send_event(id, 0, encode_update_notice(seconds_left, reason), now));
            if seconds_left >= 10 {
                out.extend(self.tell(id, &text, now));
            }
        }
        out
    }

    /// Runs the update countdown (called from `tick`).
    pub(super) fn restart_tick(&mut self, now: Instant) -> Vec<Datagram> {
        let Some(mut cd) = self.ops.restart.take() else { return Vec::new() };
        match cd.step(now) {
            CountdownStep::Wait => {
                self.ops.restart = Some(cd);
                Vec::new()
            }
            CountdownStep::Notice(left) => {
                let out = self.broadcast_restart_notice(left, &cd.reason, now);
                self.ops.restart = Some(cd);
                out
            }
            CountdownStep::Done => {
                self.cfg.logger.info(format!("[admin] update countdown finished, shutting down: {}", cd.reason));
                self.ops.shutdown_requested = true;
                Vec::new()
            }
        }
    }

    /// `true` once (after an update countdown ended): the host should shut down like `stop`.
    pub fn take_shutdown_request(&mut self) -> bool {
        std::mem::take(&mut self.ops.shutdown_requested)
    }

    /// Runs one console line (`ban Bob cheating`) as an admin. Replies come from
    /// [`Server::take_console_out`].
    pub fn console_command(&mut self, line: &str, now: Instant) -> Vec<Datagram> {
        let line = clean(line);
        let (cmd, rest) = match line.split_once(char::is_whitespace) {
            Some((c, r)) => (c.to_lowercase(), r.trim().to_owned()),
            None => (line.to_lowercase(), String::new()),
        };
        match cmd.as_str() {
            "bans" => {
                let list = self.bans.entries();
                let text = if list.is_empty() { "Nobody is banned".to_owned() } else { format!("Banned ({}): {}", list.len(), list.join(", ")) };
                self.tell(CONSOLE_ID, &text, now)
            }
            "save" => {
                self.economy.ledger.save();
                let text = match self.bans.save() {
                    Ok(()) => format!("Saved bans and economy ({} players)", self.economy.ledger.len()),
                    Err(e) => {
                        self.cfg.logger.error(format!("[admin] cannot save bans: {e}"));
                        format!("Could not save bans: {e}")
                    }
                };
                self.tell(CONSOLE_ID, &text, now)
            }
            "say" if !rest.is_empty() => {
                let ids: Vec<u16> = self.clients.iter().map(|c| c.id).collect();
                let mut out = Vec::new();
                for id in ids {
                    out.extend(self.tell(id, &format!("Server: {rest}"), now));
                }
                self.cfg.logger.info("[admin] Server said something in chat");
                out.extend(self.tell(CONSOLE_ID, &format!("Said to {} players", self.clients.len()), now));
                out
            }
            "ban" if !rest.is_empty() && self.find_player(&split_target(&rest).0).is_none() => {
                // Not here: ban the name so they can't come back.
                let (who, _) = split_target(&rest);
                if let Err(e) = self.bans.add(&who, None) {
                    self.cfg.logger.error(format!("[admin] cannot save bans: {e}"));
                }
                self.cfg.logger.info(format!("[admin] Server banned {who} (not online)"));
                self.tell(CONSOLE_ID, &format!("{who} is not online; the name is banned"), now)
            }
            "money" => self.run_command(CONSOLE_ID, &format!("/inv {rest}"), now),
            c if CONSOLE_SERVER_COMMANDS.contains(&c) => self.run_command(CONSOLE_ID, &format!("/{cmd} {rest}"), now),
            _ => self.tell(CONSOLE_ID, &format!("Unknown command: {cmd} (type 'help')"), now),
        }
    }

    /// Replies collected for the console since the last call.
    pub fn take_console_out(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ops.console_out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spends the ticket `worker_list_and_sign_in_roundtrip` (mp crate) left behind, against
    /// the same local Worker; skipped unless `VICELINK_WORKER_URL` is set.
    #[test]
    #[ignore]
    fn worker_verifies_a_ticket_once() {
        let Ok(base) = std::env::var("VICELINK_WORKER_URL") else { return };
        let ticket = std::fs::read_to_string(std::env::temp_dir().join("g2mp_ticket.txt")).unwrap();
        assert_eq!(super::verify_ticket_http(&base, ticket.trim()).as_deref(), Ok("Tide"));
        assert!(super::verify_ticket_http(&base, ticket.trim()).is_err());
    }

    #[test]
    fn json_str_field_reads_escapes() {
        let j = r#"{"account_id":"fluxer:1","name":"Ti\"de \u00e9"}"#;
        assert_eq!(super::json_str_field(j, "name").as_deref(), Some("Ti\"de é"));
        assert_eq!(super::json_str_field(j, "nope"), None);
        assert_eq!(super::json_str_field(r#"{"name":"cut"#, "name"), None);
    }

    #[test]
    fn split_target_handles_quotes() {
        assert_eq!(split_target("Bob hi there"), ("Bob".into(), "hi there".into()));
        assert_eq!(split_target("\"Big Bob\" hi"), ("Big Bob".into(), "hi".into()));
        assert_eq!(split_target("Bob"), ("Bob".into(), String::new()));
    }

    #[test]
    fn bans_roundtrip_and_skip_loopback() {
        let dir = std::env::temp_dir().join(format!("g2mp_bans_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("bans.txt");
        let _ = std::fs::remove_file(&f);
        let mut b = Bans::load(Some(f.clone()));
        let lo: IpAddr = "127.0.0.1".parse().unwrap();
        let ext: IpAddr = "8.8.4.4".parse().unwrap();
        b.add("Griefer", Some(lo)).unwrap();
        b.add("Other", Some(ext)).unwrap();
        assert!(b.is_banned("griefer", "1.2.3.4".parse().unwrap()));
        assert!(!b.is_banned("Someone", lo), "loopback is never banned");
        assert!(b.is_banned("Someone", ext));
        let again = Bans::load(Some(f.clone()));
        assert_eq!(again.len(), 3);
        let mut again = again;
        assert!(again.remove("GRIEFER").unwrap());
        assert!(!Bans::load(Some(f)).is_banned("griefer", lo));
    }

    #[test]
    fn countdown_notices_then_done() {
        let t0 = Instant::now();
        let s = std::time::Duration::from_secs;
        let mut cd = RestartCountdown::new(t0, 60, "New version");
        assert_eq!(cd.step(t0), CountdownStep::Notice(60));
        assert_eq!(cd.step(t0 + s(1)), CountdownStep::Wait);
        assert_eq!(cd.step(t0 + s(30)), CountdownStep::Notice(30));
        assert_eq!(cd.step(t0 + s(31)), CountdownStep::Wait);
        assert_eq!(cd.step(t0 + s(50)), CountdownStep::Notice(10));
        // A late tick skips the marks it missed.
        assert_eq!(cd.step(t0 + s(57)), CountdownStep::Notice(3));
        assert_eq!(cd.step(t0 + s(57) + std::time::Duration::from_millis(500)), CountdownStep::Wait);
        assert_eq!(cd.step(t0 + s(58)), CountdownStep::Notice(2));
        assert_eq!(cd.step(t0 + s(59)), CountdownStep::Notice(1));
        assert_eq!(cd.step(t0 + s(60)), CountdownStep::Done);
        let mut short = RestartCountdown::new(t0, 7, "x");
        assert_eq!(short.step(t0), CountdownStep::Notice(7));
        assert_eq!(short.step(t0 + s(2)), CountdownStep::Notice(5));
    }

    #[test]
    fn console_runs_admin_commands_and_the_countdown() {
        let t0 = Instant::now();
        let mut srv = Server::new(crate::Config::default(), t0);
        srv.console_command("ban Ghost", t0);
        assert!(srv.bans.is_banned("ghost", "203.0.113.9".parse().unwrap()));
        srv.console_command("bans", t0);
        assert_eq!(srv.take_console_out().last().map(String::as_str), Some("Banned (1): ghost"));
        srv.console_command("unban ghost", t0);
        assert_eq!(srv.take_console_out(), vec!["ghost can join again".to_owned()]);
        srv.console_command("kick Nobody", t0);
        assert_eq!(srv.take_console_out(), vec!["No player called 'Nobody' here".to_owned()]);
        srv.console_command("w Bob hi", t0);
        assert_eq!(srv.take_console_out(), vec!["Unknown command: w (type 'help')".to_owned()]);

        srv.console_command("update-cancel", t0);
        assert_eq!(srv.take_console_out(), vec!["No update countdown is running".to_owned()]);
        srv.console_command("update-notice 2 New version", t0);
        assert!(srv.take_console_out()[0].starts_with("Countdown started"));
        srv.console_command("update-cancel", t0);
        assert_eq!(srv.take_console_out(), vec!["Update countdown cancelled".to_owned()]);
        let _ = srv.tick(t0 + std::time::Duration::from_secs(3));
        assert!(!srv.take_shutdown_request(), "cancelled");

        srv.console_command("update-notice 2 New version", t0);
        let _ = srv.tick(t0 + std::time::Duration::from_secs(1));
        assert!(!srv.take_shutdown_request());
        let _ = srv.tick(t0 + std::time::Duration::from_secs(2));
        assert!(srv.take_shutdown_request());
        assert!(!srv.take_shutdown_request(), "only once");
    }
}

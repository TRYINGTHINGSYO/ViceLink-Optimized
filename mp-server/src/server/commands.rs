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
use crate::session_events::{encode_emote, encode_info, encode_nearby, encode_teleport, encode_teleport_ask, encode_whisper};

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
const ADMIN_HELP: &str = "Admin: /kick <player> [reason]   /ban <player> [reason]   /unban <name>   /announce <text>   /give <player> cash|bank <amount>   /give <player> weapon <name>   /take <player> cash|bank|weapon ...   /inv <player>";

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

    fn add(&mut self, name: &str, ip: IpAddr) {
        self.names.insert(name.to_lowercase());
        if !ip.is_loopback() {
            self.ips.insert(ip);
        }
        self.save();
    }

    /// Removes `name` (and the IP banned with it is kept: unban by IP by editing the file).
    fn remove(&mut self, name: &str) -> bool {
        let gone = self.names.remove(&name.to_lowercase());
        if gone {
            self.save();
        }
        gone
    }

    fn save(&self) {
        let Some(f) = &self.file else { return };
        let mut text = String::from("; Vice Link bans: one player name or ip:<address> per line\n");
        for n in &self.names {
            text.push_str(n);
            text.push('\n');
        }
        for ip in &self.ips {
            text.push_str(&format!("ip:{ip}\n"));
        }
        let _ = std::fs::write(f, text);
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
        let admin = self.clients.iter().any(|c| c.id == sender && c.is_admin);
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
                if ban && let Some(ip) = self.clients.iter().find(|c| c.id == target).map(|c| c.addr.ip()) {
                    self.bans.add(&name, ip);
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
                let text = if self.bans.remove(&who) { format!("{who} can join again") } else { format!("'{who}' is not banned") };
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
            "/kick" | "/ban" | "/unban" | "/announce" => {
                out.extend(self.tell(sender, "Admins only (/login <password>)", now));
            }
            _ => {
                out.extend(self.tell(sender, &format!("Unknown command {cmd}. Type /help"), now));
            }
        }
        out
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
        b.add("Griefer", lo);
        b.add("Other", ext);
        assert!(b.is_banned("griefer", "1.2.3.4".parse().unwrap()));
        assert!(!b.is_banned("Someone", lo), "loopback is never banned");
        assert!(b.is_banned("Someone", ext));
        let again = Bans::load(Some(f.clone()));
        assert_eq!(again.len(), 3);
        let mut again = again;
        assert!(again.remove("GRIEFER"));
        assert!(!Bans::load(Some(f)).is_banned("griefer", lo));
    }
}

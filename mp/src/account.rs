// SPDX-License-Identifier: GPL-3.0-or-later
//! Fluxer sign-in (beta.5). The list service (`cloud/`) does the OAuth with Fluxer; the mod only
//! opens the page, polls for the result and keeps the token in `account.dat` next to `mp.ini`
//! (kept out of `mp.ini` so sharing a config never shares the sign-in). On joining a server that
//! checks accounts, a one-use ticket is sent as `/auth <ticket>`; the token itself never leaves
//! this PC except to the list service.
//!
//! shortcut: account.dat is plain text (any program running as this user can read it, as with
//! a browser cookie); wrap it with DPAPI if tokens ever grant more than profile and tickets.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::master::{AuthPoll, auth_poll, auth_start, auth_ticket};

pub const FILE_NAME: &str = "account.dat";
const POLL_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Fluxer name when signed in.
    pub name: Option<String>,
    /// A sign-in is waiting for the browser.
    pub busy: bool,
    /// Last thing worth telling the player ("Finish signing in in your browser", errors).
    pub line: String,
}

struct State {
    status: Status,
    token: Option<String>,
    file: Option<PathBuf>,
    cancel: Option<Arc<AtomicBool>>,
    dirty: bool,
}

static STATE: Mutex<State> =
    Mutex::new(State { status: Status { name: None, busy: false, line: String::new() }, token: None, file: None, cancel: None, dirty: false });

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut g)
}

pub fn status() -> Status {
    with(|s| s.status.clone())
}

pub fn token() -> Option<String> {
    with(|s| s.token.clone())
}

/// Whether the Account page needs a rebuild since the last call.
pub fn take_dirty() -> bool {
    with(|s| std::mem::take(&mut s.dirty))
}

fn set_line(line: impl Into<String>) {
    with(|s| {
        s.status.line = line.into();
        s.dirty = true;
    });
}

/// `name\ntoken` → both, when the token looks like one of ours.
pub fn parse_file(text: &str) -> Option<(String, String)> {
    let mut lines = text.lines();
    let name = crate::master::sanitize_display_text(lines.next()?.trim(), crate::master::MAX_DISPLAY_CHARS);
    let token = lines.next()?.trim().to_owned();
    let ok = !name.is_empty()
        && !token.is_empty()
        && token.len() <= 1024
        && token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    ok.then_some((name, token))
}

/// Loads `account.dat` from the data folder (once at start).
pub fn load(data_dir: &Path) {
    let file = data_dir.join(FILE_NAME);
    let saved = std::fs::read_to_string(&file).ok().and_then(|t| parse_file(&t));
    with(|s| {
        s.file = Some(file);
        if let Some((name, token)) = saved {
            s.status.name = Some(name);
            s.token = Some(token);
        }
        s.dirty = true;
    });
}

fn store(name: &str, token: &str) -> Result<(), String> {
    let file = with(|s| s.file.clone()).ok_or("no data folder")?;
    std::fs::write(&file, format!("{name}\n{token}\n")).map_err(|e| format!("cannot save {}: {e}", file.display()))
}

pub fn sign_out() {
    let file = with(|s| {
        s.status = Status { line: "Signed out".into(), ..Status::default() };
        s.token = None;
        if let Some(c) = s.cancel.take() {
            c.store(true, Ordering::Release);
        }
        s.dirty = true;
        s.file.clone()
    });
    if let Some(f) = file {
        let _ = std::fs::remove_file(f);
    }
}

pub fn cancel() {
    with(|s| {
        if let Some(c) = s.cancel.take() {
            c.store(true, Ordering::Release);
        }
        s.status.busy = false;
        s.status.line = "Sign-in cancelled".into();
        s.dirty = true;
    });
}

/// Opens `url` in the default browser.
fn open_browser(url: &str) -> bool {
    // url.dll takes the URL as one argument, so nothing in it reaches a shell.
    std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).spawn().is_ok()
}

/// Starts a sign-in on its own thread; `log` gets the outcome (never the token).
pub fn begin_sign_in(master_url: String, log: impl Fn(String) + Send + 'static) {
    let cancel = Arc::new(AtomicBool::new(false));
    let started = with(|s| {
        if s.status.busy {
            return false;
        }
        s.status.busy = true;
        s.status.line = "Contacting the server list...".into();
        s.cancel = Some(cancel.clone());
        s.dirty = true;
        true
    });
    if !started {
        return;
    }
    let run = move || {
        let result = (|| -> Result<Option<(String, String)>, String> {
            let start = auth_start(&master_url)?;
            if !open_browser(&start.url) {
                return Err("could not open the browser".into());
            }
            set_line("Finish signing in in your browser");
            let deadline = Instant::now() + Duration::from_secs(start.expires_in_secs.clamp(30, 900));
            while Instant::now() < deadline {
                std::thread::sleep(POLL_EVERY);
                if cancel.load(Ordering::Acquire) {
                    return Ok(None);
                }
                if let AuthPoll::Done { token, name } = auth_poll(&master_url, &start)? {
                    return Ok(Some((name, token)));
                }
            }
            Err("the sign-in took too long".into())
        })();
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match result {
            Ok(Some((name, token))) => {
                let saved = store(&name, &token);
                log(format!("[account] signed in as {name}{}", saved.as_ref().err().map(|e| format!(" (not saved: {e})")).unwrap_or_default()));
                crate::toasts::push(crate::toasts::ToastKind::Friend, format!("Signed in as {name}"), Instant::now());
                with(|s| {
                    s.status = Status { name: Some(name), busy: false, line: String::new() };
                    s.token = Some(token);
                    s.cancel = None;
                    s.dirty = true;
                });
            }
            Ok(None) => {}
            Err(e) => {
                log(format!("[account] sign-in failed: {e}"));
                with(|s| {
                    s.status.busy = false;
                    s.status.line = format!("Sign-in failed: {e}");
                    s.cancel = None;
                    s.dirty = true;
                });
            }
        }
    };
    if std::thread::Builder::new().name("mp-account-sign-in".into()).spawn(run).is_err() {
        with(|s| {
            s.status.busy = false;
            s.status.line = "Sign-in failed: no thread".into();
            s.dirty = true;
        });
    }
}

/// After joining a server that checks accounts: fetch a ticket and hand back `/auth <ticket>`.
/// A rejected token (expired, revoked) signs us out so the menu says so.
pub fn request_join_ticket(master_url: String, send: impl FnOnce(String) + Send + 'static, log: impl Fn(String) + Send + 'static) {
    let Some(token) = token() else { return };
    let _ = std::thread::Builder::new().name("mp-account-ticket".into()).spawn(move || match auth_ticket(&master_url, &token) {
        Ok(ticket) => send(format!("/auth {ticket}")),
        Err(e) => {
            log(format!("[account] no join ticket: {e}"));
            if e.starts_with("HTTP 401") {
                sign_out();
                set_line("Your sign-in expired; sign in again");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_file_roundtrip_and_rejects_junk() {
        assert_eq!(parse_file("Tide\nabc.DEF-_1\n"), Some(("Tide".into(), "abc.DEF-_1".into())));
        assert_eq!(parse_file("Tide\n"), None);
        assert_eq!(parse_file("Tide\nbad token\n"), None);
        assert_eq!(parse_file("\nabc\n"), None);
    }
}

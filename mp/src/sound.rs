// SPDX-License-Identifier: GPL-3.0-or-later
//! Invite sounds. Two kinds:
//! - the game's own UI sounds ([`GAME_SOUNDS`]): pairs the game's scripts play with
//!   `_AUDIO_SOUND_SET_SOUND_PLAY_FRONTEND`. Their names aren't in the game files (hashes only),
//!   so the player picks one by ear in Settings; they play on the game thread ([`service`]);
//! - the Vice Link chime, synthesized here and played with `PlaySoundW` (async, from memory),
//!   also the fallback when a game sound can't be made.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

use gottwoapples_game::entity::GameThread;
use gottwoapples_game::natives::{self, Arg, rva};

use crate::sync::TickCtx;

/// (sound set hash, sound hash, script it came from), as read from the game's scripts.
pub const GAME_SOUNDS: [(u32, u32, &str); 17] = [
    (0x52056AAE, 0xE7D00E40, "shared"),
    (0x52056AAE, 0x3CA3713B, "shared"),
    (0x52056AAE, 0x41E9CBBB, "shared"),
    (0x1141A368, 0xA5012EDE, "shared"),
    (0xD39AE863, 0xBBCEAB2F, "shared"),
    (0x43FE0BF9, 0x7D0521A1, "gamemodes"),
    (0x76AD0D2D, 0x4645AFA1, "gamemodes.story000"),
    (0x76AD0D2D, 0xD16426A3, "gamemodes.story000"),
    (0x3461C276, 0x9D3D0108, "clublaunchparty"),
    (0x3461C276, 0x586FF7C8, "clublaunchparty"),
    (0xA60496BD, 0xAE6482EB, "coastguardraid"),
    (0xC23C7271, 0x3B47C916, "introboatchase"),
    (0x4241802A, 0xD01DD451, "safehousemovefurniture"),
    (0xCC61D195, 0x248BC16F, "airportheistdrone"),
    (0x8A9837AD, 0xFF7DCAC4, "airportheistdrone"),
    (0x8A9837AD, 0xC794A752, "airportheistdrone"),
    (0xD74F8E3C, 0xCE45A843, "airportheisttrainingmontage"),
];

/// 1-based index into [`GAME_SOUNDS`] waiting for the game thread (0 = none).
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// The last game sound id we made (-1 = none), freed before the next one.
static LAST_SOUND: AtomicI64 = AtomicI64::new(-1);

/// The game's script sound table (RVA, 16 slots of 0x80; read from the PLAY_FRONTEND handler 0x04C0F5C0).
/// PLAY only sets slot+0x79 = 1; the game's update (0x04862C40) plays it once vtable+0x20 says "ready".
const SOUND_TABLE_RVA: usize = 0x0AA5_2808;
const WATCH_FOR: std::time::Duration = std::time::Duration::from_secs(3);

/// Slot being watched after a play: (sound id, started, last state seen). Main tick only.
static WATCH: std::sync::Mutex<Option<(u32, std::time::Instant, String)>> = std::sync::Mutex::new(None);

/// What the game's slot says: the play flag, the entity link, and which "ready" check it runs.
fn slot_state(title_base: usize, sound: u32) -> String {
    use gottwoapples_game::mem::veh_read;
    if sound >= 16 || title_base == 0 {
        return format!("slot {sound} out of the table");
    }
    let e = title_base + SOUND_TABLE_RVA + sound as usize * 0x80;
    let vt = veh_read::<u64>(e).unwrap_or(0) as usize;
    let ready_fn = if vt > title_base { veh_read::<u64>(vt + 0x20).map_or(0, |f| (f as usize).wrapping_sub(title_base)) } else { 0 };
    format!(
        "vtable {:#x} ready_fn {:#x} +0x10={:#x} play(+0x79)={} +0x7a={} entity(+0x74)={:#x} +0x7c={:#x}",
        vt.wrapping_sub(title_base),
        ready_fn,
        veh_read::<u32>(e + 0x10).unwrap_or(0xdead),
        veh_read::<u8>(e + 0x79).unwrap_or(0xff),
        veh_read::<u8>(e + 0x7a).unwrap_or(0xff),
        veh_read::<u32>(e + 0x74).unwrap_or(0xdead),
        veh_read::<u32>(e + 0x7c).unwrap_or(0xdead),
    )
}

/// After a play: one log line now, one whenever the slot changes, one at the end (finds why it is silent).
fn watch_step(ctx: &TickCtx<'_>) -> Option<String> {
    let mut w = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let (sound, since, last) = w.as_mut()?;
    let now = slot_state(ctx.title_base as usize, *sound);
    let age = ctx.now.saturating_duration_since(*since);
    let done = age >= WATCH_FOR;
    let line = (done || now != *last).then(|| format!("[sound] slot {sound} after {} ms: {now}{}", age.as_millis(), if done { " (end of watch)" } else { "" }));
    *last = now;
    if done {
        *w = None;
    }
    line
}

/// The player's invite sound (from `mp.ini` `invite_sound`).
static CHOICE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

pub fn set_invite_choice(n: u8) {
    CHOICE.store(n, Ordering::Relaxed);
}

/// Plays the player's invite sound. `false` only when the chime could not start.
pub fn invite() -> bool {
    play_choice(CHOICE.load(Ordering::Relaxed))
}

/// Labels for the Settings choice: index 0 is the chime, `n` is `GAME_SOUNDS[n - 1]`.
pub fn choice_labels() -> Vec<String> {
    std::iter::once("Vice Link Chime".to_owned()).chain((1..=GAME_SOUNDS.len()).map(|n| format!("Game Sound {n}"))).collect()
}

/// Plays invite sound `choice` (0 = chime). `false` only when the chime could not start; a game
/// sound is queued for [`service`], which logs what happened and falls back to the chime.
pub fn play_choice(choice: u8) -> bool {
    match usize::from(choice) {
        0 => chime(),
        n if n <= GAME_SOUNDS.len() => {
            PENDING.store(n, Ordering::Relaxed);
            true
        }
        _ => chime(),
    }
}

/// Game thread, every frame: plays a queued game sound. Returns a log line when it did something.
pub fn service(ctx: &TickCtx<'_>, gt: &GameThread) -> Option<String> {
    let n = PENDING.swap(0, Ordering::Relaxed);
    if n == 0 {
        return watch_step(ctx);
    }
    let (set_hash, sound_hash, from) = GAME_SOUNDS[n - 1];
    let call = |key: &str, fallback: u64, args: &[Arg]| natives::call(gt, ctx.title_base, ctx.rvas.get(key).unwrap_or(fallback), args);
    // shortcut: a set is made per play and never freed (no set cleanup native found); fine for a
    // few invites a session, cache the set id if this ever plays often.
    let prev = LAST_SOUND.swap(-1, Ordering::Relaxed);
    if prev >= 0 {
        let _ = call("native.audio_sound_set_sound_cleanup", rva::AUDIO_SOUND_SET_SOUND_CLEANUP, &[Arg::U32(prev as u32)]);
    }
    let fail = |why: String| {
        let chimed = chime();
        Some(format!("[sound] game sound {n} ({set_hash:#010x}/{sound_hash:#010x} from {from}) failed: {why}; played the chime instead ({chimed})"))
    };
    let Some(set) = call("native.audio_sound_set_create", rva::AUDIO_SOUND_SET_CREATE, &[Arg::U32(set_hash)]).map(natives::ret_i32) else {
        return fail("sound set call refused".into());
    };
    if set < 0 {
        return fail(format!("sound set id {set}"));
    }
    let Some(sound) = call("native.audio_sound_set_sound_create", rva::AUDIO_SOUND_SET_SOUND_CREATE, &[Arg::U32(set as u32), Arg::U32(sound_hash)]).map(natives::ret_i32) else {
        return fail("sound call refused".into());
    };
    if sound < 0 {
        return fail(format!("sound id {sound} (set {set})"));
    }
    let played = call("native.audio_sound_set_sound_play_frontend", rva::AUDIO_SOUND_SET_SOUND_PLAY_FRONTEND, &[Arg::U32(sound as u32)]).is_some();
    LAST_SOUND.store(i64::from(sound), Ordering::Relaxed);
    let state = slot_state(ctx.title_base as usize, sound as u32);
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some((sound as u32, ctx.now, state.clone()));
    Some(format!("[sound] game sound {n} ({set_hash:#010x}/{sound_hash:#010x} from {from}): set {set}, sound {sound}, play {}; slot: {state}", if played { "sent" } else { "REFUSED" }))
}

const RATE: u32 = 22_050;

/// A soft two-note chime (A5 then E6, bell-like decay), 16-bit mono WAV bytes.
fn chime_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        let notes = [(880.0f32, 0.0f32), (1318.5, 0.12)];
        let len = (RATE as f32 * 0.55) as usize;
        let mut pcm = Vec::with_capacity(len);
        for i in 0..len {
            let t = i as f32 / RATE as f32;
            let mut v = 0.0f32;
            for (f, start) in notes {
                if t >= start {
                    let u = t - start;
                    // Quick attack, bell decay, a little second harmonic for warmth.
                    let env = (u / 0.006).min(1.0) * (-u * 7.5).exp();
                    v += env * ((std::f32::consts::TAU * f * u).sin() + 0.25 * (std::f32::consts::TAU * 2.0 * f * u).sin());
                }
            }
            pcm.push((v * 0.22 * 32767.0).clamp(-32768.0, 32767.0) as i16);
        }
        wav_bytes(&pcm)
    })
}

fn wav_bytes(pcm: &[i16]) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// Plays the invite chime (returns at once). `false` when Windows could not start it.
pub fn chime() -> bool {
    #[cfg(not(windows))]
    return true;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let wav = chime_wav();
        // SAFETY: with SND_MEMORY the "name" is a pointer to a complete WAV image; the bytes live
        // in a static for the life of the process, so async playback never reads freed memory.
        unsafe { PlaySoundW(wav.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_cover_the_chime_and_every_game_sound() {
        let labels = choice_labels();
        assert_eq!(labels.len(), GAME_SOUNDS.len() + 1);
        assert_eq!(labels[0], "Vice Link Chime");
        assert!(play_choice(3));
        assert_eq!(PENDING.swap(0, Ordering::Relaxed), 3);
    }

    #[test]
    fn chime_is_a_valid_quiet_wav() {
        let w = chime_wav();
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes([w[4], w[5], w[6], w[7]]) as usize, w.len() - 8);
        let peak = w[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap();
        assert!(peak > 3000 && peak < 16000, "audible but soft: {peak}");
    }
}

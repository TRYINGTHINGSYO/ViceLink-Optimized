// SPDX-License-Identifier: GPL-3.0-or-later
//! Short UI sounds made in code (beta.7). The game's own UI sound names are not known for this
//! build (no mod plays one we could check), so the duel invite chime is synthesized here and
//! played with `PlaySoundW` (async, from memory): it never blocks the game thread.

use std::sync::OnceLock;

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

/// Plays the invite chime (returns at once).
pub fn chime() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let wav = chime_wav();
        // SAFETY: with SND_MEMORY the "name" is a pointer to a complete WAV image; the bytes live
        // in a static for the life of the process, so async playback never reads freed memory.
        unsafe { PlaySoundW(wav.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

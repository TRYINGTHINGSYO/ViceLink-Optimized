// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

/// Game folder (`VICELINK_GAME_DIR`) and SparkIV reference pixels (`VICELINK_ICON_REF`: raw RGBA
/// files `pool_<key>.rgba` / `ui_<name>.rgba`) for the dev-machine test; skipped when unset.
fn env_dir(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name).map(Into::into).filter(|p: &std::path::PathBuf| p.is_dir())
}

fn compare(name: &str, got: &[u8], want: &[u8]) {
    assert_eq!(got.len(), want.len(), "{name}: size");
    let diff = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    let bad = got.chunks(4).zip(want.chunks(4)).filter(|(a, b)| a != b).count();
    eprintln!("{name}: max diff {diff}, {bad} pixels differ");
    assert!(diff <= 1, "{name}: decode differs from SparkIV by {diff}");
}

#[test]
fn pool_and_ui_pictures_match_sparkiv() {
    let (Some(game), Some(r)) = (env_dir("VICELINK_GAME_DIR"), env_dir("VICELINK_ICON_REF")) else { return };
    let files = GameFiles::in_dir(&game).expect("game files in VICELINK_GAME_DIR");
    let r = r.display();
    let mut pool = Pool::open(&files.ttpf).unwrap();
    for key in [0x15e2_3c21_ac10_4d17u64, 0x16ed_360c_794b_791b, 0xd048_64ad_8454_e412, 0x0005_768b_a5c1_af78] {
        let (fmt, w, h, blocks) = pool.mip0(key).unwrap();
        compare(&format!("pool {key:016x} fmt {fmt}"), &bc::decode(fmt, &blocks, w, h).unwrap(), &std::fs::read(format!("{r}/pool_{key:016x}.rgba")).unwrap());
    }
    let all = [Dict::Blips, Dict::HudTextures, Dict::PausemenuTextures, Dict::ControlsCore];
    let t = std::time::Instant::now();
    let dicts = load_dicts(&files, &all).unwrap();
    eprintln!("dictionaries read in {:?}", t.elapsed());
    for (d, n) in [(Dict::Blips, "blip_emoji_fire"), (Dict::PausemenuTextures, "index_settings"), (Dict::ControlsCore, "checkbox_tick"), (Dict::HudTextures, "player_status_health")] {
        let (res, ss) = &dicts[&d];
        let (fmt, w, h, blocks) = ztd::find(res, *ss, n).unwrap();
        compare(&format!("{n} fmt {fmt}"), &bc::decode(fmt, &blocks, w, h).unwrap(), &std::fs::read(format!("{r}/ui_{n}.rgba")).unwrap());
    }
}

#[test]
fn atlas_layout_and_cells() {
    // A 4x4 opaque red square becomes a 30x30 white UI cell centered in the 128x32 cell.
    let px = [255u8, 0, 0, 255].repeat(16);
    let c = cell(&px, 4, 4, true);
    let at = |x: usize, y: usize| &c[(y * CELL_W + x) * 4..][..4];
    assert_eq!(at(64, 16), [255, 255, 255, 255]);
    assert_eq!(at(49, 0)[3], 0, "1 px border on top");
    assert_eq!(at(48, 1)[3], 0, "centered: x 49..79");
    assert_eq!(at(49, 1)[3], 255);
    // Colour art keeps its colour and fills the cell height.
    let c = cell(&px, 4, 4, false);
    assert_eq!(&c[(16 * CELL_W + 64) * 4..][..4], [255, 0, 0, 255]);
    // 17 cells -> 16 columns, 2 rows.
    let a = atlas(&(0..17).map(|k| (k, vec![k as u8; CELL_W * CELL_H * 4])).collect::<Vec<_>>());
    assert_eq!(&a[..4], b"G2AI");
    let u = |o: usize| u32::from_le_bytes(a[o..o + 4].try_into().unwrap());
    assert_eq!((u(4), u(8), u(12)), (2048, 32, 17));
    let base = 16 + 17 * 4;
    assert_eq!(a.len(), base + 2048 * 64 * 4);
    assert_eq!(a[base + (32 * 2048) * 4], 16, "cell 16 starts row 2");
    assert_eq!(a[base + 128 * 4], 1, "cell 1 is right of cell 0");
}

#[test]
fn stamp_changes_with_the_icon_list() {
    let a = [Icon { key: 0x100, art: Art::Pool(1), white: false }];
    let b = [Icon { key: 0x100, art: Art::Pool(2), white: false }];
    assert_ne!(stamp(&a), stamp(&b));
    assert_eq!(stamp(&a), stamp(&a));
}

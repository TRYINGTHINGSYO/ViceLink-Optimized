// SPDX-License-Identifier: GPL-3.0-or-later
//! Weapon attachments and taking a weapon away (0.14.0), through the game's own natives.
//!
//! Studied in the 1.0.2.1 exe (plans/دراسة-مزامنة-المال-والأسلحة-والأغراض.md):
//! - `GET_WEAPON_OBJECT_FROM_PED(ped)` (`0x04A87B70`) gives the weapon in hand as a handle.
//! - `_GET_MODIFIER_KEYS_OF_OBJECT(obj, &array)` (`0x04A848B0` -> `0x4AAF1D0`) fills the array
//!   the cell points at when its capacity fits (count `+0x08`, capacity `+0x0C`, element size
//!   `+0x10`, keys from `+0x28`), else it would make a new one: ours holds [`CAPACITY`].
//! - `_ADD_WEAPON_OBJECT_COMPONENTS(obj, array)` (`0x04A7E7C0` -> `0x4ABDAB0`) reads the same
//!   layout (the array itself, not a cell).
//! - A weapon goes with `_REMOVE_WEAPON_FROM_PED_BY_GUID(ped, &guid, joaat("default"))`, the
//!   guid from `_INVENTORY_FIND_GUID_FROM_ITEMID(inventory of the ped, weapon hash)`.

use crate::entity::{GameThread, ScriptHandle};
use crate::natives::{self, Arg};

pub const GET_WEAPON_OBJECT_FROM_PED: u64 = 0x04A8_7B70;
pub const GET_MODIFIER_KEYS_OF_OBJECT: u64 = 0x04A8_48B0;
pub const ADD_WEAPON_OBJECT_COMPONENTS: u64 = 0x04A7_E7C0;
pub const REMOVE_WEAPON_FROM_PED_BY_GUID: u64 = 0x04A8_D3D0;
pub const INVENTORY_GET_INVENTORY_ID_FROM_PED: u64 = 0x03E8_A2D0;
pub const INVENTORY_FIND_GUID_FROM_ITEMID: u64 = 0x03E8_9E90;
/// `joaat("default")`, the reason scripts pass when they take a weapon.
pub const REASON_DEFAULT: u32 = 0xE4DF_46D5;
/// Keys our array holds (the game keeps at most 40 per weapon).
pub const CAPACITY: usize = 256;

/// An array in the game's layout, owned by us.
#[repr(C, align(16))]
struct KeyArray {
    head: [u32; 10],
    keys: [u32; CAPACITY],
}

impl KeyArray {
    fn new(keys: &[u32]) -> Box<Self> {
        let mut a = Box::new(Self { head: [0; 10], keys: [0; CAPACITY] });
        let n = keys.len().min(CAPACITY);
        a.head[2] = n as u32; // +0x08 count
        a.head[3] = CAPACITY as u32; // +0x0C capacity
        a.head[4] = 4; // +0x10 element size
        a.keys[..n].copy_from_slice(&keys[..n]);
        a
    }

    fn keys(&self) -> Vec<u32> {
        self.keys[..(self.head[2] as usize).min(CAPACITY)].to_vec()
    }
}

/// The weapon object in `ped`'s hand (`None`: nothing in hand or the call failed).
pub fn weapon_object(gt: &GameThread, base: u64, ped: ScriptHandle) -> Option<ScriptHandle> {
    let h = natives::ret_handle(natives::call(gt, base, GET_WEAPON_OBJECT_FROM_PED, &[Arg::Handle(ped)])?);
    (h.is_valid() && !h.has_unsettled_guid_lane()).then_some(h)
}

/// The attachment keys on weapon object `obj`.
pub fn read_mods(gt: &GameThread, base: u64, obj: ScriptHandle) -> Option<Vec<u32>> {
    let arr = KeyArray::new(&[]);
    let mut cell: u64 = &*arr as *const KeyArray as u64;
    let ok = natives::call(gt, base, GET_MODIFIER_KEYS_OF_OBJECT, &[Arg::Handle(obj), Arg::U64(&mut cell as *mut u64 as u64)]).is_some_and(natives::ret_bool);
    // The game only swaps the cell for its own array when ours is too small, which [`CAPACITY`]
    // rules out; if it ever did, its array is left alone (never freed by us).
    (ok && cell == &*arr as *const KeyArray as u64).then(|| arr.keys())
}

/// Puts `keys` on weapon object `obj`.
pub fn add_mods(gt: &GameThread, base: u64, obj: ScriptHandle, keys: &[u32]) -> bool {
    if keys.is_empty() {
        return true;
    }
    let arr = KeyArray::new(keys);
    natives::call(gt, base, ADD_WEAPON_OBJECT_COMPONENTS, &[Arg::Handle(obj), Arg::U64(&*arr as *const KeyArray as u64)]).is_some_and(natives::ret_bool)
}

/// Takes `weapon` from `ped`. `false` when the game had no such weapon item for it.
pub fn remove_weapon(gt: &GameThread, base: u64, ped: ScriptHandle, weapon: u32) -> bool {
    let Some(inv) = natives::call(gt, base, INVENTORY_GET_INVENTORY_ID_FROM_PED, &[Arg::Handle(ped)]).map(natives::ret_i32) else {
        return false;
    };
    if inv < 0 {
        return false;
    }
    let Some(guid) = natives::call(gt, base, INVENTORY_FIND_GUID_FROM_ITEMID, &[Arg::I32(inv), Arg::U32(weapon)]) else {
        return false;
    };
    if guid == [0, 0] {
        return false;
    }
    natives::call(gt, base, REMOVE_WEAPON_FROM_PED_BY_GUID, &[Arg::Handle(ped), Arg::U64(guid.as_ptr() as u64), Arg::U32(REASON_DEFAULT)]).is_some()
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_array_has_the_game_layout() {
        let a = super::KeyArray::new(&[7, 9]);
        let p = &*a as *const super::KeyArray as *const u8;
        // SAFETY: reading our own boxed struct.
        unsafe {
            assert_eq!(*(p.add(0x08) as *const u32), 2);
            assert_eq!(*(p.add(0x0C) as *const u32), super::CAPACITY as u32);
            assert_eq!(*(p.add(0x10) as *const u32), 4);
            assert_eq!(*(p.add(0x28) as *const u32), 7);
            assert_eq!(*(p.add(0x2C) as *const u32), 9);
        }
        assert_eq!(a.keys(), vec![7, 9]);
    }
}

//! GTA+ membership reported active inside the title, built in.
//!
//! From BingYanchi's GTA+ unlock in skuza-oss/vodka#582
//! (https://github.com/skuza-oss/vodka/pull/582#issuecomment-7742037727),
//! as packaged by the standalone larp-gta-plus-unlock mod: two detours in
//! this build — the membership query answers active for membership kind 0,
//! and the product-status query answers active for the GTA+ product key
//! `0x24fbbfb7` (620478391, at +0x10 of the product record); every other
//! argument goes to the title's own function unchanged.
//!
//! The setting `gta_plus_unlock` (on unless asked off) is asked on every
//! call, so turning it off in the menu hands the queries straight back.
//! A title function that already starts with a jump is left alone: the
//! standalone mod loaded from `bin\mods` before the engine was installed
//! has detoured it first, and detouring again would chain this hook onto
//! the mod's trampoline. In that case the mod's answer stands and the
//! setting has no say until the mod is removed.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use larp_game::hooks::Function;

/// The membership kind the title asks about for GTA+.
const MEMBERSHIP_KIND: u32 = 0;
/// The product key GTA+ is identified by in the product-status query.
const PRODUCT_KEY: u32 = 0x24fb_bfb7;
/// Where that key sits in the product record.
const PRODUCT_KEY_AT: usize = 0x10;

/// `(user, membership_kind) -> status`.
const MEMBERSHIP: Function = Function {
    rva: 0x19c_f6b0,
    // push rsi; push rdi; push rbx; sub rsp, 20h.
    entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};
/// `(context, product) -> status`.
const PRODUCT_STATUS: Function = Function {
    rva: 0x19c_f670,
    // push rsi; sub rsp, 20h.
    entry: &[0x56, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};

type Membership = unsafe extern "system" fn(u32, u32) -> u8;
type ProductStatus = unsafe extern "system" fn(usize, *const u8) -> u8;

static ON: AtomicBool = AtomicBool::new(true);
static ENGINES_MEMBERSHIP: AtomicUsize = AtomicUsize::new(0);
static ENGINES_PRODUCT_STATUS: AtomicUsize = AtomicUsize::new(0);

pub fn set(on: bool) {
    ON.store(on, Release);
}

pub fn on() -> bool {
    ON.load(Acquire)
}

/// Whether the membership kind is the one answered active.
fn active_kind(kind: u32) -> bool {
    kind == MEMBERSHIP_KIND
}

/// Whether the product key is GTA+'s.
fn active_key(key: u32) -> bool {
    key == PRODUCT_KEY
}

unsafe extern "system" fn membership(user: u32, kind: u32) -> u8 {
    if on() && active_kind(kind) {
        return 1;
    }
    // SAFETY: install publishes the title's own function before this hook is reachable.
    let engine: Membership = unsafe { std::mem::transmute(ENGINES_MEMBERSHIP.load(Acquire)) };
    // SAFETY: the same arguments and ABI as the title's function.
    unsafe { engine(user, kind) }
}

unsafe extern "system" fn product_status(context: usize, product: *const u8) -> u8 {
    if on() {
        // SAFETY: the title's own function reads this same field of its product argument.
        let key = unsafe { product.add(PRODUCT_KEY_AT).cast::<u32>().read_unaligned() };
        if active_key(key) {
            return 1;
        }
    }
    // SAFETY: install publishes the title's own function before this hook is reachable.
    let engine: ProductStatus = unsafe { std::mem::transmute(ENGINES_PRODUCT_STATUS.load(Acquire)) };
    // SAFETY: the same arguments and ABI as the title's function.
    unsafe { engine(context, product) }
}

/// What a title entry holds: its own prologue, a detour jump already in
/// place (the standalone mod's, loaded before us), or other code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum There {
    Ours,
    Detoured,
    Other,
}

/// # Safety
/// `at` is the first `entry.len()` bytes of mapped title code.
unsafe fn there(at: usize, entry: &[u8]) -> There {
    // SAFETY: by contract.
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, entry.len()) };
    if found == entry {
        There::Ours
    } else if found.first() == Some(&0xE9) {
        // A five-byte jump is how every detour here (and the mod's) begins.
        There::Detoured
    } else {
        There::Other
    }
}

/// # Safety
/// See [`super::install`]. Never fails the start: this is an optional
/// feature, and a mod in `bin\mods` may already have done it.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract; both entries are read before anything is written.
    let (held_membership, held_product) = unsafe {
        (
            there(base + MEMBERSHIP.rva, MEMBERSHIP.entry),
            there(base + PRODUCT_STATUS.rva, PRODUCT_STATUS.entry),
        )
    };
    match (held_membership, held_product) {
        (There::Ours, There::Ours) => {}
        (There::Detoured, _) | (_, There::Detoured) => {
            tracing::warn!("the engine: GTA+ is already detoured by a mod in bin\\mods; the built-in unlock steps aside");
            return Ok(());
        }
        _ => {
            tracing::warn!("the engine: GTA+ unlock: this build's entries are not as expected; not installed");
            return Ok(());
        }
    }
    // SAFETY: by contract; the bytes were just compared, and nothing of the title runs yet.
    unsafe {
        if let Err(why) = super::before(base, &MEMBERSHIP, membership as *const () as usize, &ENGINES_MEMBERSHIP, "the GTA+ membership query") {
            tracing::warn!("the engine: GTA+ unlock: {why}");
            return Ok(());
        }
        if let Err(why) = super::before(base, &PRODUCT_STATUS, product_status as *const () as usize, &ENGINES_PRODUCT_STATUS, "the GTA+ product-status query") {
            tracing::warn!("the engine: GTA+ unlock: {why}");
        }
    }
    tracing::info!("the engine: GTA+ unlock is in place (gta_plus_unlock)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// (The switches are the whole program's.)
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn only_the_gta_plus_kind_and_key_are_answered_active() {
        assert!(active_kind(MEMBERSHIP_KIND));
        assert!(!active_kind(1));
        assert!(active_key(PRODUCT_KEY));
        assert_eq!(PRODUCT_KEY, 620_478_391);
        assert!(!active_key(740_672_017));
    }

    #[test]
    fn an_entry_is_recognised_as_ours_detoured_or_other() {
        let entry = MEMBERSHIP.entry;
        let mut ours = entry.to_vec();
        // SAFETY: this test's own bytes.
        assert_eq!(unsafe { there(ours.as_ptr() as usize, entry) }, There::Ours);
        ours[0] = 0xE9;
        // SAFETY: as above.
        assert_eq!(unsafe { there(ours.as_ptr() as usize, entry) }, There::Detoured);
        ours[0] = 0x90;
        // SAFETY: as above.
        assert_eq!(unsafe { there(ours.as_ptr() as usize, entry) }, There::Other);
    }

    #[test]
    fn the_queries_answer_gta_plus_and_forward_the_rest() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe extern "system" fn engine_membership(user: u32, kind: u32) -> u8 {
            (user + kind) as u8
        }
        unsafe extern "system" fn engine_product(_context: usize, product: *const u8) -> u8 {
            // SAFETY: the test's own record, key +0x10 from its start.
            let key = unsafe { product.add(PRODUCT_KEY_AT).cast::<u32>().read_unaligned() };
            (key & 0xFF) as u8
        }
        ENGINES_MEMBERSHIP.store(engine_membership as *const () as usize, Release);
        ENGINES_PRODUCT_STATUS.store(engine_product as *const () as usize, Release);

        let mut record = [0u8; 0x14];
        record[PRODUCT_KEY_AT..PRODUCT_KEY_AT + 4].copy_from_slice(&PRODUCT_KEY.to_le_bytes());
        // SAFETY: the test's own records and functions, of the titles' signatures.
        unsafe {
            set(true);
            assert_eq!(membership(7, MEMBERSHIP_KIND), 1, "GTA+ kind is active, not forwarded");
            assert_eq!(membership(7, 1), 8, "another kind reaches the title's function");
            assert_eq!(product_status(0, record.as_ptr()), 1, "the GTA+ key is active");
            record[PRODUCT_KEY_AT] = 0x42;
            assert_eq!(product_status(0, record.as_ptr()), 0x42, "another key reaches the title's function");
            set(false);
            assert_eq!(membership(7, MEMBERSHIP_KIND), 7, "off: even GTA+ is forwarded");
            set(true);
        }
    }
}

//! The Rockstar Account Linking Reward reported owned, built in.
//!
//! From BingYanchi's reward DLL in skuza-oss/vodka#582
//! (https://github.com/skuza-oss/vodka/pull/582#issuecomment-7854621294),
//! as reimplemented by the standalone larp-rsg-account mod. This is not
//! the store-licence answer (`system::title`'s owned list): the title
//! asks about this reward (product 740672017, `0x2c25c211`) in two
//! functions of its own, and the mod's two checked writes are what make
//! them report the active level:
//!
//! - at `0x292aa70`, the check's `sete al` becomes `mov al,1; nop`, so
//!   the reward's key always returns the active level;
//! - at `0x9ddd80`, the call in the reward query becomes `mov eax,1`, so
//!   the tracked state is stored as active.
//!
//! Both whole patterns (29 and 47 bytes) are compared with the image
//! before anything is written. The setting `rsg_account_reward` is read
//! once, at install: patched code cannot be unpatched from the menu, so
//! a change there counts from the next start. If the patterns already
//! hold the patched bytes, the standalone mod in `bin\mods` (loaded
//! before this install) has applied them and nothing is written again.
use std::sync::atomic::{AtomicBool, Ordering::*};

/// The product check: compares a product's key at +0x10 with the reward's
/// and returns a level from the state at +0x78.
const CHECK_AT: usize = 0x292_aa70;
/// cmp [rcx+78h], 1; mov cl, 2; sete al; xor r8d, r8d; sub cl, al;
/// cmp [rdx+10h], 2c25c211h; movzx eax, cl; cmovne eax, r8d; ret.
const CHECK_CODE: [u8; 29] = [
    0x83, 0x79, 0x78, 0x01, 0xB1, 0x02, 0x0F, 0x94, 0xC0, 0x45, 0x31, 0xC0, 0x28, 0xC1, 0x81, 0x7A, 0x10, 0x11, 0xC2,
    0x25, 0x2C, 0x0F, 0xB6, 0xC1, 0x41, 0x0F, 0x45, 0xC0, 0xC3,
];
/// The reward's product key, 740672017.
const PRODUCT_KEY: u32 = 0x2c25_c211;
// The checked pattern compares exactly this key.
const _: () = assert!(
    u32::from_le_bytes([CHECK_CODE[17], CHECK_CODE[18], CHECK_CODE[19], CHECK_CODE[20]]) == PRODUCT_KEY
);
/// The `sete al` in [`CHECK_CODE`], at [`CHECK_OFFSET`].
const CHECK_ORIGINAL: [u8; 3] = [0x0F, 0x94, 0xC0];
/// `mov al, 1; nop`: the reward is always at the active level.
const CHECK_PATCHED: [u8; 3] = [0xB0, 0x01, 0x90];
const CHECK_OFFSET: usize = 6;

/// The state query: calls the check at `0x292a9c0`, then stores
/// `2 - result` at +0x78 when it differs.
const QUERY_AT: usize = 0x09D_DD80;
/// push rsi; sub rsp, 20h; mov rsi, rcx; call 292a9c0h; movzx eax, al;
/// mov edx, 2; sub edx, eax; cmp edx, [rsi+78h]; jne 9ddda2h; add rsp, 20h;
/// pop rsi; ret; mov [rsi+78h], edx; lea r8d, [rax+rax+1]; mov edx, 2c25c211h.
const QUERY_CODE: [u8; 47] = [
    0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE, 0xE8, 0x33, 0xCC, 0xF4, 0x01, 0x0F, 0xB6, 0xC0, 0xBA, 0x02, 0x00,
    0x00, 0x00, 0x29, 0xC2, 0x3B, 0x56, 0x78, 0x75, 0x06, 0x48, 0x83, 0xC4, 0x20, 0x5E, 0xC3, 0x89, 0x56, 0x78, 0x44,
    0x8D, 0x44, 0x00, 0x01, 0xBA, 0x11, 0xC2, 0x25, 0x2C,
];
/// The `call 292a9c0h` in [`QUERY_CODE`], at [`QUERY_OFFSET`].
const QUERY_ORIGINAL: [u8; 5] = [0xE8, 0x33, 0xCC, 0xF4, 0x01];
/// `mov eax, 1`: the call's result is always 1.
const QUERY_PATCHED: [u8; 5] = [0xB8, 0x01, 0x00, 0x00, 0x00];
const QUERY_OFFSET: usize = 8;

static ON: AtomicBool = AtomicBool::new(true);

pub fn set(on: bool) {
    ON.store(on, Release);
}

pub fn on() -> bool {
    ON.load(Acquire)
}

/// `code` with `patched` written over it at `offset` (the same length).
fn with_patch<const N: usize>(code: [u8; N], offset: usize, patched: &[u8]) -> [u8; N] {
    let mut out = code;
    out[offset..offset + patched.len()].copy_from_slice(patched);
    out
}

/// What the two sites hold: the title's own code, the reward patches
/// already applied (by the standalone mod), or something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum There {
    Pristine,
    Patched,
    Other,
}

fn there(check: &[u8], query: &[u8]) -> There {
    let patched_check = with_patch(CHECK_CODE, CHECK_OFFSET, &CHECK_PATCHED);
    let patched_query = with_patch(QUERY_CODE, QUERY_OFFSET, &QUERY_PATCHED);
    match (check, query) {
        (c, q) if *c == CHECK_CODE && *q == QUERY_CODE => There::Pristine,
        (c, q) if *c == patched_check && *q == patched_query => There::Patched,
        _ => There::Other,
    }
}

/// # Safety
/// See [`super::install`]. Never fails the start: this is an optional
/// feature, and the standalone mod may already have applied the patches.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if !on() {
        return Ok(());
    }
    // SAFETY: by contract; both patterns are read before anything is written.
    let held = unsafe {
        there(
            std::slice::from_raw_parts((base + CHECK_AT) as *const u8, CHECK_CODE.len()),
            std::slice::from_raw_parts((base + QUERY_AT) as *const u8, QUERY_CODE.len()),
        )
    };
    match held {
        There::Pristine => {}
        There::Patched => {
            tracing::warn!("the engine: the Rockstar account reward is already patched by a mod in bin\\mods; the built-in steps aside");
            return Ok(());
        }
        There::Other => {
            tracing::warn!("the engine: Rockstar account reward: this build's code is not as expected; not patched");
            return Ok(());
        }
    }
    // SAFETY: by contract; the patterns were just compared, and nothing of the title runs yet.
    unsafe {
        let check = super::change(base, CHECK_AT + CHECK_OFFSET, &CHECK_ORIGINAL, &CHECK_PATCHED, "the Rockstar account reward check");
        match check.and_then(|()| {
            super::change(base, QUERY_AT + QUERY_OFFSET, &QUERY_ORIGINAL, &QUERY_PATCHED, "the Rockstar account reward query")
        }) {
            Ok(()) => tracing::info!("the engine: the Rockstar account reward reports owned (rsg_account_reward)"),
            Err(why) => {
                // (Nothing half-applied stands if it can be helped: the check alone
                // would still report the reward, so put its bytes back.)
                let back = super::change(base, CHECK_AT + CHECK_OFFSET, &CHECK_PATCHED, &CHECK_ORIGINAL, "the Rockstar account reward check");
                tracing::warn!("the engine: Rockstar account reward: {why}; {}", if back.is_ok() { "the first write was restored" } else { "the first write could not be restored" });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes each patch replaces are the ones the checked patterns hold.
    #[test]
    fn the_patch_sites_are_inside_the_checked_patterns() {
        assert_eq!(&CHECK_CODE[CHECK_OFFSET..][..CHECK_ORIGINAL.len()], &CHECK_ORIGINAL);
        assert_eq!(&QUERY_CODE[QUERY_OFFSET..][..QUERY_ORIGINAL.len()], &QUERY_ORIGINAL);
    }

    /// A patch keeps its instruction's length, so nothing after it moves.
    #[test]
    fn the_patches_keep_their_length() {
        assert_eq!(CHECK_ORIGINAL.len(), CHECK_PATCHED.len());
        assert_eq!(QUERY_ORIGINAL.len(), QUERY_PATCHED.len());
    }

    /// The key the check compares is the reward's product key.
    #[test]
    fn the_reward_key_is_the_one_in_the_check() {
        assert_eq!(PRODUCT_KEY, 740_672_017);
        let key = u32::from_le_bytes(CHECK_CODE[17..21].try_into().unwrap());
        assert_eq!(key, PRODUCT_KEY);
    }

    /// Both patches are the intended instructions.
    #[test]
    fn the_patched_bytes_are_the_intended_instructions() {
        // mov al, 1; nop
        assert_eq!(CHECK_PATCHED, [0xB0, 1, 0x90]);
        // mov eax, 1
        assert_eq!(QUERY_PATCHED[..2], [0xB8, 1]);
    }

    #[test]
    fn pristine_patched_and_other_code_are_told_apart() {
        assert_eq!(there(&CHECK_CODE, &QUERY_CODE), There::Pristine);
        let check = with_patch(CHECK_CODE, CHECK_OFFSET, &CHECK_PATCHED);
        let query = with_patch(QUERY_CODE, QUERY_OFFSET, &QUERY_PATCHED);
        assert_eq!(there(&check, &query), There::Patched);
        // One site patched and the other not is neither: left alone.
        assert_eq!(there(&check, &QUERY_CODE), There::Other);
        let mut other = QUERY_CODE;
        other[0] ^= 0xFF;
        assert_eq!(there(&CHECK_CODE, &other), There::Other);
    }
}

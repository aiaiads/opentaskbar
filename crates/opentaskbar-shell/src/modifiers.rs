//! Tracks the virtual keys injected by shell chords so held modifiers can
//! always be released, even when a chord fails halfway through or a session
//! lock swallows the key-up events.
//!
//! `taskbar::send_chord` records every successful `SendInput` keydown with
//! [`note_down`] and every key-up with [`note_up`]. On any partial failure it
//! drains the tracker with [`release_all`] and injects the remaining key-ups
//! (finally semantics), so a stuck Win/Ctrl/Alt can never leak into the next
//! user interaction. After an unlock, the app can wire `release_all()` into its
//! `session::install_shell_hooks`/`WM_SESSION` handler through the public
//! `taskbar::release_held_keys()` helper.

use std::sync::Mutex;

/// Virtual keys currently believed to be held down by one of our chords.
/// Insertion order is preserved so key-ups can be injected in reverse order.
static HELD_KEYS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Records a successful keydown. Duplicate downs are ignored so a single key
/// never produces more than one key-up.
pub fn note_down(vk: u16) {
    if let Ok(mut keys) = HELD_KEYS.lock()
        && !keys.contains(&vk)
    {
        keys.push(vk);
    }
}

/// Records a key-up (successful or best-effort) and forgets the key.
pub fn note_up(vk: u16) {
    if let Ok(mut keys) = HELD_KEYS.lock() {
        keys.retain(|&held| held != vk);
    }
}

/// Drains and returns every still-held key, in the original press order.
/// Callers inject a `KEYEVENTF_KEYUP` for each returned key. A second call
/// returns an empty vector, which makes this safe to use as a finally path.
pub fn release_all() -> Vec<u16> {
    HELD_KEYS
        .lock()
        .map(|mut keys| std::mem::take(&mut *keys))
        .unwrap_or_default()
}

/// Number of keys currently tracked. Exposed for diagnostics/tests.
pub fn held_count() -> usize {
    HELD_KEYS.lock().map_or(0, |keys| keys.len())
}

#[cfg(test)]
#[path = "../tests/unit/modifiers_tests.rs"]
mod tests;

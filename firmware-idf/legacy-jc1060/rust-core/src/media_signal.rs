//! Lifetime fence for each music stick's media session (0 USB 1, 1 USB 2).
//! The full MediaLease remains in typed commands; atomic identity is only
//! a revocation check. No PCM slot or Engine is mutated by the SD owner.
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use ruzina_media_session::MediaLease;

/// The sticks a deck may read: USB 1 and USB 2.
pub(crate) const SOURCES: usize = 2;
static SOURCE: [AtomicU32; SOURCES] = [AtomicU32::new(0), AtomicU32::new(0)];
static GENERATION: [AtomicU32; SOURCES] = [AtomicU32::new(0), AtomicU32::new(0)];
static ACTIVE: [AtomicBool; SOURCES] = [AtomicBool::new(false), AtomicBool::new(false)];
static PLAYING: AtomicU32 = AtomicU32::new(0);
static PITCH: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
pub(crate) fn playback(playing: [bool; 2], pitch: [i16; 2]) {
    for i in 0..2 {
        PITCH[i].store(pitch[i] as i32 as u32, Ordering::Relaxed);
    }
    PLAYING.store(
        u32::from(playing[0]) | u32::from(playing[1]) << 1,
        Ordering::Release,
    );
}
pub(crate) fn playing() -> [bool; 2] {
    let mask = PLAYING.load(Ordering::Acquire);
    [mask & 1 != 0, mask & 2 != 0]
}
pub(crate) fn pitch() -> [i16; 2] {
    core::array::from_fn(|i| PITCH[i].load(Ordering::Relaxed) as i16)
}
/// USB 1's media session starts. With the deck engine the client task starts each
/// stick's session itself ([`activate_source`]).
#[cfg(test)]
pub(crate) fn activate(lease: MediaLease) {
    activate_source(0, lease);
}
/// Stick `source`'s media session starts (`source` below [`SOURCES`]).
pub(crate) fn activate_source(source: usize, lease: MediaLease) {
    ACTIVE[source].store(false, Ordering::SeqCst);
    SOURCE[source].store(lease.source.get(), Ordering::SeqCst);
    GENERATION[source].store(lease.generation.get(), Ordering::SeqCst);
    ACTIVE[source].store(true, Ordering::SeqCst);
}
/// USB 1's media session ends.
#[cfg(test)]
pub(crate) fn revoke() {
    revoke_source(0);
}
/// Stick `source`'s media session ends: only the decks reading it stop.
pub(crate) fn revoke_source(source: usize) {
    ACTIVE[source].store(false, Ordering::SeqCst);
    // With no stick left nothing plays. A deck on the other stick plays on: the engine
    // publishes which decks stopped, and flash writes wait while one plays.
    if !ACTIVE.iter().any(|active| active.load(Ordering::SeqCst)) {
        PLAYING.store(0, Ordering::Release);
    }
    // The Web Remote stops listing that stick.
    #[cfg(feature = "web-remote")]
    crate::deck_view::revoke_web_library(source);
}
/// Whether `lease` is the live session of the stick it belongs to.
#[cfg(feature = "deck-engine")]
pub(crate) fn current(lease: MediaLease) -> bool {
    (0..SOURCES).any(|source| {
        ACTIVE[source].load(Ordering::SeqCst)
            && SOURCE[source].load(Ordering::SeqCst) == lease.source.get()
            && GENERATION[source].load(Ordering::SeqCst) == lease.generation.get()
            && ACTIVE[source].load(Ordering::SeqCst)
    })
}
/// Every stick that was read is gone: the decks render silence.
pub(crate) fn muted() -> bool {
    let seen = (0..SOURCES).any(|source| SOURCE[source].load(Ordering::SeqCst) != 0);
    seen && !(0..SOURCES).any(|source| ACTIVE[source].load(Ordering::SeqCst))
}
/// One source of truth for the Library and Web Remote. The bridge updates this
/// under its per-binding check, so a late import cannot label the next stick.
#[cfg(any(feature = "idf-deck-engine", feature = "web-remote"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum StickState {
    Empty,
    Reading,
    Ready,
    Unsupported,
    CatalogError,
    ReadError,
    Removed,
}

#[cfg(any(feature = "idf-deck-engine", feature = "web-remote"))]
static STICKS: [core::sync::atomic::AtomicU8; SOURCES] =
    [const { core::sync::atomic::AtomicU8::new(StickState::Empty as u8) }; SOURCES];

#[cfg(any(feature = "idf-deck-engine", feature = "web-remote"))]
pub(crate) fn set_stick(source: usize, state: StickState) {
    STICKS[source].store(state as u8, Ordering::Release);
}

#[cfg(any(feature = "web-remote", all(feature = "idf-slint-ui", not(test))))]
pub(crate) fn stick_state(source: usize) -> StickState {
    // The owner can also fail before a binding exists. While the failed
    // device is physically present, both views must ask for its removal.
    #[cfg(all(feature = "idf-slint-ui", not(test)))]
    {
        unsafe extern "C" {
            fn ruzina_bridge_stick_failed(source: u32) -> bool;
        }
        // SAFETY: reads the owner's atomic flag. C checks the source.
        if unsafe { ruzina_bridge_stick_failed(source as u32) } {
            return StickState::ReadError;
        }
    }
    use StickState::*;
    let value = STICKS[source].load(Ordering::Acquire);
    [
        Reading,
        Ready,
        Unsupported,
        CatalogError,
        ReadError,
        Removed,
    ]
    .into_iter()
    .find(|state| *state as u8 == value)
    .unwrap_or(Empty)
}
#[cfg(test)]
pub(crate) fn reset() {
    for source in 0..SOURCES {
        SOURCE[source].store(0, Ordering::SeqCst);
        ACTIVE[source].store(false, Ordering::SeqCst);
        #[cfg(any(feature = "idf-deck-engine", feature = "web-remote"))]
        set_stick(source, StickState::Empty);
    }
    PLAYING.store(0, Ordering::Release);
}

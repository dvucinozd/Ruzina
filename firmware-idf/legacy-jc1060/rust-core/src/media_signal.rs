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
#[cfg(any(test, not(feature = "idf-deck-engine")))]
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
#[cfg(any(test, not(feature = "idf-deck-engine")))]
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
/// Whether stick `source`'s media session is live: its tracks can load.
#[cfg(all(feature = "idf-slint-ui", not(test)))]
pub(crate) fn present(source: usize) -> bool {
    ACTIVE[source].load(Ordering::SeqCst)
}
/// Stick `source` was read and is gone: its tracks can no longer load.
#[cfg(all(feature = "idf-slint-ui", not(test)))]
pub(crate) fn gone(source: usize) -> bool {
    SOURCE[source].load(Ordering::SeqCst) != 0 && !present(source)
}
/// Stick `source` is in its slot but could not be read: its owner waits for it to be
/// pulled out before it reads the next one (`main/sd_bridge.c`).
#[cfg(all(feature = "idf-slint-ui", not(test)))]
pub(crate) fn failed(source: usize) -> bool {
    unsafe extern "C" {
        fn ruzina_bridge_stick_failed(source: u32) -> bool;
    }
    // SAFETY: reads a flag; C checks the source.
    unsafe { ruzina_bridge_stick_failed(source as u32) }
}
/// Every stick that was read is gone: the decks render silence.
pub(crate) fn muted() -> bool {
    let seen = (0..SOURCES).any(|source| SOURCE[source].load(Ordering::SeqCst) != 0);
    seen && !(0..SOURCES).any(|source| ACTIVE[source].load(Ordering::SeqCst))
}
/// Whether a stick sits in each slot, as the client task last saw it.
#[cfg(any(feature = "idf-deck-engine", feature = "web-remote", test))]
static ATTACHED: [AtomicBool; SOURCES] = [AtomicBool::new(false), AtomicBool::new(false)];
/// A stick came into slot `source` (`true`) or left it. The client task's side.
#[cfg(any(feature = "idf-deck-engine", all(test, feature = "web-remote")))]
pub(crate) fn attach(source: usize, attached: bool) {
    ATTACHED[source].store(attached, Ordering::Release);
}
/// Whether a stick sits in slot `source`, read or not yet: the Web Remote tells a stick
/// being read from no stick.
#[cfg(feature = "web-remote")]
pub(crate) fn attached(source: usize) -> bool {
    ATTACHED[source].load(Ordering::Acquire)
}
#[cfg(test)]
pub(crate) fn reset() {
    for source in 0..SOURCES {
        SOURCE[source].store(0, Ordering::SeqCst);
        ACTIVE[source].store(false, Ordering::SeqCst);
        ATTACHED[source].store(false, Ordering::Release);
    }
    PLAYING.store(0, Ordering::Release);
}

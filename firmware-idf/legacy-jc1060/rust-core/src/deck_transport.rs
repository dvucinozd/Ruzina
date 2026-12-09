//! Bounded ownership transfer between the USB control and SD producer tasks.
//! No allocation, spinning, or borrowed Rust layout crosses the C ABI.
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};
use ruzina_deck::{DeckLoadGate, LoadPermit};
use ruzina_media_session::MediaLease;

/// A single item. CAS temporarily owns the value; a busy peer is retried on
/// the next task turn. The sender must retain an item if `put` returns it.
pub(crate) struct Slot<T: Copy> {
    state: AtomicU8,
    value: UnsafeCell<Option<T>>,
}
// SAFETY: the CAS serializes all accesses to value; no references escape.
unsafe impl<T: Copy + Send> Sync for Slot<T> {}
impl<T: Copy> Slot<T> {
    pub(crate) const fn new() -> Self {
        Self {
            state: AtomicU8::new(0),
            value: UnsafeCell::new(None),
        }
    }
    pub(crate) fn put(&self, value: T) -> Result<(), T> {
        if self
            .state
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(value);
        }
        // SAFETY: exclusively owns the slot until release publication.
        unsafe { *self.value.get() = Some(value) };
        self.state.store(2, Ordering::Release);
        Ok(())
    }
    pub(crate) fn take(&self) -> Option<T> {
        if self
            .state
            .compare_exchange(2, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return None;
        }
        // SAFETY: exclusively owns the slot, including during reset.
        let value = unsafe { (*self.value.get()).take() };
        self.state.store(0, Ordering::Release);
        value
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LoadRequest {
    /// The stick the track is on (0 USB 1, 1 USB 2), and its session.
    pub(crate) source: usize,
    pub(crate) lease: MediaLease,
    pub(crate) permit: LoadPermit,
    pub(crate) index: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LoadResult {
    pub(crate) request: LoadRequest,
    pub(crate) ready: bool,
    pub(crate) track_id: [u8; 16],
    pub(crate) bpm_x100: u32,
    /// The track's Rekordbox cues, as the startup pass imported them.
    pub(crate) source_cues: ruzina_hot_cues::HotCueBank,
    /// The track's bank in the flash journal.
    pub(crate) persisted_cues: Option<ruzina_hot_cues::HotCueBank>,
    /// The track's own memory cues in the flash journal, which replace the export's.
    pub(crate) persisted_memory: Option<ruzina_hot_cues::memory::MemoryCueBank>,
    /// What flash holds that could not be read ([`UNREAD_HOT`], [`UNREAD_MEMORY`]): the
    /// flash failed, or the journal was down. `None` above then means unknown, not none.
    pub(crate) unread: u8,
    /// The screen's serial of the track's view (`deck_view::publish_track`), which the
    /// engine's memory list for it names.
    pub(crate) serial: u32,
}
/// [`LoadResult::unread`]: the track's Hot Cues in flash are unknown.
pub(crate) const UNREAD_HOT: u8 = 1;
/// [`LoadResult::unread`]: the track's own memory cues in flash are unknown.
pub(crate) const UNREAD_MEMORY: u8 = 2;

/// What the flash journal keeps of a track: its Hot Cues, its own memory cues, or the
/// removal of those, after which the export's memory cues stand again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CueSave {
    Hot(ruzina_hot_cues::HotCueBank),
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    Memory(ruzina_hot_cues::memory::MemoryCueBank),
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    MemoryReset(ruzina_core::MediaTrackId),
}

impl CueSave {
    pub(crate) fn track_id(&self) -> ruzina_core::MediaTrackId {
        match self {
            Self::Hot(bank) => bank.track_id(),
            Self::Memory(bank) => bank.track_id(),
            Self::MemoryReset(id) => *id,
        }
    }

    /// Whether `other` is newer word on the same thing: the same track's Hot Cues, or
    /// its memory cues.
    pub(crate) fn replaced_by(&self, other: &Self) -> bool {
        self.track_id() == other.track_id()
            && matches!(self, Self::Hot(_)) == matches!(other, Self::Hot(_))
    }
}

#[cfg(test)]
impl CueSave {
    /// The Hot Cue bank this is; a test's mistake otherwise.
    pub(crate) fn hot(self) -> ruzina_hot_cues::HotCueBank {
        match self {
            Self::Hot(bank) => bank,
            other => panic!("not Hot Cues: {other:?}"),
        }
    }
}

/// The next bank for the flash journal, for the SD owner.
pub(crate) static HOT_CUE_SAVES: Slot<CueSave> = Slot::new();
/// The SD owner's word on the banks it finished with: their count times four, plus the
/// last one's [`SaveOutcome`]. The engine keeps a bank until flash holds it.
static HOT_CUE_SAVES_DONE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Whether the SD owner's flash journal takes banks: cleared when it fails, set again
/// when the next media session opens it. The engine offers none while it is down.
pub(crate) static HOT_CUE_STORE_UP: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(true);

/// The transport and a firmware update in one word, so neither starts under the other:
/// [`TRANSPORT_LIVE`] while a deck plays or a control that may start one is handled,
/// [`TRANSPORT_HELD`] while an update writes flash.
static TRANSPORT: AtomicU8 = AtomicU8::new(0);
const TRANSPORT_LIVE: u8 = 1;
const TRANSPORT_HELD: u8 = 2;

/// The engine, before a control that may start a deck (a press, a pad, a load): false
/// while a firmware update holds the transport, and the control is dropped.
pub(crate) fn claim_transport() -> bool {
    TRANSPORT
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |word| {
            (word & TRANSPORT_HELD == 0).then_some(word | TRANSPORT_LIVE)
        })
        .is_ok()
}

/// The engine, once a turn: whether a deck plays. A claim the turn's controls made is
/// let go here when they started nothing.
pub(crate) fn transport_live(live: bool) {
    if live {
        TRANSPORT.fetch_or(TRANSPORT_LIVE, Ordering::AcqRel);
    } else {
        TRANSPORT.fetch_and(!TRANSPORT_LIVE, Ordering::AcqRel);
    }
}

/// A firmware update, before it writes flash: takes the transport in one step, only with
/// no deck playing and no control that may start one in hand.
#[cfg(any(test, feature = "web-remote"))]
pub(crate) fn hold_for_update() -> bool {
    TRANSPORT
        .compare_exchange(0, TRANSPORT_HELD, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

/// The update ended unfinished: the decks may start again.
#[cfg(any(test, feature = "web-remote"))]
pub(crate) fn release_update() {
    TRANSPORT.fetch_and(!TRANSPORT_HELD, Ordering::AcqRel);
}

/// Host tests: no claim or hold left from another test.
#[cfg(test)]
pub(crate) fn reset_transport() {
    TRANSPORT.store(0, Ordering::Release);
}

/// What became of a bank the SD owner took.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SaveOutcome {
    /// The flash failed: the journal is down, and the bank waits for it to open again.
    Failed = 0,
    /// Flash holds the bank.
    Saved = 1,
    /// The journal works but cannot keep this bank: its bucket is full or unreadable, or
    /// another track holds its key. Offering it again changes nothing; the next bank
    /// goes on.
    Refused = 2,
}

/// The SD owner is done with the bank it took.
pub(crate) fn hot_cue_save_done(outcome: SaveOutcome) {
    let _ = HOT_CUE_SAVES_DONE.fetch_update(Ordering::Release, Ordering::Relaxed, |word| {
        Some((word & !3).wrapping_add(4) | outcome as u32)
    });
}

/// How many banks the SD owner finished with, and what became of the last one.
pub(crate) fn hot_cue_saves_done() -> (u32, SaveOutcome) {
    let word = HOT_CUE_SAVES_DONE.load(Ordering::Acquire);
    let outcome = match word & 3 {
        1 => SaveOutcome::Saved,
        2 => SaveOutcome::Refused,
        _ => SaveOutcome::Failed,
    };
    (word >> 2, outcome)
}
pub(crate) static GATES: [DeckLoadGate; 2] = [DeckLoadGate::new(), DeckLoadGate::new()];
pub(crate) static LOAD_REQUESTS: [Slot<LoadRequest>; 2] = [Slot::new(), Slot::new()];
pub(crate) static LOAD_RESULTS: [Slot<LoadResult>; 2] = [Slot::new(), Slot::new()];
/// Each stick's new media session, for the engine.
pub(crate) static MEDIA: [Slot<MediaLease>; crate::media_signal::SOURCES] =
    [Slot::new(), Slot::new()];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SeekRequest {
    pub(crate) source: LoadRequest,
    pub(crate) id: u32,
    pub(crate) target_ms: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SeekOutcome {
    Ready,
    Eof,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SeekResult {
    pub(crate) request: SeekRequest,
    pub(crate) outcome: SeekOutcome,
    pub(crate) epoch: u32,
    pub(crate) position_ms: u32,
}
pub(crate) static SEEK_REQUESTS: [Slot<SeekRequest>; 2] = [Slot::new(), Slot::new()];
pub(crate) static SEEK_RESULTS: [Slot<SeekResult>; 2] = [Slot::new(), Slot::new()];

#[cfg(test)]
pub(crate) fn execute_seek<F: crate::deck_play::SourceFiles>(
    deck: usize,
    request: SeekRequest,
    source: Option<LoadRequest>,
    producer: &mut crate::deck_play::Producer<F::File>,
    files: &mut F,
) -> SeekResult {
    let ring = &crate::deck_play::RINGS[deck];
    if source != Some(request.source) {
        return SeekResult {
            request,
            outcome: SeekOutcome::Cancelled,
            epoch: ring.epoch(),
            position_ms: 0,
        };
    }
    let ok = matches!(
        producer.seek(files, ring, request.target_ms),
        Some(crate::deck_play::Event::Seeked { ok: true, .. })
    );
    let (epoch, position_ms, eof) = ring.seek_position();
    SeekResult {
        request,
        outcome: if !ok {
            SeekOutcome::Failed
        } else if eof {
            SeekOutcome::Eof
        } else {
            SeekOutcome::Ready
        },
        epoch,
        position_ms,
    }
}

#[cfg(test)]
pub(crate) fn guarded_load<F: crate::deck_play::SourceFiles>(
    deck: usize,
    request: LoadRequest,
    lease: MediaLease,
    producer: &mut crate::deck_play::Producer<F::File>,
    files: &mut F,
    path: Option<&str>,
) -> Option<crate::deck_play::Event> {
    claim_load(deck, request, lease).ok()?;
    match producer.begin_load(files, &crate::deck_play::RINGS[deck], request.index, path) {
        Some(event) => Some(event),
        None => {
            for _ in 0..8192 {
                if let Some(event) = producer.poll_prime(files, &crate::deck_play::RINGS[deck]) {
                    return Some(event);
                }
            }
            panic!("test load never primed")
        }
    }
}

/// Production entry: takes deck `deck`'s source for `request`, its lease still the live
/// one and its permit still held. Permission is checked once, immediately before source
/// replacement: until this succeeds the deck's track plays on, and a refusal ends the
/// permit. The caller then closes the old track and opens the new one at once.
pub(crate) fn claim_load(deck: usize, request: LoadRequest, lease: MediaLease) -> Result<(), ()> {
    if request.lease != lease
        || !crate::media_signal::current(lease)
        || GATES[deck].begin_replacement(request.permit).is_err()
    {
        GATES[deck].finish(request.permit);
        return Err(());
    }
    Ok(())
}

pub(crate) fn seek_result(deck: usize, request: SeekRequest, ok: bool) -> SeekResult {
    let (epoch, position_ms, eof) = crate::deck_play::RINGS[deck].seek_position();
    SeekResult {
        request,
        outcome: if !ok {
            SeekOutcome::Failed
        } else if eof {
            SeekOutcome::Eof
        } else {
            SeekOutcome::Ready
        },
        epoch,
        position_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slot_never_overwrites_an_unconsumed_item() {
        let slot = Slot::new();
        assert_eq!(slot.put(123), Ok(()));
        assert_eq!(slot.put(456), Err(456));
        assert_eq!(slot.take(), Some(123));
        assert_eq!(slot.take(), None);
        assert_eq!(slot.put(456), Ok(()));
        assert_eq!(slot.take(), Some(456));
    }
    #[test]
    fn slot_transfers_whole_values_between_threads() {
        let slot = std::sync::Arc::new(Slot::new());
        let writer = slot.clone();
        let thread = std::thread::spawn(move || {
            for n in 0..10_000u32 {
                let mut item = (n, !n);
                while let Err(returned) = writer.put(item) {
                    item = returned;
                    std::thread::yield_now();
                }
            }
        });
        for expected in 0..10_000u32 {
            loop {
                if let Some(pair) = slot.take() {
                    assert_eq!(pair, (expected, !expected));
                    break;
                }
                std::thread::yield_now();
            }
        }
        thread.join().unwrap();
    }
}

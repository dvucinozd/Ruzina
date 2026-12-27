//! The product deck engine, `ruzina-deck`'s `DeckProductState`, in place of
//! the diagnostic Play latch.
//!
//! Every controller event reaches `handle_control` on the USB client task.
//! This module is the transport owner for its effects, as the native
//! firmware's transport owner is:
//! - `PlaybackRequest` and `Pause` gate rendering;
//! - `Seek` reaches the deck's producer, which reopens the decoder at that
//!   position in a new ring epoch;
//! - `SetPitchCentipercent` is the render pitch, and `JogNudge` adds the
//!   product's decaying tempo bend.
//!
//! Scratch, loops, pads and Beat FX are executed here too (see their
//! functions below). The renderer reports each deck's source position back with
//! `set_position_ms`, so CUE sets and returns to the real position; a seek
//! holds those reports until its new epoch arrives. A loaded track is
//! committed with `commit_track_load` when its producer has decoded the
//! first block, through the `LOADED` mailbox; Load is refused while the deck
//! plays (the product's load lock).
//!
//! SYNC matches the tempo in the deck state; the engine then matches the phase. Once
//! both decks play, the synced deck jumps within its buffered audio to the reference's
//! place in the bar, by the two tracks' beat grids, rather than seeking: a seek would
//! leave it behind by the time it takes.
//!
//! Quantize starts on, as in rekordbox, and the deck state gets the loaded tracks' beat
//! grids: with it CUE, Loop In and Out, Beat Loops and new Hot Cues land on the nearest
//! beat. Beat Jump keeps to the BPM, which moves by whole beats from wherever the deck is
//! and so keeps its place in the beat; the deck state's grid jump would land on a beat.
use crate::deck_play::{RINGS, Reader};
use crate::deck_transport::CueSave;
use crate::deck_transport::{SEEK_REQUESTS, SEEK_RESULTS, SeekOutcome, SeekRequest};
use crate::deck_view::Grid;
use alloc::boxed::Box;
use core::sync::atomic::{AtomicU32, Ordering};
use ruzina_audio_runtime::nudge::TempoNudge;
use ruzina_audio_runtime::render::RENDER_SAMPLE_RATE_HZ;
use ruzina_controller_core::ControllerLedFrame;
use ruzina_controller_core::{
    ControlEvent, ControlValue, DeckExtAction, DeckExtActionValue, DeckId, PadMode, SemanticControl,
};
use ruzina_core::MediaTrackId;
use ruzina_deck::{DeckEffect, DeckEffects, DeckProductState};
use ruzina_hot_cues::HotCueBank;
use ruzina_hot_cues::memory::{MemoryCue, MemoryCueBank};
use ruzina_track_analysis::{AnalysisProvider, Beat, BeatGrid, TrackAnalysis};

const DECKS: [DeckId; 2] = [DeckId::One, DeckId::Two];

/// The Beat Loop pad whose length is 4 beats.
const FOUR_BEAT_LOOP_PAD: u8 = 7;

/// Render blocks in `ms` milliseconds.
const fn blocks_in_ms(ms: u32) -> u16 {
    (ms * RENDER_SAMPLE_RATE_HZ / 1000 / crate::deck_mix::MIX_BLOCK_FRAMES as u32) as u16
}

/// Render blocks from a beat sync's jump to its check of the remaining phase error
/// (1 s).
const PHASE_CHECK_BLOCKS: u16 = blocks_in_ms(1000);

/// Render blocks a beat sync waits before its jump while either deck plays in Master
/// Tempo (32 ms): two of the stretch's hops, so that it plays at the tempo the
/// sync set. A stretch that lands on exactly the track's own tempo keeps its last
/// grain's place from then on, and the jump must see where that is.
const KEYLOCK_SETTLE_BLOCKS: u16 = blocks_in_ms(32);

/// Load events the beat sync reports, with the deck as the pass and the milliseconds
/// offset by `PHASE_REPORT_ZERO`: 40 the jump, 41 a jump the audio could not make, 42
/// the phase error a second later.
const PHASE_JUMPED: u32 = 40;
const PHASE_REFUSED: u32 = 41;
const PHASE_ERROR: u32 = 42;
const PHASE_REPORT_ZERO: i32 = 10_000;

/// A loop change for a deck's reader, applied at the next render block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LoopCommand {
    /// The loop `[start_ms, end_ms)`.
    Set(u32, u32),
    Clear,
}

/// Why the engine refused a load.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LoadRefused {
    /// LOAD LOCK: the deck plays, is about to, or scratches.
    Locked,
    /// Another load onto the deck is in flight.
    Busy,
    /// No media, or not the media the catalog came from.
    NoMedia,
}

/// Why the engine refused a seek from the Web Remote or the screen.
#[cfg(any(feature = "web-remote", feature = "slint-ui", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SeekRefused {
    /// The deck has no track.
    NoTrack,
    /// A scratch or a loop holds the deck's place.
    Held,
}

fn index(deck: DeckId) -> usize {
    usize::from(deck == DeckId::Two)
}

use crate::deck_transport::{GATES, LOAD_REQUESTS, LOAD_RESULTS, LoadRequest, MEDIA};
use crate::media_signal::SOURCES;
use ruzina_deck::{DeckClaim, LoadPermit, Withdrawal};
use ruzina_media_session::MediaLease;

static TRACK_INDEX: [AtomicU32; 2] = [AtomicU32::new(u32::MAX), AtomicU32::new(u32::MAX)];

/// Per-deck status for the display task: position in milliseconds, and
/// flags (bit 0 loaded, bit 1 playing).
static STATUS: [[AtomicU32; 2]; 2] = [
    [AtomicU32::new(0), AtomicU32::new(0)],
    [AtomicU32::new(0), AtomicU32::new(0)],
];

/// After a seek, a playing deck resumes only once its new epoch holds this
/// many source frames (about 93 ms at 44.1 kHz), or its track has ended. A
/// seek's first block alone is a few milliseconds, and resuming on it
/// underran the next render blocks on the device.
const SEEK_CUSHION_FRAMES: u32 = 4096;
/// The longest a cushion holds a deck, in render blocks (1 s).
const SEEK_CUSHION_MAX_BLOCKS: u16 = blocks_in_ms(1000);

/// Tracks whose new Hot Cues can wait for flash at once.
const HOT_CUE_SAVES_QUEUED: usize = 16;
/// Banks the journal refused that the engine still keeps for reloads, newest last.
const HOT_CUES_REFUSED_KEPT: usize = 4;

/// Shift + BEAT SYNC held this long, in rendered frames (one second), turns Master
/// Tempo over instead of stepping the tempo range.
const TEMPO_RANGE_HOLD_FRAMES: u32 = RENDER_SAMPLE_RATE_HZ;
/// The hold has turned Master Tempo over; the release then does nothing.
const TEMPO_RANGE_FIRED: u32 = u32::MAX;

pub(crate) struct Engine {
    deck: DeckProductState,
    connected: bool,
    loaded: [bool; 2],
    faulted: [bool; 2],
    /// The transport owner's confirmed playback, as the renderer runs it.
    playing: [bool; 2],
    pitch: [i16; 2],
    nudge: [TempoNudge; 2],
    /// While Censor is held, where its backward audio is, for the screen.
    censor_ms: [Option<u32>; 2],
    /// The ring epoch when a seek was asked for; position reports wait for
    /// a newer one, so a stale position never overwrites the target.
    seeking: [Option<SeekRequest>; 2],
    unsent_seek: [Option<SeekRequest>; 2],
    seek_epoch: [Option<u32>; 2],
    /// The epoch a completed seek waits to buffer before playing resumes,
    /// and the render blocks it has waited.
    cushion: [Option<(u32, u16)>; 2],
    source: [Option<LoadRequest>; 2],
    next_seek: u32,
    revision: [u32; 2],
    /// Changes each time a deck's track changes: a load finished, or the media went.
    /// The Web Remote's seeks carry the one the page saw.
    load_generation: [u32; 2],
    /// Each stick's media session, as the engine last heard of it.
    leases: [Option<MediaLease>; SOURCES],
    pending_load: [Option<LoadPermit>; 2],
    /// The session of the stick a pending load reads.
    pending_lease: [Option<MediaLease>; 2],
    refused_loads: u32,
    /// Loop changes waiting for the next render block.
    loop_command: [Option<LoopCommand>; 2],
    /// The deck's active loop, in milliseconds.
    loop_ms: [Option<(u32, u32)>; 2],
    /// Jog ticks waiting for the next render block.
    scratch_ticks: [i32; 2],
    /// Each deck's beat grid, from the load task.
    grids: [Option<Box<Grid>>; 2],
    /// A synced deck waiting for both decks to play before it matches the phase.
    phase_pending: [bool; 2],
    /// Render blocks a pending phase jump still waits for the Master Tempo stretch.
    phase_settle: [u16; 2],
    /// The phase jump for the next render block, in milliseconds: the nearest, and the
    /// nearest the other way.
    phase_jump: [Option<(i32, i32)>; 2],
    /// Render blocks until the phase error is checked after a jump.
    phase_check: [Option<u16>; 2],
    /// The latest beat sync event for the log: deck, event, value.
    phase_report: Option<(u32, u32, u32)>,
    /// The pads held, and the mode they were pressed in.
    pads_held: [(Option<PadMode>, u8); 2],
    /// The Beat Loop pad that set the running loop, and that loop.
    loop_pad: [Option<(u8, (u32, u32))>; 2],
    /// Whether Quantize was turned on for both decks, on the first event.
    quantize_set: bool,
    /// Shift + BEAT SYNC (the tempo range) held down: the frames rendered since, or
    /// `TEMPO_RANGE_FIRED` once the hold turned Master Tempo over.
    tempo_range_held: [Option<u32>; 2],
    /// The FLX4's SAMPLER pad mode, which the deck state does not keep: its pads call
    /// the track's memory cues.
    sampler: [bool; 2],
    /// The loaded track's id, for its memory cues.
    track_id: [Option<MediaTrackId>; 2],
    /// The loaded track's own memory cues, which replace the export's; `None` while the
    /// export's stand.
    memory_own: [Option<MemoryCueBank>; 2],
    /// The screen has not had deck `i`'s memory cues since a load or an edit. A load
    /// lands inside the audio fill, which must not allocate, so they go out on the USB
    /// task's next turn (`publish_memory_lists`).
    memory_unsent: [bool; 2],
    /// The screen's serial of the loaded track's view, which its memory list names.
    serial: [u32; 2],
    /// Each deck's memory cue list revision: a load or an edit moves it, so an edit
    /// tapped on a list the screen showed before is told apart (`deck_view::memory_key`).
    memory_rev: [u8; 2],
    /// What flash holds of each deck's track that could not be read at its load
    /// (`deck_transport::UNREAD_HOT`, `UNREAD_MEMORY`). An edit of an unknown kind stays
    /// on the decks and never goes to flash: a bank made without what flash holds would
    /// replace it there.
    cues_unread: [u8; 2],
    /// The kinds of deck `i`'s track edited where flash could not be read: those edits
    /// last while a deck has the track.
    unread_edited: [u8; 2],
    /// Banks the flash journal has not taken yet, one per track, oldest first.
    /// Flash waits until no deck plays, which a long mix can put off.
    hot_cue_saves: [Option<CueSave>; HOT_CUE_SAVES_QUEUED],
    /// The bank offered to the flash owner until it reports the save done, and
    /// the owner's count of finished saves at that moment.
    hot_cue_in_flight: Option<(CueSave, u32)>,
    /// A completed write can overtake a LOAD that already read the old bank.
    /// Pin exactly that acknowledgement until those permits finish or are cancelled.
    saved_for_load: Option<(CueSave, [Option<LoadPermit>; 2])>,
    /// Banks the journal refused (`SaveOutcome::Refused`), oldest first: not offered
    /// again, as flash would refuse them again, but a reload in this session still finds
    /// them. A newer bank of the same track and kind takes over from one.
    hot_cues_refused: [Option<CueSave>; HOT_CUES_REFUSED_KEPT],
    /// Banks dropped unsaved, the queue full.
    hot_cues_lost: u32,
    #[cfg(feature = "soak-autoplay")]
    auto: crate::soak_autoplay::AutoPlay,
}

impl Engine {
    pub(crate) const fn new() -> Self {
        Self {
            deck: DeckProductState::new(),
            connected: false,
            loaded: [false; 2],
            faulted: [false; 2],
            playing: [false; 2],
            pitch: [0; 2],
            nudge: [TempoNudge::new(), TempoNudge::new()],
            censor_ms: [None; 2],
            seeking: [None; 2],
            unsent_seek: [None; 2],
            seek_epoch: [None; 2],
            cushion: [None; 2],
            source: [None; 2],
            next_seek: 0,
            revision: [0; 2],
            load_generation: [0; 2],
            leases: [None; SOURCES],
            pending_load: [None; 2],
            pending_lease: [None; 2],
            refused_loads: 0,
            loop_command: [None; 2],
            loop_ms: [None; 2],
            scratch_ticks: [0; 2],
            grids: [None, None],
            phase_pending: [false; 2],
            phase_settle: [0; 2],
            phase_jump: [None; 2],
            phase_check: [None; 2],
            phase_report: None,
            pads_held: [(None, 0); 2],
            loop_pad: [None; 2],
            quantize_set: false,
            tempo_range_held: [None; 2],
            sampler: [false; 2],
            track_id: [None; 2],
            memory_own: [None; 2],
            memory_unsent: [false; 2],
            serial: [0; 2],
            memory_rev: [0; 2],
            cues_unread: [0; 2],
            unread_edited: [0; 2],
            hot_cue_saves: [None; HOT_CUE_SAVES_QUEUED],
            hot_cue_in_flight: None,
            saved_for_load: None,
            hot_cues_refused: [None; HOT_CUES_REFUSED_KEPT],
            hot_cues_lost: 0,
            #[cfg(feature = "soak-autoplay")]
            auto: crate::soak_autoplay::AutoPlay::new(),
        }
    }

    /// The soak DJ's turn, once per USB client loop turn after `tick`: loads
    /// the next track on a deck whose track played out and presses Play. Deck 2
    /// loads from USB 2 while that stick's catalog is in, otherwise from USB 1.
    #[cfg(feature = "soak-autoplay")]
    pub(crate) fn autoplay(&mut self) {
        use crate::soak_autoplay::{Action, View, catalog};
        for deck in DECKS {
            let i = index(deck);
            let live =
                |source: usize| self.leases[source].is_some_and(crate::media_signal::current);
            let source = usize::from(i == 1 && catalog(1) > 0 && live(1));
            let tracks = catalog(source);
            let view = View {
                media: live(source),
                loaded: self.loaded[i] && !self.faulted[i],
                playing: self.playing[i],
                pending_load: self.pending_load[i].is_some(),
            };
            match self.auto.step(i, view, tracks) {
                Action::Load(track) => {
                    if self.try_load_from(deck, source, track).is_err() {
                        self.auto.load_refused(i);
                    }
                }
                Action::Play => self.control(&ControlEvent {
                    deck: Some(deck),
                    control: ruzina_controller_core::SemanticControl::Play,
                    value: ruzina_controller_core::ControlValue::Pressed(true),
                }),
                Action::None => {}
            }
        }
    }

    /// The deck's settings: LOAD LOCK, and each deck's jog as VINYL or CDJ. Changing a
    /// deck's jog lets go of a scratch the old mode held.
    pub(crate) fn apply_settings(&mut self, settings: &ruzina_settings::ProductSettings) {
        self.deck.set_load_lock(settings.load_lock);
        for (deck, mode) in DECKS.into_iter().zip(settings.jog_modes) {
            let action = match mode {
                ruzina_settings::JogMode::Vinyl => DeckExtAction::JogVinyl,
                ruzina_settings::JogMode::Cdj => DeckExtAction::JogCdj,
            };
            let effects = self.deck.handle_control(ControlEvent {
                deck: Some(deck),
                control: SemanticControl::DeckExtAction,
                value: ControlValue::DeckExtAction(DeckExtActionValue {
                    action,
                    pressed: true,
                }),
            });
            self.apply(effects);
        }
    }

    /// One controller event through the deck engine.
    pub(crate) fn control(&mut self, event: &ControlEvent) {
        #[cfg(feature = "slint-ui")]
        let event = &jog_toggle_as_setting(*event);
        // While a firmware update writes flash, nothing may start a deck: a press or a
        // pad from any input is dropped (its release does nothing on its own).
        let press = matches!(event.value, ControlValue::Pressed(true))
            || matches!(event.value, ControlValue::PadAction(pad) if pad.pressed);
        if press && !crate::deck_transport::claim_transport() {
            return;
        }
        if !self.connected {
            self.connected = true;
            for effects in self.deck.set_controller_connected(true) {
                self.apply(effects);
            }
        }
        if !self.quantize_set {
            self.quantize_set = true;
            for deck in DECKS {
                if !self.deck.deck(deck).quantize_enabled {
                    let quantize = ControlValue::DeckExtAction(DeckExtActionValue {
                        action: DeckExtAction::Quantize,
                        pressed: true,
                    });
                    let effects = self.deck.handle_control(ControlEvent {
                        deck: Some(deck),
                        control: SemanticControl::DeckExtAction,
                        value: quantize,
                    });
                    self.apply(effects);
                }
            }
        }
        if let Some(deck) = event.deck
            && matches!(
                event.control,
                ruzina_controller_core::SemanticControl::JogTouch
            )
            && event.value == ruzina_controller_core::ControlValue::Pressed(true)
        {
            match GATES[index(deck)].claim_for_transport() {
                DeckClaim::Replacing => return,
                DeckClaim::CancelledLoad => self.pending_load[index(deck)] = None,
                DeckClaim::Free => {}
            }
        }
        // The browse knob moves the Library's selection while that page is open, and
        // otherwise zooms the deck screen's waveform, as the donor's overview does; with
        // Shift, several steps a detent. LOAD loads the Library's selection, once the
        // deck screen has published a list; on a folder or playlist it opens it, as the
        // knob's press does. Shift and the press go one level up. On another page the
        // press shows the Library, and Shift and the press its playlists; in the Library
        // the press on a track goes back to the Overview.
        use crate::deck_view::{
            Level, Row, SHIFT_BROWSE_ROWS, SHIFT_ZOOM_STEPS, SHOW_LIBRARY, SHOW_OVERVIEW, back,
            browse, level, library_open, open, selected_row,
        };
        match (event.control, event.value) {
            (SemanticControl::BrowseDelta, ControlValue::Relative(delta)) => {
                let delta = i32::from(delta);
                if library_open() {
                    browse(delta);
                } else {
                    crate::deck_view::zoom_by(delta);
                }
            }
            (SemanticControl::ShiftBrowseDelta, ControlValue::Relative(delta)) => {
                let delta = i32::from(delta);
                if library_open() {
                    browse(delta * SHIFT_BROWSE_ROWS);
                } else {
                    crate::deck_view::zoom_by(delta * SHIFT_ZOOM_STEPS);
                }
            }
            (SemanticControl::Load, ControlValue::Pressed(true)) => match selected_row() {
                // From the stick the Library shows.
                Some(Row::Track(track)) => {
                    if let Some(deck) = event.deck {
                        let _ = self.try_load_from(deck, crate::deck_view::stick(), track);
                    }
                }
                Some(Row::Node(_)) => {
                    open();
                }
                None => {}
            },
            (SemanticControl::BrowsePress, ControlValue::Pressed(true)) => {
                if library_open() {
                    if !open() {
                        SHOW_OVERVIEW.store(true, Ordering::Relaxed);
                    }
                } else {
                    SHOW_LIBRARY.store(true, Ordering::Relaxed);
                }
            }
            (SemanticControl::ShiftBrowsePress, ControlValue::Pressed(true)) => {
                if library_open() {
                    back();
                } else {
                    // The playlists, unless the Library already shows a level of them.
                    if level() == Level::All {
                        back();
                    }
                    SHOW_LIBRARY.store(true, Ordering::Relaxed);
                }
            }
            _ => {}
        }
        // Shift + BEAT SYNC: a short press steps the tempo range, as before; held for a
        // second it turns Master Tempo over instead (`progress` counts the hold).
        if let (Some(deck), SemanticControl::TempoRange, ControlValue::Pressed(down)) =
            (event.deck, event.control, event.value)
        {
            let i = index(deck);
            if down {
                self.tempo_range_held[i] = Some(0);
            } else if let Some(held) = self.tempo_range_held[i].take()
                && held != TEMPO_RANGE_FIRED
            {
                let effects = self.deck.handle_control(ControlEvent {
                    value: ControlValue::Pressed(true),
                    ..*event
                });
                self.apply(effects);
            }
            return;
        }
        // SAMPLER: the deck state leaves its pad mode as it was, so the engine keeps it,
        // and its pads call memory cues 1 to 8, with Shift 9 to 16.
        if let Some(deck) = event.deck {
            let i = index(deck);
            match (event.control, event.value) {
                (SemanticControl::PadModeSampler, ControlValue::Pressed(true)) => {
                    self.sampler[i] = true;
                    return;
                }
                (
                    SemanticControl::PadModeHotCue
                    | SemanticControl::PadModeBeatLoop
                    | SemanticControl::PadModeBeatJump
                    | SemanticControl::PadModeKeyShift
                    | SemanticControl::PadModeKeyboard
                    | SemanticControl::PadModePadFx1
                    | SemanticControl::PadModePadFx2,
                    ControlValue::Pressed(true),
                ) => self.sampler[i] = false,
                (SemanticControl::PadAction, ControlValue::PadAction(pad))
                    if pad.mode == PadMode::Sampler =>
                {
                    if pad.pressed {
                        self.call_memory(
                            deck,
                            usize::from(pad.pad & 7) + 8 * usize::from(pad.shifted),
                        );
                    }
                    return;
                }
                _ => {}
            }
        }
        // Pads as pressed: the 4 BEAT button's Beat Loop pad has no release.
        if let (Some(deck), ControlValue::PadAction(pad)) = (event.deck, event.value) {
            let (mode, held) = &mut self.pads_held[index(deck)];
            if *mode != Some(pad.mode) {
                *mode = Some(pad.mode);
                *held = 0;
            }
            if pad.pressed {
                *held |= 1 << (pad.pad & 7);
            } else {
                *held &= !(1 << (pad.pad & 7));
            }
        }
        let event = self.flx4_loop_button(event);
        // SYNC's phase is the engine's, and Beat Jump keeps to the BPM.
        let on_grid = !matches!(
            event.control,
            SemanticControl::Sync
                | SemanticControl::BeatJumpBack
                | SemanticControl::BeatJumpForward
        ) && !matches!(event.value, ControlValue::PadAction(pad) if pad.mode == PadMode::BeatJump);
        let analysis: [_; 2] = core::array::from_fn(|i| {
            let beats =
                grid_of(&self.grids[i], self.source[i], self.serial[i]).filter(|_| on_grid)?;
            Some(TrackAnalysis::new(
                AnalysisProvider::RekordboxImport,
                0,
                0,
                Some(BeatGrid::new(beats)),
            ))
        });
        let effects = self.deck.handle_control_with_analysis(event, analysis);
        self.apply(effects);
        let Some(deck) = event.deck else {
            return;
        };
        let i = index(deck);
        match (event.control, event.value) {
            (SemanticControl::Sync, ControlValue::Pressed(true)) => {
                self.phase_pending[i] = self.deck.deck(deck).sync_enabled;
                self.phase_settle[i] = if self.master_tempo().contains(&true) {
                    KEYLOCK_SETTLE_BLOCKS
                } else {
                    0
                };
            }
            (SemanticControl::PadAction, ControlValue::PadAction(pad))
                if pad.mode == PadMode::BeatLoop && pad.pressed && !pad.shifted =>
            {
                self.loop_pad[i] = self.loop_ms[i].map(|region| (pad.pad, region));
            }
            _ => {}
        }
    }

    /// Takes the beat grids of tracks the load task read. USB client task, outside the
    /// audio fill, which then only reads them.
    pub(crate) fn take_grids(&mut self) {
        for (i, grid) in self.grids.iter_mut().enumerate() {
            if let Some(new) = crate::deck_view::take_grid(i) {
                *grid = Some(new);
            }
        }
    }

    /// Deck `i`'s memory cues from the export, once the loaded track's grid is here:
    /// `None` until then, which is not the same as an export without memory cues.
    fn exported_memory(&self, i: usize) -> Option<&[(u32, Option<u32>)]> {
        loaded_grid(&self.grids[i], self.source[i], self.serial[i]).map(|grid| &*grid.memory)
    }

    /// The loaded track's own memory cues, if it has them.
    fn own_memory(&self, i: usize) -> Option<&MemoryCueBank> {
        self.memory_own[i]
            .as_ref()
            .filter(|bank| self.source[i].is_some() && self.track_id[i] == Some(bank.track_id()))
    }

    /// Deck `i`'s memory cue `n`: the track's own, or else the export's.
    fn memory_cue(&self, i: usize, n: usize) -> Option<(u32, Option<u32>)> {
        match self.own_memory(i) {
            Some(bank) => bank.cues().get(n).map(|cue| (cue.start_ms, cue.end_ms)),
            None => self.exported_memory(i).unwrap_or(&[]).get(n).copied(),
        }
    }

    /// How many memory cues deck `i`'s track has.
    fn memory_count(&self, i: usize) -> usize {
        self.own_memory(i).map_or_else(
            || self.exported_memory(i).unwrap_or(&[]).len(),
            |bank| bank.cues().len(),
        )
    }

    /// Calls memory cue `n` of the deck's track, as a CDJ's CALL does: the deck moves
    /// there (a memory loop runs), and CUE returns there. Nothing during a scratch or
    /// without that cue.
    pub(crate) fn call_memory(&mut self, deck: DeckId, n: usize) {
        let i = index(deck);
        let Some((start_ms, end_ms)) = self.memory_cue(i, n) else {
            return;
        };
        if self.deck.deck(deck).jog_touched {
            return;
        }
        let effects = self.deck.recall_memory_cue(deck, start_ms, end_ms);
        self.apply(effects);
    }

    /// Each deck's memory cues 1 to 8 that exist, one bit each, for the SAMPLER pads.
    pub(crate) fn memory_masks(&self) -> [u8; 2] {
        core::array::from_fn(|i| (0..self.memory_count(i).min(8)).fold(0, |mask, n| mask | 1 << n))
    }

    /// The bank an edit of deck `i`'s memory cues starts from: the track's own, or the
    /// export's list. `None` without a track, before the track's export is here (an
    /// edit then would leave the export's cues out), or when the export has more cues
    /// than a bank keeps.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    fn memory_bank(&self, i: usize) -> Option<MemoryCueBank> {
        let id = self.track_id[i].filter(|_| self.source[i].is_some())?;
        match self.own_memory(i) {
            Some(bank) => Some(*bank),
            None => MemoryCueBank::from_source(
                id,
                self.exported_memory(i)?
                    .iter()
                    .map(|&(start_ms, end_ms)| MemoryCue { start_ms, end_ms }),
            ),
        }
    }

    /// The decks that have `id` loaded: an edit belongs to the track, so each of them
    /// takes it, and the next edit on either keeps it.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    fn decks_with(&self, id: MediaTrackId) -> impl Iterator<Item = usize> + use<> {
        let with: [bool; 2] =
            core::array::from_fn(|i| self.source[i].is_some() && self.track_id[i] == Some(id));
        (0..2).filter(move |&i| with[i])
    }

    /// Whether deck `i` still has the memory cue list `shown` names: the same track,
    /// and with `rows`, the same list (a row number means nothing in another).
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    fn shows(&self, i: usize, shown: u32, rows: bool) -> bool {
        use crate::deck_view::{MEMORY_KEY_MASK, MEMORY_KEY_TRACK, NO_MEMORY_LIST, memory_key};
        if shown == NO_MEMORY_LIST {
            return false;
        }
        let mask = if rows {
            MEMORY_KEY_MASK
        } else {
            MEMORY_KEY_TRACK
        };
        (shown ^ memory_key(self.serial[i], self.memory_rev[i])) & mask == 0
    }

    /// A pad must still address the same track. A memory row must also belong
    /// to the same revision of the list. A release always
    /// goes, so a held pad lets go.
    #[cfg(feature = "slint-ui")]
    pub(crate) fn takes_touch(&self, deck: usize, control: crate::deck_view::TouchControl) -> bool {
        use crate::deck_view::{MEMORY_KEY_TRACK, TouchControl};
        let serial = match control {
            TouchControl::HotCue {
                down: true, serial, ..
            } => serial,
            TouchControl::Memory { shown, .. } => {
                let i = deck & 1;
                return self.source[i].is_some() && self.shows(i, shown, true);
            }
            _ => return true,
        };
        let i = deck & 1;
        self.source[i].is_some() && self.serial[i] & MEMORY_KEY_TRACK == u32::from(serial)
    }

    /// Deck `i`'s list as the screen would show it after its next publish.
    #[cfg(test)]
    pub(crate) fn memory_shown(&self, i: usize) -> u32 {
        crate::deck_view::memory_key(self.serial[i], self.memory_rev[i])
    }

    /// Deck `i`'s memory list changed: the screen gets it on the next turn.
    fn memory_changed(&mut self, i: usize) {
        self.memory_unsent[i] = true;
        self.memory_rev[i] = self.memory_rev[i].wrapping_add(1);
    }

    /// The track takes `bank` as its own memory cues, on every deck that has it, and
    /// flash keeps them.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    fn keep_memory(&mut self, bank: MemoryCueBank) {
        for i in self.decks_with(bank.track_id()) {
            self.memory_own[i] = Some(bank);
            self.memory_changed(i);
        }
        self.persist(CueSave::Memory(bank));
    }

    /// Queues `save` for flash, unless flash's copy of that kind of its track could not
    /// be read: the edit then stays on the decks with the track, and is counted.
    fn persist(&mut self, save: CueSave) {
        use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
        let kind = match save {
            CueSave::Hot(_) => UNREAD_HOT,
            CueSave::Memory(_) | CueSave::MemoryReset(_) => UNREAD_MEMORY,
        };
        let decks = self.decks_with(save.track_id());
        let mut unknown = false;
        for i in decks {
            if self.cues_unread[i] & kind != 0 {
                self.unread_edited[i] |= kind;
                unknown = true;
            }
        }
        if !unknown {
            self.queue_hot_cues(save);
        }
    }

    /// MEMORY on the Hot Cues page: stores where CUE returns to, or the running loop, as
    /// a memory cue of the deck's track. The deck does not move. False when there is no
    /// track or no room.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    pub(crate) fn memory_store(&mut self, deck: DeckId, shown: u32) -> bool {
        let i = index(deck);
        if !self.shows(i, shown, false) {
            return false;
        }
        let cue = match self.loop_ms[i] {
            Some((start_ms, end_ms)) => MemoryCue {
                start_ms,
                end_ms: Some(end_ms),
            },
            None => MemoryCue {
                start_ms: self.deck.deck(deck).cue_point_ms,
                end_ms: None,
            },
        };
        let Some(mut bank) = self.memory_bank(i) else {
            return false;
        };
        if bank.put(cue).is_err() {
            return false;
        }
        self.keep_memory(bank);
        true
    }

    /// DELETE and a memory cue tapped: the deck's track loses memory cue `n` of the
    /// list `shown` names, if the deck still has that list.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    pub(crate) fn memory_delete(&mut self, deck: DeckId, n: usize, shown: u32) -> bool {
        let i = index(deck);
        if !self.shows(i, shown, true) {
            return false;
        }
        let Some((start_ms, _)) = self.memory_cue(i, n) else {
            return false;
        };
        let Some(mut bank) = self.memory_bank(i) else {
            return false;
        };
        if !bank.delete(start_ms) {
            return false;
        }
        self.keep_memory(bank);
        true
    }

    /// RESET: the deck's track drops its own memory cues, and the export's show again.
    #[cfg_attr(not(any(test, feature = "slint-ui")), allow(dead_code))]
    pub(crate) fn memory_reset(&mut self, deck: DeckId, shown: u32) -> bool {
        let i = index(deck);
        if !self.shows(i, shown, true) {
            return false;
        }
        let Some(id) = self.own_memory(i).map(MemoryCueBank::track_id) else {
            return false;
        };
        for i in self.decks_with(id) {
            self.memory_own[i] = None;
            self.memory_changed(i);
        }
        self.persist(CueSave::MemoryReset(id));
        true
    }

    /// Hands the screen each deck's own memory cues, or none for the export's, with the
    /// track they belong to, after a load or an edit. USB client task, outside the audio
    /// fill: it allocates.
    pub(crate) fn publish_memory_lists(&mut self) {
        for i in 0..2 {
            if !core::mem::take(&mut self.memory_unsent[i]) {
                continue;
            }
            if self.source[i].is_none() {
                continue;
            }
            crate::deck_view::publish_memory(
                i,
                crate::deck_view::MemoryList {
                    serial: self.serial[i],
                    revision: self.memory_rev[i],
                    own: self.own_memory(i).copied(),
                },
            );
        }
    }

    /// Whether each deck's pads are in SAMPLER mode.
    #[cfg(test)]
    pub(crate) fn sampler_modes(&self) -> [bool; 2] {
        self.sampler
    }

    /// Deck `i`'s beat grid, when it belongs to the loaded track and has beats.
    fn grid(&self, i: usize) -> Option<&[Beat]> {
        grid_of(&self.grids[i], self.source[i], self.serial[i])
    }

    /// Whether deck `i` plays its loaded track from a settled source.
    fn settled(&self, i: usize) -> bool {
        self.loaded[i]
            && !self.faulted[i]
            && self.playing[i]
            && self.seeking[i].is_none()
            && self.cushion[i].is_none()
    }

    /// A synced deck's phase jump, once both decks play, and a second later the phase
    /// error that remains, for the log. After each render block.
    fn align_phase(&mut self, readers: &[Reader; 2]) {
        for i in 0..2 {
            let reference = 1 - i;
            if !self.deck.deck(DECKS[i]).sync_enabled {
                self.phase_pending[i] = false;
                self.phase_check[i] = None;
                continue;
            }
            if let Some(blocks) = self.phase_check[i] {
                self.phase_check[i] = blocks.checked_sub(1);
            }
            if self.phase_pending[i] && self.phase_settle[i] > 0 {
                self.phase_settle[i] -= 1;
                continue;
            }
            let check = self.phase_check[i] == Some(0);
            if !(self.phase_pending[i] || check)
                || !self.settled(i)
                || !self.settled(reference)
                || self.loop_ms[i].is_some()
                || readers[i].scratching()
                || readers[reference].scratching()
            {
                continue;
            }
            let (Some(target), Some(beats)) = (self.grid(i), self.grid(reference)) else {
                // Without both grids SYNC matches the tempo only.
                self.phase_pending[i] = false;
                continue;
            };
            let jump = phase_jump_ms(
                target,
                readers[i].position_ms(),
                beats,
                readers[reference].position_ms(),
            );
            if check {
                self.phase_check[i] = None;
                if let Some((error, _)) = jump {
                    self.phase_report = Some((i as u32, PHASE_ERROR, report_ms(error)));
                }
            } else if jump.is_some() {
                // Before either grid's first beat there is no phase yet: it waits for one.
                self.phase_pending[i] = false;
                self.phase_jump[i] = jump;
            }
        }
    }

    /// Deck `i`'s phase jump for this render block, once.
    pub(crate) fn take_phase_jump(&mut self, i: usize) -> Option<(i32, i32)> {
        self.phase_jump[i].take()
    }

    /// What the reader made of deck `i`'s phase jump: `jumped` by that many
    /// milliseconds, or `None` when the audio held it neither way.
    pub(crate) fn phase_jumped(&mut self, i: usize, jumped: Option<i32>) {
        self.phase_report = Some(match jumped {
            Some(ms) => {
                self.phase_check[i] = Some(PHASE_CHECK_BLOCKS);
                (i as u32, PHASE_JUMPED, report_ms(ms))
            }
            None => (i as u32, PHASE_REFUSED, 0),
        });
    }

    /// Hands the screen each deck's Hot Cues and running loop when they change. USB
    /// client task, outside the audio fill.
    pub(crate) fn publish_marks(&self) {
        for (i, deck) in DECKS.into_iter().enumerate() {
            let bank = self.deck.hot_cues(deck).filter(|_| self.loaded[i]);
            let marks = crate::deck_view::Marks {
                cues: core::array::from_fn(|pad| {
                    bank.and_then(|bank| bank.slot(pad as u8))
                        .map(|cue| cue.pos_ms)
                }),
                looped: self.loop_ms[i],
                pending_in: self
                    .deck
                    .deck(deck)
                    .loop_state
                    .pending_in_ms
                    .filter(|_| self.loaded[i] && self.loop_ms[i].is_none()),
            };
            crate::deck_view::MARKS[i].store(marks);
        }
    }

    /// The latest beat sync event for the log, once: deck, event, value.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn take_phase_report(&mut self) -> Option<(u32, u32, u32)> {
        self.phase_report.take()
    }

    /// The FLX4's loop buttons when no loop runs; with one running, both go
    /// to the deck state unchanged (exit, and stop and forget).
    ///
    /// 4 BEAT/EXIT arrives as Reloop/Exit and starts the 4-beat loop the button
    /// is labelled with, through the Beat Loop pad of that length (beat grid,
    /// or the BPM, or the deck state's 120 BPM). Reloop Stop, the Shift layer,
    /// then brings back the last loop, as Reloop/Exit does in the deck state.
    fn flx4_loop_button(&self, event: &ControlEvent) -> ControlEvent {
        use ruzina_controller_core::PadAction;
        let Some(deck) = event.deck else {
            return *event;
        };
        let loop_state = self.deck.deck(deck).loop_state;
        if loop_state.active.is_some() {
            return *event;
        }
        match (event.control, event.value) {
            (SemanticControl::ReloopExit, ControlValue::Pressed(true)) => ControlEvent {
                deck: event.deck,
                control: SemanticControl::PadAction,
                value: ControlValue::PadAction(PadAction {
                    pad: FOUR_BEAT_LOOP_PAD,
                    mode: PadMode::BeatLoop,
                    shifted: false,
                    pressed: true,
                }),
            },
            (
                SemanticControl::DeckExtAction,
                ControlValue::DeckExtAction(DeckExtActionValue {
                    action: DeckExtAction::ReloopStop,
                    pressed: true,
                }),
            ) if loop_state.last.is_some() => ControlEvent {
                deck: event.deck,
                control: SemanticControl::ReloopExit,
                value: ControlValue::Pressed(true),
            },
            _ => *event,
        }
    }

    /// Whether deck `deck` is playing inside a loop, for the Web Remote's LOOP CLEAR.
    #[cfg(feature = "web-remote")]
    pub(crate) fn loop_active(&self, deck: DeckId) -> bool {
        self.deck.deck(deck).loop_state.active.is_some()
    }

    /// Deck `deck`'s SYNC and whether it is the master, for the Web Remote.
    #[cfg(feature = "web-remote")]
    pub(crate) fn sync_flags(&self, deck: DeckId) -> (bool, bool) {
        let state = self.deck.deck(deck);
        (state.sync_enabled, state.sync_master)
    }

    /// Deck `deck`'s load generation: it changes each time the deck's track changes.
    #[cfg(feature = "web-remote")]
    pub(crate) fn load_generation(&self, deck: DeckId) -> u32 {
        self.load_generation[index(deck)]
    }

    /// A seek the Web Remote or a tap on the screen's overview asked for: the deck moves
    /// there as a beat jump does, and the producer reopens its source at it. Not during a
    /// scratch or a loop, nor without a track.
    #[cfg(any(feature = "web-remote", feature = "slint-ui", test))]
    pub(crate) fn seek_to(&mut self, deck: DeckId, position_ms: u32) -> Result<(), SeekRefused> {
        let i = index(deck);
        let state = self.deck.deck(deck);
        if self.source[i].is_none() {
            return Err(SeekRefused::NoTrack);
        }
        if state.jog_touched || state.loop_state.active.is_some() {
            return Err(SeekRefused::Held);
        }
        self.deck.set_position_ms(deck, position_ms);
        self.seek(i, position_ms);
        Ok(())
    }

    /// Admission and reservation run on the USB control task. Producer must
    /// begin replacement with this exact permit before closing the old file.
    pub(crate) fn request_load(&mut self, deck: DeckId, catalog_index: u32) -> bool {
        self.try_load(deck, catalog_index).is_ok()
    }

    /// [`Self::request_load`], saying why the engine refused.
    pub(crate) fn try_load(&mut self, deck: DeckId, catalog_index: u32) -> Result<(), LoadRefused> {
        self.try_load_from(deck, 0, catalog_index)
    }

    /// A load of track `catalog_index` of stick `source`'s catalog (0 USB 1, 1 USB 2).
    /// Each refusal, whatever its reason, is counted.
    pub(crate) fn try_load_from(
        &mut self,
        deck: DeckId,
        source: usize,
        catalog_index: u32,
    ) -> Result<(), LoadRefused> {
        self.try_load_revision(deck, source, catalog_index, None)
    }

    /// The screen queues the row it drew. A later browse must not redirect LOAD.
    #[cfg(feature = "slint-ui")]
    pub(crate) fn load_shown(&mut self, deck: DeckId, load: crate::deck_view::ShownLoad) {
        use crate::deck_view::{self as view, Row};
        if load.stick != view::stick() {
            return;
        }
        match load.row {
            Row::Track(track) => {
                let _ = self.try_load_revision(deck, load.stick, track, Some(load.revision));
            }
            Row::Node(node) => view::open_shown(load.stick, load.revision, node),
        }
    }

    pub(crate) fn try_load_revision(
        &mut self,
        deck: DeckId,
        source: usize,
        catalog_index: u32,
        revision: Option<u32>,
    ) -> Result<(), LoadRefused> {
        let admitted = self.admit_load(deck, source, catalog_index, revision);
        if admitted.is_err() {
            self.refused_loads = self.refused_loads.wrapping_add(1);
        }
        admitted
    }

    fn admit_load(
        &mut self,
        deck: DeckId,
        source: usize,
        catalog_index: u32,
        revision: Option<u32>,
    ) -> Result<(), LoadRefused> {
        self.transport();
        if !crate::deck_transport::claim_transport() {
            return Err(LoadRefused::Busy);
        }
        let i = index(deck);
        if self.pending_load[i].is_some() {
            return Err(LoadRefused::Busy);
        }
        if self.deck.load_admission(deck).is_err() {
            return Err(LoadRefused::Locked);
        }
        let Some(lease) = self
            .leases
            .get(source)
            .copied()
            .flatten()
            .filter(|l| crate::media_signal::current(*l))
        else {
            return Err(LoadRefused::NoMedia);
        };
        // Check after taking the lease so a reinsert cannot substitute another catalog.
        if revision.is_some_and(|r| r != crate::deck_view::library_revision(source)) {
            return Err(LoadRefused::NoMedia);
        }
        let Ok(permit) = GATES[i].reserve() else {
            return Err(LoadRefused::Busy);
        };
        let request = LoadRequest {
            source,
            lease,
            permit,
            index: catalog_index,
        };
        if LOAD_REQUESTS[i].put(request).is_err() {
            GATES[i].finish(permit);
            return Err(LoadRefused::Busy);
        }
        self.pending_load[i] = Some(permit);
        self.pending_lease[i] = Some(lease);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn load_allowed(&mut self, deck: DeckId) -> bool {
        let allowed = self.deck.load_admission(deck).is_ok();
        self.refused_loads += u32::from(!allowed);
        allowed
    }

    fn apply(&mut self, effects: DeckEffects) {
        for effect in effects.items.into_iter().flatten() {
            match effect {
                DeckEffect::PlaybackRequest {
                    deck,
                    playing,
                    request_id,
                } => {
                    let i = index(deck);
                    let claim = if playing {
                        GATES[i].claim_for_transport()
                    } else {
                        DeckClaim::Free
                    };
                    if claim == DeckClaim::CancelledLoad {
                        self.pending_load[i] = None;
                    }
                    let accepted = !playing
                        || self.loaded[i] && !self.faulted[i] && claim != DeckClaim::Replacing;
                    if accepted {
                        self.playing[i] = playing;
                    }
                    self.deck
                        .resolve_playback_request(deck, request_id, accepted);
                }
                DeckEffect::Pause { deck } => self.playing[index(deck)] = false,
                DeckEffect::Seek { deck, position_ms } => self.seek(index(deck), position_ms),
                DeckEffect::SetLoop {
                    deck,
                    start_ms,
                    end_ms,
                } => {
                    let i = index(deck);
                    self.loop_command[i] = Some(LoopCommand::Set(start_ms, end_ms));
                    self.loop_ms[i] = Some((start_ms, end_ms));
                }
                DeckEffect::ClearLoop { deck } => {
                    let i = index(deck);
                    self.loop_command[i] = Some(LoopCommand::Clear);
                    self.loop_ms[i] = None;
                }
                DeckEffect::SetPitchCentipercent { deck, value } => {
                    self.pitch[index(deck)] = value;
                }
                DeckEffect::JogNudge { deck, ticks } => self.nudge[index(deck)].add(ticks),
                // The render graph reads the FX from the deck state per block.
                DeckEffect::ApplyBeatFx { .. } | DeckEffect::ApplyPadFx { .. } => {}
                DeckEffect::PersistHotCues { deck, bank } => {
                    // The cues are the track's, not one deck's copy: another deck with
                    // the track takes the edit too, so its next edit keeps this one.
                    for i in self.decks_with(bank.track_id()) {
                        if i != index(deck) {
                            let _ = self.deck.update_local_hot_cues(DECKS[i], bank);
                        }
                    }
                    self.persist(CueSave::Hot(bank));
                }
                DeckEffect::ScratchJog { deck, ticks, epoch } => {
                    if epoch == self.deck.deck(deck).scratch_epoch {
                        let i = index(deck);
                        self.scratch_ticks[i] =
                            self.scratch_ticks[i].saturating_add(i32::from(ticks));
                    }
                }
            }
        }
    }

    /// Asks deck `i`'s producer to reopen its source at `position_ms`.
    fn seek(&mut self, i: usize, position_ms: u32) {
        if let Some(source) = self.source[i] {
            self.next_seek = self.next_seek.wrapping_add(1).max(1);
            let request = SeekRequest {
                source,
                id: self.next_seek,
                target_ms: position_ms,
            };
            self.seeking[i] = Some(request);
            self.unsent_seek[i] = Some(request);
            // Censor held across the jump needs a fresh press: the new position has
            // no history behind it.
            self.deck.end_censor(DECKS[i]);
            self.seek_epoch[i] = None;
            self.cushion[i] = None;
            self.revision[i] = self.revision[i].wrapping_add(1);
            self.publish_seek(i);
        }
    }

    /// Deck `i`'s jog ticks for the next render block while its loaded track's
    /// jog is touched, `None` when no gesture may run.
    pub(crate) fn take_scratch(&mut self, i: usize) -> Option<i16> {
        // In loop adjust the jog edits the loop, and the deck keeps playing it.
        let state = self.deck.deck(DECKS[i]);
        let touched = state.jog_touched
            && state.loop_adjust_mode == ruzina_deck::LoopAdjustMode::None
            && self.loaded[i]
            && !self.faulted[i]
            && self.seeking[i].is_none();
        if !touched {
            self.scratch_ticks[i] = 0;
            return None;
        }
        let ticks = self.scratch_ticks[i].clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        self.scratch_ticks[i] -= ticks;
        Some(ticks as i16)
    }

    /// The loop change for deck `i`'s reader, once.
    pub(crate) fn take_loop_command(&mut self, i: usize) -> Option<LoopCommand> {
        self.loop_command[i].take()
    }

    /// Keeps `bank` for the flash journal: it replaces the track's waiting
    /// bank of its kind, or joins the queue, dropping the oldest (and counting it
    /// lost) when the queue is full.
    fn queue_hot_cues(&mut self, bank: CueSave) {
        // A refused bank of the same kind and track is old word now; this one goes to
        // flash in its place.
        self.drop_refused(&bank);
        let queue = &mut self.hot_cue_saves;
        if let Some(waiting) = queue
            .iter_mut()
            .flatten()
            .find(|waiting| waiting.replaced_by(&bank))
        {
            *waiting = bank;
            return;
        }
        if queue[HOT_CUE_SAVES_QUEUED - 1].is_some() {
            queue.copy_within(1.., 0);
            queue[HOT_CUE_SAVES_QUEUED - 1] = None;
            self.hot_cues_lost = self.hot_cues_lost.saturating_add(1);
        }
        if let Some(free) = queue.iter_mut().find(|slot| slot.is_none()) {
            *free = Some(bank);
        }
    }

    /// Puts back a bank flash did not take, at the head of the queue: it is the oldest.
    /// A newer bank of its track already waiting replaces it; a full queue drops it.
    fn requeue_hot_cues(&mut self, bank: CueSave) {
        let queue = &mut self.hot_cue_saves;
        if queue
            .iter()
            .flatten()
            .any(|waiting| bank.replaced_by(waiting))
        {
            return;
        }
        if queue[HOT_CUE_SAVES_QUEUED - 1].is_some() {
            self.hot_cues_lost = self.hot_cues_lost.saturating_add(1);
            return;
        }
        queue.copy_within(..HOT_CUE_SAVES_QUEUED - 1, 1);
        queue[0] = Some(bank);
    }

    /// Keeps a bank the journal refused, for reloads: not offered again. A newer bank of
    /// its track already waiting makes it old word; with no room the oldest goes, lost.
    fn refuse_hot_cues(&mut self, bank: CueSave) {
        if self
            .hot_cue_saves
            .iter()
            .flatten()
            .any(|waiting| bank.replaced_by(waiting))
        {
            return;
        }
        // The newest refusal goes last, so the oldest is the first to go.
        self.drop_refused(&bank);
        let refused = &mut self.hot_cues_refused;
        if refused.iter().all(Option::is_some) {
            refused.copy_within(1.., 0);
            refused[HOT_CUES_REFUSED_KEPT - 1] = None;
            self.hot_cues_lost = self.hot_cues_lost.saturating_add(1);
        }
        if let Some(free) = refused.iter_mut().find(|slot| slot.is_none()) {
            *free = Some(bank);
        }
    }

    /// Drops the refused banks `bank` replaces, the others keeping their order with the
    /// free places after them.
    fn drop_refused(&mut self, bank: &CueSave) {
        let mut kept = 0;
        for i in 0..HOT_CUES_REFUSED_KEPT {
            if let Some(refused) = self.hot_cues_refused[i]
                && !refused.replaced_by(bank)
            {
                self.hot_cues_refused[kept] = Some(refused);
                kept += 1;
            }
        }
        self.hot_cues_refused[kept..].fill(None);
    }

    /// Offers the oldest waiting bank to the SD owner, outside the audio fill.
    /// A bank stays the engine's until the owner reports flash holds it: one
    /// it could not save goes back to the queue, and none is offered while
    /// the owner's journal is down, so a reload in this session still gets it. One the
    /// journal refused is kept aside, and the queue goes on.
    pub(crate) fn flush_hot_cues(&mut self) {
        use crate::deck_transport::{
            HOT_CUE_SAVES, HOT_CUE_STORE_UP, SaveOutcome, hot_cue_saves_done,
        };
        use core::sync::atomic::Ordering;
        let (done, outcome) = hot_cue_saves_done();
        // Only one write may overtake these reads. Subsequent edits coalesce in
        // the normal queue and take precedence over this saved copy. Later loads
        // cannot extend the wait by replacing a permit on the same deck.
        if let Some((_, readers)) = &self.saved_for_load
            && !(0..2).any(|i| readers[i].is_some() && self.pending_load[i] == readers[i])
        {
            self.saved_for_load = None;
        }
        let mut offer = true;
        if let Some((bank, offered_at)) = self.hot_cue_in_flight {
            if offered_at == done {
                offer = false;
            } else {
                self.hot_cue_in_flight = None;
                match outcome {
                    SaveOutcome::Saved => {
                        if self.pending_load.iter().any(Option::is_some) {
                            self.saved_for_load = Some((bank, self.pending_load));
                        }
                    }
                    SaveOutcome::Failed => self.requeue_hot_cues(bank),
                    SaveOutcome::Refused => self.refuse_hot_cues(bank),
                }
            }
        }
        if offer
            && self.saved_for_load.is_none()
            && HOT_CUE_STORE_UP.load(Ordering::Acquire)
            && let Some(bank) = self.hot_cue_saves[0]
            && HOT_CUE_SAVES.put(bank).is_ok()
        {
            self.hot_cue_in_flight = Some((bank, done));
            self.hot_cue_saves.copy_within(1.., 0);
            self.hot_cue_saves[HOT_CUE_SAVES_QUEUED - 1] = None;
        }
        let unsaved = self.hot_cue_saves.iter().flatten().count()
            + usize::from(self.hot_cue_in_flight.is_some());
        crate::deck_view::HOT_CUES_UNSAVED.store(unsaved as u32, Ordering::Relaxed);
        let refused = self.hot_cues_refused.iter().flatten().count();
        crate::deck_view::HOT_CUES_REFUSED.store(refused as u32, Ordering::Relaxed);
        // Tracks, not decks: one loaded on both counts once. A deck whose stick went
        // holds no track, whatever it held.
        let holds = |i: usize| {
            self.unread_edited[i] != 0 && self.source[i].is_some() && self.track_id[i].is_some()
        };
        let unread = (0..2)
            .filter(|&i| holds(i) && !(i == 1 && holds(0) && self.track_id[0] == self.track_id[1]))
            .count();
        crate::deck_view::HOT_CUES_UNREAD.store(unread as u32, Ordering::Relaxed);
        crate::deck_view::HOT_CUES_LOST.store(self.hot_cues_lost, Ordering::Relaxed);
    }

    /// The banks flash may not hold yet: the queue, then the one in flight, which is
    /// older than a bank of its own kind and track in the queue, then the refused ones,
    /// newest first, which are older still. By reference: a load looks through them
    /// inside the audio fill, whose stack is small.
    fn unsaved(&self) -> impl Iterator<Item = &CueSave> {
        self.hot_cue_saves
            .iter()
            .flatten()
            .chain(self.hot_cue_in_flight.as_ref().map(|(bank, _)| bank))
            .chain(self.hot_cues_refused.iter().rev().flatten())
    }

    /// A pending edit wins over a write acknowledged since the load began.
    /// The latter is already durable and is excluded from the unsaved counters.
    fn load_overrides(&self) -> impl Iterator<Item = &CueSave> {
        self.unsaved()
            .chain(self.saved_for_load.as_ref().map(|(bank, _)| bank))
    }

    /// The newest local bank that supersedes a load's flash snapshot.
    fn hot_cues_for_load(&self, id: MediaTrackId) -> Option<HotCueBank> {
        for save in self.load_overrides() {
            if let CueSave::Hot(bank) = save
                && bank.track_id() == id
            {
                return Some(*bank);
            }
        }
        None
    }

    /// True if a local edit overrides the memory list read by this load.
    /// Keep bank copies out of the audio fill's transport frame.
    #[inline(never)]
    fn take_own_memory(
        &mut self,
        i: usize,
        id: MediaTrackId,
        persisted: Option<&MemoryCueBank>,
    ) -> bool {
        let mut own = persisted.filter(|bank| bank.track_id() == id);
        let mut waiting = false;
        for save in self.load_overrides() {
            match save {
                CueSave::Memory(bank) if bank.track_id() == id => {
                    own = Some(bank);
                    waiting = true;
                    break;
                }
                CueSave::MemoryReset(reset) if *reset == id => {
                    own = None;
                    waiting = true;
                    break;
                }
                _ => {}
            }
        }
        self.memory_own[i] = own.copied();
        waiting
    }

    /// Each deck's Hot Cue pads that hold a cue, as bits.
    pub(crate) fn hot_cue_masks(&self) -> [u8; 2] {
        DECKS.map(|deck| {
            self.deck
                .hot_cues(deck)
                .map_or(0, |bank| bank.exists_mask())
        })
    }

    /// Each deck's Beat FX and Pad FX for the next render block.
    pub(crate) fn fx_controls(&self) -> [ruzina_audio_runtime::fx::DeckFxControl; 2] {
        ruzina_audio_runtime::fx::product_fx_controls(&self.deck)
    }

    /// The LEDs the deck state decides, as on the native firmware.
    pub(crate) fn refresh_leds(&self, leds: &mut ControllerLedFrame) {
        use ruzina_controller_core::{BeatFxTarget, LedState, LedUpdate, SemanticLedId};
        use ruzina_deck::{LoopAdjustMode, PadFxBank};
        let mut set = |led, deck, on| {
            let state = if on { LedState::On } else { LedState::Off };
            leds.set(LedUpdate { led, deck, state });
        };
        let (playing, loops, hot_cues) = (self.playing(), self.loop_leds(), self.hot_cue_masks());
        let beat_fx = self.deck.beat_fx();
        for (i, deck) in DECKS.into_iter().enumerate() {
            let state = self.deck.deck(deck);
            let this = Some(deck);
            set(SemanticLedId::PLAY, this, playing[i]);
            set(SemanticLedId::SYNC, this, state.sync_enabled);
            set(SemanticLedId::LOOP_IN, this, loops[i].0);
            set(SemanticLedId::LOOP_OUT, this, loops[i].1);
            set(SemanticLedId::CENSOR, this, state.censor_active);
            set(
                SemanticLedId::VINYL,
                this,
                state.jog_mode == ruzina_deck::JogMode::Vinyl,
            );
            let adjust = state.loop_adjust_mode;
            set(
                SemanticLedId::LOOP_ADJUST_IN,
                this,
                adjust == LoopAdjustMode::In,
            );
            set(
                SemanticLedId::LOOP_ADJUST_OUT,
                this,
                adjust == LoopAdjustMode::Out,
            );
            for (led, mode) in [
                (SemanticLedId::PAD_MODE_HOT_CUE, PadMode::HotCue),
                (SemanticLedId::PAD_MODE_BEAT_LOOP, PadMode::BeatLoop),
                (SemanticLedId::PAD_MODE_BEAT_JUMP, PadMode::BeatJump),
                (SemanticLedId::PAD_MODE_KEY_SHIFT, PadMode::KeyShift),
                (SemanticLedId::PAD_MODE_KEYBOARD, PadMode::Keyboard),
                (SemanticLedId::PAD_MODE_PAD_FX1, PadMode::PadFx1),
                (SemanticLedId::PAD_MODE_PAD_FX2, PadMode::PadFx2),
                (SemanticLedId::PAD_MODE_SAMPLER, PadMode::Sampler),
            ] {
                let shown = if self.sampler[i] {
                    PadMode::Sampler
                } else {
                    state.pad_mode
                };
                set(led, this, shown == mode);
            }
            let (held_mode, held) = self.pads_held[i];
            let held = |mode, pad: u8| held_mode == Some(mode) && held >> pad & 1 != 0;
            // The Beat Loop pad lights while its loop runs unchanged; any pad of the
            // Beat Loop and Beat Jump banks lights while it is held.
            let loop_pad = self.loop_pad[i]
                .filter(|(_, region)| self.loop_ms[i] == Some(*region))
                .map(|(pad, _)| pad);
            for pad in 0..8u8 {
                if let Some(led) = SemanticLedId::hot_cue_pad(pad) {
                    set(led, this, hot_cues[i] >> pad & 1 != 0);
                }
                if let Some(led) = SemanticLedId::beat_loop_pad(pad) {
                    set(
                        led,
                        this,
                        loop_pad == Some(pad) || held(PadMode::BeatLoop, pad),
                    );
                }
                if let Some(led) = SemanticLedId::beat_jump_pad(pad) {
                    set(led, this, held(PadMode::BeatJump, pad));
                }
                let fx = |bank| {
                    state
                        .active_pad_fx
                        .is_some_and(|active| active.bank == bank && active.pad == pad)
                };
                if let Some(led) = SemanticLedId::pad_fx1_pad(pad) {
                    set(led, this, fx(PadFxBank::One));
                }
                if let Some(led) = SemanticLedId::pad_fx2_pad(pad) {
                    set(led, this, fx(PadFxBank::Two));
                }
            }
            let target = if i == 0 {
                BeatFxTarget::ChannelOne
            } else {
                BeatFxTarget::ChannelTwo
            };
            set(
                SemanticLedId::BEAT_FX_ON,
                this,
                beat_fx.enabled
                    && (beat_fx.target == BeatFxTarget::Both || beat_fx.target == target),
            );
        }
        set(SemanticLedId::TRACK_LOAD_DECK1, None, self.loaded[0]);
        set(SemanticLedId::TRACK_LOAD_DECK2, None, self.loaded[1]);
    }

    /// Each deck's Loop In and Loop Out LEDs: In from the press that marks
    /// the start, Out once the loop runs.
    pub(crate) fn loop_leds(&self) -> [(bool, bool); 2] {
        DECKS.map(|deck| {
            let active = self.loop_ms[index(deck)].is_some();
            let marked = self.deck.deck(deck).loop_state.pending_in_ms.is_some();
            (active || marked, active)
        })
    }

    /// Deck `i`'s active loop start, in milliseconds.
    pub(crate) fn loop_start_ms(&self, i: usize) -> Option<u32> {
        self.loop_ms[i].map(|(start, _)| start)
    }

    /// The reader reached the loop end without the loop start in its
    /// history: one seek there, after which the loop replays seamlessly.
    pub(crate) fn seek_loop_start(&mut self, i: usize, start_ms: u32) {
        if self.seeking[i].is_none_or(|request| request.target_ms != start_ms) {
            self.seek(i, start_ms);
        }
    }

    /// Each deck's Master Tempo, for the mix's keylock.
    pub(crate) fn master_tempo(&self) -> [bool; 2] {
        DECKS.map(|deck| self.deck.deck(deck).master_tempo)
    }

    /// Censor held on a deck that plays its track, not while it seeks.
    pub(crate) fn censor(&self) -> [bool; 2] {
        core::array::from_fn(|i| {
            let state = self.deck.deck(DECKS[i]);
            state.censor_active
                && state.playing
                && self.loaded[i]
                && !self.faulted[i]
                && self.seeking[i].is_none()
        })
    }

    /// A stick gone stops the decks reading it, and only those. A load from it is
    /// withdrawn: the deck's own track, maybe on the other stick, plays on unless the
    /// producer had already closed it for that load.
    fn media_gone(&mut self, gone: MediaLease) {
        for (i, deck) in DECKS.into_iter().enumerate() {
            let mut stops = self.source[i].is_some_and(|request| request.lease == gone);
            if self.pending_lease[i] == Some(gone)
                && let Some(permit) = self.pending_load[i].take()
            {
                stops |= GATES[i].withdraw(permit) == Withdrawal::DuringReplacement;
            }
            if !stops {
                continue;
            }
            if self.source[i].take().is_some() {
                self.load_generation[i] = self.load_generation[i].wrapping_add(1);
            }
            self.loaded[i] = false;
            self.faulted[i] = false;
            self.playing[i] = false;
            self.seeking[i] = None;
            self.unsent_seek[i] = None;
            self.seek_epoch[i] = None;
            self.cushion[i] = None;
            self.nudge[i].clear();
            self.loop_command[i] = Some(LoopCommand::Clear);
            self.loop_ms[i] = None;
            self.deck.unload_track(deck);
            self.revision[i] = self.revision[i].wrapping_add(1);
            TRACK_INDEX[i].store(u32::MAX, Ordering::Release);
            STATUS[i][0].store(0, Ordering::Relaxed);
            STATUS[i][1].store(0, Ordering::Relaxed);
            crate::deck_view::LIVE[i].store(crate::deck_view::DeckSnapshot::default());
        }
    }

    /// Commits loads the producers published; returns each deck's playback
    /// and pitch (with the jog bend) for the next render block.
    pub(crate) fn transport(&mut self) -> ([bool; 2], [i16; 2]) {
        for (source, new) in MEDIA.iter().enumerate() {
            if let Some(started) = new.take() {
                // A new session of the same stick ends the old one, even when the
                // engine never saw it revoked in between.
                if let Some(old) = self.leases[source].filter(|old| *old != started) {
                    self.media_gone(old);
                }
                self.leases[source] = Some(started);
            }
        }
        for source in 0..SOURCES {
            if let Some(gone) = self.leases[source].filter(|l| !crate::media_signal::current(*l)) {
                self.leases[source] = None;
                self.media_gone(gone);
            }
        }
        for deck in DECKS {
            let i = index(deck);
            let Some(result) = LOAD_RESULTS[i].take() else {
                continue;
            };
            if self.pending_load[i] != Some(result.request.permit)
                || self.leases.get(result.request.source).copied().flatten()
                    != Some(result.request.lease)
            {
                // A result of an older session of its stick ends its own load.
                if self.pending_load[i] == Some(result.request.permit) {
                    self.pending_load[i] = None;
                }
                GATES[i].finish(result.request.permit);
                continue;
            }
            let id = MediaTrackId(result.track_id);
            let source = if result.source_cues.track_id() == id {
                result.source_cues
            } else {
                HotCueBank::empty(id)
            };
            use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
            // The other deck with the track has its newest cues of each kind it knows or
            // edited: its edits reach it, and it took any still waiting for flash at its
            // own load. A kind it could not read, and did not edit, this load's read
            // fills in. Else a bank still waiting for flash is newer than what flash holds.
            let peer = (0..2)
                .find(|&j| j != i && self.source[j].is_some() && self.track_id[j] == Some(id));
            let from_peer = peer.map_or(0, |j| !self.cues_unread[j] | self.unread_edited[j]);
            let waiting = self.hot_cues_for_load(id);
            let persisted = match peer {
                Some(j) if from_peer & UNREAD_HOT != 0 => self.deck.local_hot_cues(DECKS[j]),
                _ => waiting.or(result.persisted_cues.filter(|bank| bank.track_id() == id)),
            };
            let committed = result.ready
                && self
                    .deck
                    .commit_track_load(deck, id, result.bpm_x100, source, persisted)
                    .is_ok();
            if !committed {
                self.deck.unload_track(deck);
            }
            // Own memory cues still waiting for flash are newer than what flash holds.
            self.track_id[i] = committed.then_some(id);
            self.serial[i] = result.serial;
            if committed {
                let mut unread = result.unread;
                // What waits for flash is whole: it does not need flash's copy.
                if waiting.is_some() {
                    unread &= !UNREAD_HOT;
                }
                match peer {
                    Some(j) if from_peer & UNREAD_MEMORY != 0 => {
                        self.memory_own[i] = self.memory_own[j];
                    }
                    _ => {
                        if self.take_own_memory(i, id, result.persisted_memory.as_ref()) {
                            unread &= !UNREAD_MEMORY;
                        }
                    }
                }
                let mut edited = 0;
                if let Some(j) = peer {
                    // Kinds taken from the other deck are as known as they are there.
                    unread = unread & !from_peer | self.cues_unread[j] & from_peer;
                    edited = self.unread_edited[j] & from_peer;
                    // Kinds it could not read, and this load could, it takes from here.
                    let filled = self.cues_unread[j] & !from_peer & !unread;
                    if filled & UNREAD_HOT != 0
                        && let Some(bank) = self.deck.local_hot_cues(deck)
                    {
                        let _ = self.deck.update_local_hot_cues(DECKS[j], bank);
                    }
                    if filled & UNREAD_MEMORY != 0 {
                        self.memory_own[j] = self.memory_own[i];
                        self.memory_changed(j);
                    }
                    self.cues_unread[j] &= !filled;
                }
                self.cues_unread[i] = unread;
                self.unread_edited[i] = edited;
            } else {
                self.memory_own[i] = None;
                self.cues_unread[i] = 0;
                self.unread_edited[i] = 0;
            }
            self.loaded[i] = committed;
            self.faulted[i] = false;
            self.source[i] = committed.then_some(result.request);
            self.memory_unsent[i] = committed;
            self.memory_rev[i] = self.memory_rev[i].wrapping_add(1);
            self.load_generation[i] = self.load_generation[i].wrapping_add(1);
            self.revision[i] = self.revision[i].wrapping_add(1);
            self.playing[i] = false;
            self.seeking[i] = None;
            self.unsent_seek[i] = None;
            self.seek_epoch[i] = None;
            self.loop_command[i] = Some(LoopCommand::Clear);
            self.loop_ms[i] = None;
            // A new track starts like a seek: its producer published Ready
            // after opening this epoch with one block, so a Play right after
            // the load waits for the same buffered cushion. A later Play
            // finds the ring already full and does not wait.
            self.cushion[i] = committed.then(|| (RINGS[i].epoch(), 0));
            self.nudge[i].clear();
            // The C display's titles are USB 1's.
            TRACK_INDEX[i].store(
                if committed && result.request.source == 0 {
                    result.request.index
                } else {
                    u32::MAX
                },
                Ordering::Release,
            );
            self.pending_load[i] = None;
            GATES[i].finish(result.request.permit);
        }
        for i in 0..2 {
            self.publish_seek(i);
            if let Some(result) = SEEK_RESULTS[i].take()
                && self.seeking[i] == Some(result.request)
                && self.source[i] == Some(result.request.source)
            {
                self.seeking[i] = None;
                self.faulted[i] =
                    matches!(result.outcome, SeekOutcome::Failed | SeekOutcome::Cancelled);
                self.seek_epoch[i] = Some(result.epoch);
                self.cushion[i] = Some((result.epoch, 0));
                self.deck.set_position_ms(DECKS[i], result.position_ms);
                if result.outcome != SeekOutcome::Ready {
                    self.playing[i] = false;
                    self.deck.finish_playback(DECKS[i], result.position_ms);
                    self.seek_epoch[i] = None;
                    self.cushion[i] = None;
                }
                self.revision[i] = self.revision[i].wrapping_add(1);
            }
        }
        let pitch = core::array::from_fn(|i| self.nudge[i].apply_centipercent(self.pitch[i]));
        crate::media_signal::playback(self.playing, pitch);
        crate::deck_transport::transport_live(self.playing.into_iter().any(|playing| playing));
        (
            core::array::from_fn(|i| {
                self.playing[i] && self.seeking[i].is_none() && self.cushion[i].is_none()
            }),
            pitch,
        )
    }

    pub(crate) fn connection(&mut self, connected: bool) {
        self.connected = connected;
        // A Shift + BEAT SYNC still held when the controller goes away is dropped: no
        // release will come, and neither a range step nor Master Tempo should follow.
        if !connected {
            self.tempo_range_held = [None; 2];
        }
        for effects in self.deck.set_controller_connected(connected) {
            self.apply(effects);
        }
    }

    fn publish_seek(&mut self, i: usize) {
        if let Some(request) = self.unsent_seek[i]
            && SEEK_REQUESTS[i].put(request).is_ok()
        {
            self.unsent_seek[i] = None;
        }
    }
    pub(crate) fn revision(&self) -> [u32; 2] {
        self.revision
    }

    /// After a render block of `frames`: reports positions, decays the jog
    /// bend and stops a deck whose track has played out.
    pub(crate) fn progress(&mut self, readers: &[Reader; 2], frames: u32) {
        #[cfg(feature = "uac-profile")]
        let fx = self.fx_controls();
        // Shift + BEAT SYNC held for a second turns the deck's Master Tempo over, once.
        for deck in DECKS {
            let i = index(deck);
            if let Some(held) = self.tempo_range_held[i]
                && held != TEMPO_RANGE_FIRED
            {
                let held = held.saturating_add(frames);
                self.tempo_range_held[i] = Some(held);
                if held >= TEMPO_RANGE_HOLD_FRAMES {
                    self.tempo_range_held[i] = Some(TEMPO_RANGE_FIRED);
                    let effects = self.deck.handle_control(ControlEvent {
                        deck: Some(deck),
                        control: SemanticControl::DeckExtAction,
                        value: ControlValue::DeckExtAction(DeckExtActionValue {
                            action: DeckExtAction::MasterTempo,
                            pressed: true,
                        }),
                    });
                    self.apply(effects);
                }
            }
        }
        for deck in DECKS {
            let i = index(deck);
            let reader = &readers[i];
            self.nudge[i].advance(frames, RENDER_SAMPLE_RATE_HZ);
            if self.seek_epoch[i] == Some(reader.epoch()) {
                self.seek_epoch[i] = None;
            }
            if let Some((epoch, waited)) = self.cushion[i] {
                let ready = reader.epoch() == epoch
                    && (reader.buffered(&RINGS[i]) >= SEEK_CUSHION_FRAMES
                        || reader.ended(&RINGS[i]));
                self.cushion[i] =
                    (!ready && waited < SEEK_CUSHION_MAX_BLOCKS).then_some((epoch, waited + 1));
            }
            let position_ms = reader.position_ms();
            if self.loaded[i]
                && self.seeking[i].is_none()
                && self.seek_epoch[i].is_none()
                && reader.rate() != 0
            {
                self.deck.set_position_ms(deck, position_ms);
                if self.playing[i]
                    && !reader.looping()
                    && reader.ended(&RINGS[i])
                    && reader.buffered(&RINGS[i]) == 0
                {
                    self.deck.finish_playback(deck, position_ms);
                    self.playing[i] = false;
                    #[cfg(feature = "soak-autoplay")]
                    self.auto.track_ended(i);
                }
            }
            let flags = u32::from(self.loaded[i]) | u32::from(self.playing[i]) << 1;
            // The fill profile also records what the deck was doing: scratch, Beat FX,
            // Pad FX, a loop, playback from the history, Master Tempo on, and playback
            // through the keylock.
            #[cfg(feature = "uac-profile")]
            let flags = {
                let beat = &fx[i].beat;
                let beat_on = fx[i].beat_selected
                    && (beat.filter.enabled || beat.time.enabled || beat.flanger.enabled);
                flags
                    | u32::from(reader.scratching()) << 2
                    | u32::from(beat_on) << 3
                    | u32::from(fx[i].pad.active) << 4
                    | u32::from(self.loop_ms[i].is_some()) << 5
                    | u32::from(reader.replaying()) << 6
                    | u32::from(self.deck.deck(deck).master_tempo) << 7
                    | u32::from(crate::deck_mix::KEYLOCKING[i].load(Ordering::Relaxed)) << 8
            };
            self.censor_ms[i] = reader.censor_ms();
            STATUS[i][0].store(self.deck.deck(deck).position_ms, Ordering::Relaxed);
            STATUS[i][1].store(flags, Ordering::Relaxed);
            self.publish_view(i);
        }
        self.align_phase(readers);
        crate::deck_view::FX.store(self.fx_view().pack(), Ordering::Relaxed);
    }

    /// Deck `i` as the screen shows it.
    fn publish_view(&self, i: usize) {
        use crate::deck_view::{
            CENSOR, DeckSnapshot, LIVE, LOADED, LOOPING, MASTER_TEMPO, PLAYING, QUANTIZE, SYNC,
        };
        let state = self.deck.deck(DECKS[i]);
        let flag = |on: bool, flag: u32| if on { flag } else { 0 };
        // Censor shows the backward audio heard; the deck runs on underneath.
        LIVE[i].store(DeckSnapshot {
            position_ms: self.censor_ms[i].unwrap_or(state.position_ms),
            flags: flag(self.loaded[i] && !self.faulted[i], LOADED)
                | flag(self.playing[i], PLAYING)
                | flag(state.sync_enabled, SYNC)
                | flag(state.master_tempo, MASTER_TEMPO)
                | flag(self.loop_ms[i].is_some(), LOOPING)
                | flag(state.quantize_enabled, QUANTIZE)
                | flag(self.censor_ms[i].is_some(), CENSOR),
            pitch_centipercent: i32::from(state.pitch_centipercent),
            bpm_x100: state.base_bpm_x100,
            serial: self.serial[i],
        });
    }

    /// The Beat FX panel as the screen shows it.
    pub(crate) fn fx_view(&self) -> crate::deck_view::FxSnapshot {
        use ruzina_controller_core::BeatFxTarget;
        use ruzina_deck::{BeatFxBeat, BeatFxEffect};
        let fx = self.deck.beat_fx();
        crate::deck_view::FxSnapshot {
            effect: match fx.effect {
                BeatFxEffect::Filter => 0,
                BeatFxEffect::Echo => 1,
                BeatFxEffect::Flanger => 2,
                BeatFxEffect::Delay => 3,
            },
            beat: match fx.beat {
                BeatFxBeat::Quarter => 0,
                BeatFxBeat::Half => 1,
                BeatFxBeat::One => 2,
                BeatFxBeat::Two => 3,
                BeatFxBeat::Four => 4,
            },
            target: match fx.target {
                BeatFxTarget::Both => 0,
                BeatFxTarget::ChannelOne => 1,
                BeatFxTarget::ChannelTwo => 2,
            },
            depth: fx.depth,
            on: fx.enabled,
        }
    }

    /// The confirmed playback, for the Play LEDs.
    pub(crate) const fn playing(&self) -> [bool; 2] {
        self.playing
    }

    /// The engine's own view of a deck, for tests and telemetry.
    #[cfg(test)]
    pub(crate) fn deck(&self, deck: DeckId) -> &ruzina_deck::DeckState {
        self.deck.deck(deck)
    }

    /// Loads refused, for any reason, since boot.
    pub(crate) const fn refused_loads(&self) -> u32 {
        self.refused_loads
    }
}

/// The Beat FX as the deck screen shows it (`deck_view::FxSnapshot::pack`), for the fill
/// profile: its low two bits are the effect.
#[cfg(feature = "idf-uac-profile")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_fx_word() -> u32 {
    crate::deck_view::FX.load(Ordering::Relaxed)
}

/// Writes deck 1 and 2 position (ms) and flags (bit 0 loaded, bit 1
/// playing) to `out[0..4]`. Any task: the values are published atomically.
///
/// # Safety
/// `out` must be valid for four `u32` writes.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_engine_status(out: *mut u32) {
    if out.is_null() {
        return;
    }
    let values = [
        STATUS[0][0].load(Ordering::Relaxed),
        STATUS[0][1].load(Ordering::Relaxed),
        STATUS[1][0].load(Ordering::Relaxed),
        STATUS[1][1].load(Ordering::Relaxed),
    ];
    // SAFETY: the caller provides four writable u32 slots.
    unsafe { core::ptr::copy_nonoverlapping(values.as_ptr(), out, values.len()) };
}

/// `grid`, when it is the export of the load `source` and `serial` name: the same
/// catalogue index alone may be an older load's.
fn loaded_grid(
    grid: &Option<Box<Grid>>,
    source: Option<LoadRequest>,
    serial: u32,
) -> Option<&Grid> {
    let loaded = source.map(|source| source.index);
    grid.as_deref()
        .filter(|grid| Some(grid.index) == loaded && grid.serial == serial)
}

/// `grid`'s beats, when it is the loaded track's ([`loaded_grid`]) and has beats.
fn grid_of(grid: &Option<Box<Grid>>, source: Option<LoadRequest>, serial: u32) -> Option<&[Beat]> {
    loaded_grid(grid, source, serial)
        .filter(|grid| !grid.beats.is_empty())
        .map(|grid| &*grid.beats)
}

/// `ms` for a beat sync report: offset so that a negative value stays positive.
fn report_ms(ms: i32) -> u32 {
    (ms + PHASE_REPORT_ZERO).max(0) as u32
}

/// Where `beats` puts `ms`: the beat at or before it, and how far into that beat, as a
/// fraction. `None` before the first beat or from the last one on.
pub(crate) fn beat_at(beats: &[Beat], ms: u32) -> Option<(usize, f32)> {
    let next = beats.partition_point(|beat| beat.time_ms <= ms);
    let at = next.checked_sub(1)?;
    let (start, end) = (beats[at].time_ms, beats.get(next)?.time_ms);
    Some((at, (ms - start) as f32 / (end - start) as f32))
}

/// The jumps, in milliseconds of the target's track, that put the target at the
/// reference's place in the bar: on a beat with the reference beat's number, as far into
/// that beat. Returns the nearest, and the nearest the other way (the nearest again
/// when there is none); the reader takes the second when it cannot make the first.
/// `None` when either position lies outside its grid.
pub(crate) fn phase_jump_ms(
    target: &[Beat],
    target_ms: u32,
    reference: &[Beat],
    reference_ms: u32,
) -> Option<(i32, i32)> {
    let (beat, fraction) = beat_at(reference, reference_ms)?;
    let phase = reference[beat].phase;
    let (at, _) = beat_at(target, target_ms)?;
    let jumps = (at.saturating_sub(8)..(at + 9).min(target.len() - 1))
        .filter(|&j| target[j].phase == phase)
        .map(|j| {
            let length = target[j + 1].time_ms - target[j].time_ms;
            let ms = target[j].time_ms as f32 + fraction * length as f32;
            (ms + 0.5) as i64 - i64::from(target_ms)
        });
    let nearest = jumps.clone().min_by_key(|jump| jump.abs())?;
    let other = jumps
        .filter(|jump| jump.signum() != nearest.signum())
        .min_by_key(|jump| jump.abs())
        .unwrap_or(nearest);
    Some((nearest as i32, other as i32))
}

/// A controller's VINYL button (the DDJ-SB3's) flips the deck's jog as the Settings page
/// does: the setting changes, and is saved like a change made there, so that applying the
/// settings later keeps the flip. The deck gets the mode the setting now holds. Every other
/// event passes as it is.
#[cfg(feature = "slint-ui")]
fn jog_toggle_as_setting(event: ControlEvent) -> ControlEvent {
    use ruzina_settings::JogMode;
    let (Some(deck), ControlValue::DeckExtAction(action)) = (event.deck, event.value) else {
        return event;
    };
    if action.action != DeckExtAction::JogToggle || !action.pressed {
        return event;
    }
    let i = index(deck);
    let settings = crate::deck_settings::change(crate::controller_midi::now_ms(), |s| {
        s.jog_modes[i] = match s.jog_modes[i] {
            JogMode::Vinyl => JogMode::Cdj,
            JogMode::Cdj => JogMode::Vinyl,
        };
    });
    let action = match settings.jog_modes[i] {
        JogMode::Vinyl => DeckExtAction::JogVinyl,
        JogMode::Cdj => DeckExtAction::JogCdj,
    };
    ControlEvent {
        value: ControlValue::DeckExtAction(DeckExtActionValue {
            action,
            pressed: true,
        }),
        ..event
    }
}

#[cfg(test)]
mod tests;

/// Confirmed catalog index, or -1. Snapshot only; safe on the display task.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_engine_track(deck: u32) -> i32 {
    if !(1..=2).contains(&deck) {
        return -1;
    }
    TRACK_INDEX[deck as usize - 1].load(Ordering::Acquire) as i32
}

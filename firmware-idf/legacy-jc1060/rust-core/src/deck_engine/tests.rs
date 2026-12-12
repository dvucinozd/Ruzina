use super::*;
use crate::deck_mix::Mix;
use crate::deck_play::attach_ring;
use crate::deck_transport::{LOAD_RESULTS, LoadResult};
use ruzina_audio_dsp::PcmFrame;
use ruzina_controller_core::{ControlValue, PadAction, PadMode, SemanticControl};
use ruzina_deck::DeckState;

/// No cues, for a track with no Rekordbox analysis: not this track's bank.
const NO_CUES: HotCueBank = HotCueBank::empty(MediaTrackId([0; 16]));

fn event(control: SemanticControl, value: ControlValue) -> ControlEvent {
    ControlEvent {
        deck: Some(DeckId::One),
        control,
        value,
    }
}

fn press(mix: &mut Mix, control: SemanticControl, pressed: bool) {
    mix.control(&event(control, ControlValue::Pressed(pressed)));
}

/// What a producer does for a new epoch at `ms`: 20000 frames of a
/// constant 48 kHz source from that position (the ring still holds the old
/// epoch's frames until the reader follows).
fn serve(ms: u32) {
    RINGS[0].restart_at(48_000, ms * 48);
    // A new source drops what the ring held, whatever an earlier test left.
    crate::deck_play::Reader::new().sync(&RINGS[0]);
    let frames = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 20_000];
    assert!(RINGS[0].push(&frames));
}

/// Renders `packets` 1 ms packets; returns the last MAIN left sample.
fn run(mix: &mut Mix, packets: usize) -> i16 {
    let (mut main, mut headphones) = ([PcmFrame::default(); 48], [PcmFrame::default(); 48]);
    for _ in 0..packets {
        mix.fill(&mut main, &mut headphones, 48_000, [false, false]);
    }
    main[47].left
}

fn deck(mix: &mut Mix) -> DeckState {
    *mix.engine().deck(DeckId::One)
}

fn near(value: u32, expected: u32, slack: u32) -> bool {
    value.abs_diff(expected) <= slack
}

#[test]
fn scratch_messages_with_no_track_loaded_are_not_errors() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut engine = Engine::new();
    let message = |control, value| ControlEvent {
        deck: Some(DeckId::Two),
        control,
        value,
    };
    engine.control(&message(
        SemanticControl::JogTouch,
        ControlValue::Pressed(true),
    ));
    for _ in 0..8 {
        engine.control(&message(
            SemanticControl::JogScratch,
            ControlValue::Relative(1),
        ));
    }
    engine.control(&message(
        SemanticControl::JogTouch,
        ControlValue::Pressed(false),
    ));
    assert_eq!(engine.playing(), [false; 2]);
    assert_eq!(engine.take_scratch(1), None);
}

// One test: the rings, commands and mailboxes are process-wide statics.
#[test]
fn the_deck_engine_owns_transport() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();

    // Play on an empty deck is refused.
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 2);
    assert_eq!(mix.engine().playing(), [false, false]);

    // A load commits once its producer has published it.
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 3,
            bpm_x100: 12_800,
            track_id: [7; 16],
        },
    );
    run(&mut mix, 3); // at least one render block, where loads commit
    assert_eq!(deck(&mut mix).base_bpm_x100, 12_800);
    assert!(mix.engine().load_allowed(DeckId::One));

    // Play: audible, the position follows the source, and Load is refused.
    press(&mut mix, SemanticControl::Play, true);
    assert_eq!(run(&mut mix, 100), 2_500);
    assert!(
        near(deck(&mut mix).position_ms, 100, 3),
        "{:?}",
        deck(&mut mix)
    );
    assert!(!mix.engine().load_allowed(DeckId::One));

    // CUE while playing returns to the cue (0) and pauses. Until the seek's
    // epoch arrives, the stale position is not reported.
    press(&mut mix, SemanticControl::Cue, true);
    press(&mut mix, SemanticControl::Cue, false);
    assert_eq!(take_seek(), Some(0));
    assert_eq!(mix.engine().playing(), [false, false]);
    run(&mut mix, 5);
    assert_eq!(deck(&mut mix).position_ms, 0);
    serve(0);
    acknowledge_seek(&mut mix);
    assert_eq!(run(&mut mix, 5), 0);
    assert_eq!(deck(&mut mix).position_ms, 0);

    // Stopped at the cue, CUE previews while held and returns on release.
    press(&mut mix, SemanticControl::Cue, true);
    assert_eq!(mix.engine().playing(), [true, false]);
    assert_eq!(run(&mut mix, 50), 2_500);
    press(&mut mix, SemanticControl::Cue, false);
    assert_eq!(mix.engine().playing(), [false, false]);
    assert_eq!(take_seek(), Some(0));
    serve(0);
    acknowledge_seek(&mut mix);
    run(&mut mix, 2);

    // Play, then pause away from the cue: CUE stores a new cue point there
    // without moving.
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 200);
    press(&mut mix, SemanticControl::Play, true);
    let paused = deck(&mut mix).position_ms;
    assert!(near(paused, 200, 5), "{paused}");
    press(&mut mix, SemanticControl::Cue, true);
    press(&mut mix, SemanticControl::Cue, false);
    assert_eq!(deck(&mut mix).cue_point_ms, paused);
    assert_eq!(take_seek(), None);

    // The jog scrubs while paused (a seek) and bends while playing.
    mix.control(&event(SemanticControl::JogBend, ControlValue::Relative(10)));
    let target = take_seek().expect("scrub seek");
    assert!(target > paused);
    serve(target);
    acknowledge_seek(&mut mix);
    run(&mut mix, 2);
    assert!(near(deck(&mut mix).position_ms, target, 2));
    press(&mut mix, SemanticControl::Play, true);
    mix.control(&event(SemanticControl::JogBend, ControlValue::Relative(5)));
    assert_eq!(mix.engine().transport().1[0], 1_000);
    run(&mut mix, 250);
    assert_eq!(mix.engine().transport().1[0], 0);

    // The Tempo fader at its top end is +10 % through the engine.
    mix.control(&event(
        SemanticControl::Tempo,
        ControlValue::Absolute {
            value: 0,
            max: 16_383,
        },
    ));
    assert_eq!(mix.engine().transport().1[0], 1_000);
    let before = deck(&mut mix).position_ms;
    run(&mut mix, 100);
    assert!(near(deck(&mut mix).position_ms - before, 110, 3));

    // A Hot Cue pad stores the current position in the local bank, and the
    // next press jumps back there.
    let pad = |pressed| {
        event(
            SemanticControl::PadAction,
            ControlValue::PadAction(PadAction {
                pad: 0,
                mode: PadMode::HotCue,
                shifted: false,
                pressed,
            }),
        )
    };
    mix.control(&pad(true));
    mix.control(&pad(false));
    let stored = deck(&mut mix).position_ms;
    run(&mut mix, 50);
    mix.control(&pad(true));
    mix.control(&pad(false));
    assert_eq!(take_seek(), Some(stored));
    serve(stored);
    acknowledge_seek(&mut mix);
    run(&mut mix, 2);
    assert!(near(deck(&mut mix).position_ms, stored, 3));

    // The end of the track stops the deck at its last position.
    RINGS[0].end();
    run(&mut mix, 1_000);
    assert_eq!(mix.engine().playing(), [false, false]);
    assert!(!deck(&mut mix).playing);

    // The display status carries the position and flags.
    let mut status = [0u32; 4];
    // SAFETY: four writable slots.
    unsafe { ruzina_legacy_engine_status(status.as_mut_ptr()) };
    assert_eq!(status[0], deck(&mut mix).position_ms);
    assert_eq!(status[1], 1);

    // A failed load unloads the deck: Play is refused again.
    post_load(
        &mut mix,
        LoadFixture {
            ready: false,
            index: 4,
            bpm_x100: 0,
            track_id: [8; 16],
        },
    );
    run(&mut mix, 3); // at least one render block, where loads commit
    press(&mut mix, SemanticControl::Play, true);
    assert_eq!(mix.engine().playing(), [false, false]);
    assert_eq!(mix.engine().refused_loads(), 1);
}

#[derive(Clone, Copy)]
struct LoadFixture {
    ready: bool,
    index: u32,
    bpm_x100: u32,
    track_id: [u8; 16],
}

#[test]
fn peer_source_changes_preserve_playing_pcm_at_partial_boundaries() {
    use crate::deck_transport::{SeekOutcome, SeekResult};
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let case = |active: usize, rate, offset: usize, action: u8| {
        let mut mix = Mix::new();
        let mut session = MediaSession::new();
        let ConnectResult::Accepted(lease) = session.on_connect(MediaSourceId::new(7).unwrap())
        else {
            panic!()
        };
        crate::media_signal::activate(lease);
        mix.engine().leases[0] = Some(lease);
        for (i, deck) in DECKS.into_iter().enumerate() {
            attach_ring(i);
            LOAD_REQUESTS[i].take();
            LOAD_RESULTS[i].take();
            SEEK_REQUESTS[i].take();
            SEEK_RESULTS[i].take();
            RINGS[i].restart_at(rate, 0);
            let frames: std::vec::Vec<_> = (0..12_000)
                .map(|n| PcmFrame {
                    left: (n % 5000) as i16,
                    right: (n % 3000) as i16,
                })
                .collect();
            assert!(RINGS[i].push(&frames));
            assert!(mix.engine().request_load(deck, i as u32));
            let request = LOAD_REQUESTS[i].take().unwrap();
            GATES[i].begin_replacement(request.permit).unwrap();
            LOAD_RESULTS[i]
                .put(LoadResult {
                    source_cues: NO_CUES,
                    persisted_cues: None,
                    persisted_memory: None,
                    unread: 0,
                    serial: 0,
                    request,
                    ready: true,
                    track_id: [i as u8 + 1; 16],
                    bpm_x100: 12000,
                })
                .unwrap();
            mix.tick();
        }
        for (control, value) in [
            (SemanticControl::Tempo, 0),
            (SemanticControl::EqLow, 11000),
            (SemanticControl::Filter, 10000),
        ] {
            mix.control(&ControlEvent {
                deck: Some(DECKS[active]),
                control,
                value: ControlValue::Absolute { value, max: 16383 },
            });
        }
        mix.control(&ControlEvent {
            deck: Some(DECKS[active]),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        let (mut warm, mut hp) = (
            std::vec![PcmFrame::default();256+offset],
            std::vec![PcmFrame::default();256+offset],
        );
        mix.fill(&mut warm, &mut hp, 48000, [false; 2]);
        let peer = 1 - active;
        if (1..=4).contains(&action) {
            mix.engine().apply(DeckEffects::one(DeckEffect::Seek {
                deck: DECKS[peer],
                position_ms: 100,
            }));
            let request = SEEK_REQUESTS[peer].take().unwrap();
            if action > 1 {
                SEEK_RESULTS[peer]
                    .put(SeekResult {
                        request,
                        outcome: match action {
                            2 => SeekOutcome::Ready,
                            3 => SeekOutcome::Failed,
                            _ => SeekOutcome::Cancelled,
                        },
                        epoch: RINGS[peer].epoch(),
                        position_ms: 100,
                    })
                    .unwrap();
            }
        } else if action >= 5 {
            assert!(mix.engine().request_load(DECKS[peer], 9));
            let request = LOAD_REQUESTS[peer].take().unwrap();
            GATES[peer].begin_replacement(request.permit).unwrap();
            LOAD_RESULTS[peer]
                .put(LoadResult {
                    source_cues: NO_CUES,
                    persisted_cues: None,
                    persisted_memory: None,
                    unread: 0,
                    serial: 0,
                    request,
                    ready: action == 5,
                    track_id: [9; 16],
                    bpm_x100: 12000,
                })
                .unwrap();
        }
        let (mut main, mut headphones) = ([PcmFrame::default(); 384], [PcmFrame::default(); 384]);
        mix.fill(&mut main, &mut headphones, 48000, [false; 2]);
        (main, headphones)
    };
    for active in 0..2 {
        for rate in [44100, 48000] {
            for offset in [1, 48, 127] {
                let reference = case(active, rate, offset, 0);
                for action in 1..=6 {
                    assert_eq!(
                        reference,
                        case(active, rate, offset, action),
                        "active={active} rate={rate} offset={offset} action={action}"
                    );
                }
            }
        }
    }
}

#[cfg(feature = "idf-uac-profile")]
#[test]
fn profiled_render_matches_unarmed_pcm_across_blocks_and_partial_blocks() {
    use crate::uac_profile;
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let run_case = |profile: bool| {
        SEEK_REQUESTS[0].take();
        SEEK_RESULTS[0].take();
        let mut mix = Mix::new();
        serve(0);
        post_load(
            &mut mix,
            LoadFixture {
                ready: true,
                index: 3,
                bpm_x100: 12800,
                track_id: [7; 16],
            },
        );
        run(&mut mix, 3);
        press(&mut mix, SemanticControl::Play, true);
        let mut all = std::vec::Vec::new();
        let mut seen_blocks = 0;
        for _ in 0..12 {
            if profile {
                uac_profile::begin();
            }
            {
                let _fill = uac_profile::fill_scope();
                for _ in 0..6 {
                    let (mut main, mut hp) = ([PcmFrame::default(); 48], [PcmFrame::default(); 48]);
                    mix.fill(&mut main, &mut hp, 48000, [false, false]);
                    all.extend(main);
                    all.extend(hp);
                }
            }
            if profile {
                let mut stats = [0; 20];
                assert_eq!(unsafe { uac_profile::end(stats.as_mut_ptr(), 20) }, 20);
                assert_eq!(stats[1], 0);
                seen_blocks += stats[3];
            }
        }
        press(&mut mix, SemanticControl::Play, true);
        (all, seen_blocks)
    };
    let plain = run_case(false);
    let profiled = run_case(true);
    assert_eq!(plain.0, profiled.0);
    assert!(profiled.1 > 12);
}
fn post_load(mix: &mut Mix, fixture: LoadFixture) {
    post_load_with_cues(mix, fixture, NO_CUES, None);
}

fn post_load_with_cues(
    mix: &mut Mix,
    fixture: LoadFixture,
    source_cues: HotCueBank,
    persisted_cues: Option<HotCueBank>,
) {
    post_load_with_memory(mix, fixture, source_cues, persisted_cues, None);
}

fn post_load_with_memory(
    mix: &mut Mix,
    fixture: LoadFixture,
    source_cues: HotCueBank,
    persisted_cues: Option<HotCueBank>,
    persisted_memory: Option<ruzina_hot_cues::memory::MemoryCueBank>,
) {
    post_load_read(
        mix,
        fixture,
        source_cues,
        persisted_cues,
        persisted_memory,
        0,
    );
}

/// A load whose flash read left `unread` kinds unknown.
fn post_load_read(
    mix: &mut Mix,
    fixture: LoadFixture,
    source_cues: HotCueBank,
    persisted_cues: Option<HotCueBank>,
    persisted_memory: Option<ruzina_hot_cues::memory::MemoryCueBank>,
    unread: u8,
) {
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    if mix.engine().leases[0].is_none() {
        let mut session = MediaSession::new();
        let ConnectResult::Accepted(lease) = session.on_connect(MediaSourceId::new(7).unwrap())
        else {
            panic!()
        };
        crate::media_signal::activate(lease);
        mix.engine().leases[0] = Some(lease);
    }
    assert!(mix.engine().request_load(DeckId::One, fixture.index));
    let request = LOAD_REQUESTS[0].take().unwrap();
    GATES[0].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[0]
        .put(LoadResult {
            source_cues,
            persisted_cues,
            persisted_memory,
            unread,
            serial: fixture.index,
            request,
            ready: fixture.ready,
            bpm_x100: fixture.bpm_x100,
            track_id: fixture.track_id,
        })
        .unwrap();
}

#[test]
fn load_permit_protects_real_producer_and_rejects_late_results() {
    use crate::deck_play::{Event, Producer, tests::Memory};
    use crate::deck_transport::guarded_load;
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut session = MediaSession::new();
    let ConnectResult::Accepted(lease) = session.on_connect(MediaSourceId::new(9).unwrap()) else {
        panic!()
    };
    const WAV: &[u8] = include_bytes!(
        "../../../../../firmware-rust/crates/ruzina-audio-runtime/tests/fixtures/codecs/stereo.wav"
    );
    for (i, deck) in DECKS.into_iter().enumerate() {
        // Retire any completed previous test state; never interleave globals.
        LOAD_REQUESTS[i].take();
        LOAD_RESULTS[i].take();
        let mut engine = Engine::new();
        crate::media_signal::activate(lease);
        engine.leases[0] = Some(lease);
        attach_ring(i);
        let mut producer = Producer::new();
        let mut files = Memory::new(&[WAV]);
        assert!(engine.request_load(deck, 0));
        assert!(!engine.request_load(deck, 1));
        let first = LOAD_REQUESTS[i].take().unwrap();
        assert!(matches!(
            guarded_load(i, first, lease, &mut producer, &mut files, Some("0")),
            Some(Event::Ready { .. })
        ));
        LOAD_RESULTS[i]
            .put(LoadResult {
                source_cues: NO_CUES,
                persisted_cues: None,
                persisted_memory: None,
                unread: 0,
                serial: 0,
                request: first,
                ready: true,
                track_id: [1; 16],
                bpm_x100: 12000,
            })
            .unwrap();
        engine.transport();
        assert!(engine.loaded[i]);
        assert!(GATES[i].is_idle());
        assert!(engine.request_load(deck, 1));
        let canceled = LOAD_REQUESTS[i].take().unwrap();
        let epoch = RINGS[i].epoch();
        engine.control(&ControlEvent {
            deck: Some(deck),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        assert!(engine.playing[i]);
        assert_eq!(
            guarded_load(i, canceled, lease, &mut producer, &mut files, None),
            None
        );
        assert_eq!(RINGS[i].epoch(), epoch); // producer did not destroy the old source
        LOAD_RESULTS[i]
            .put(LoadResult {
                source_cues: NO_CUES,
                persisted_cues: None,
                persisted_memory: None,
                unread: 0,
                serial: 0,
                request: canceled,
                ready: false,
                track_id: [2; 16],
                bpm_x100: 0,
            })
            .unwrap();
        engine.transport();
        assert!(engine.loaded[i]);
        assert!(engine.playing[i]);
        engine.control(&ControlEvent {
            deck: Some(deck),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        assert!(engine.request_load(deck, 1));
        let replacing = LOAD_REQUESTS[i].take().unwrap();
        GATES[i].begin_replacement(replacing.permit).unwrap();
        engine.control(&ControlEvent {
            deck: Some(deck),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        assert!(!engine.playing[i]);
        LOAD_RESULTS[i]
            .put(LoadResult {
                source_cues: NO_CUES,
                persisted_cues: None,
                persisted_memory: None,
                unread: 0,
                serial: 0,
                request: replacing,
                ready: false,
                track_id: [2; 16],
                bpm_x100: 0,
            })
            .unwrap();
        engine.transport();
        assert!(!engine.loaded[i]);
        assert!(GATES[i].is_idle());
        assert!(engine.request_load(deck, 0));
        let last = LOAD_REQUESTS[i].take().unwrap();
        GATES[i].finish(last.permit);
    }
}

fn take_seek() -> Option<u32> {
    // Inspect the engine's outbound request, keeping it for the simulated producer.
    let request = SEEK_REQUESTS[0].take()?;
    SEEK_REQUESTS[0].put(request).unwrap();
    Some(request.target_ms)
}
fn acknowledge_seek(mix: &mut Mix) {
    use crate::deck_transport::{SEEK_RESULTS, SeekResult};
    let request = SEEK_REQUESTS[0].take().unwrap();
    SEEK_RESULTS[0]
        .put(SeekResult {
            request,
            outcome: SeekOutcome::Ready,
            epoch: RINGS[0].epoch(),
            position_ms: request.target_ms,
        })
        .unwrap();
    mix.tick();
}

#[test]
fn seek_receipts_finish_eof_failure_and_ignore_superseded_work() {
    use crate::deck_play::{Producer, tests::Memory};
    use crate::deck_transport::{SEEK_RESULTS, execute_seek, guarded_load};
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut session = MediaSession::new();
    let ConnectResult::Accepted(lease) = session.on_connect(MediaSourceId::new(10).unwrap()) else {
        panic!()
    };
    const WAV: &[u8] = include_bytes!(
        "../../../../../firmware-rust/crates/ruzina-audio-runtime/tests/fixtures/codecs/stereo.wav"
    );
    for (i, deck) in DECKS.into_iter().enumerate() {
        LOAD_REQUESTS[i].take();
        LOAD_RESULTS[i].take();
        SEEK_REQUESTS[i].take();
        SEEK_RESULTS[i].take();
        let mut engine = Engine::new();
        crate::media_signal::activate(lease);
        engine.leases[0] = Some(lease);
        attach_ring(i);
        let mut producer = Producer::new();
        let mut files = Memory::new(&[WAV]);
        assert!(engine.request_load(deck, 0));
        let source = LOAD_REQUESTS[i].take().unwrap();
        guarded_load(i, source, lease, &mut producer, &mut files, Some("0")).unwrap();
        LOAD_RESULTS[i]
            .put(LoadResult {
                source_cues: NO_CUES,
                persisted_cues: None,
                persisted_memory: None,
                unread: 0,
                serial: 0,
                request: source,
                ready: true,
                track_id: [3; 16],
                bpm_x100: 12000,
            })
            .unwrap();
        engine.transport();
        for (target, outcome, actual) in [
            (100, SeekOutcome::Ready, 100),
            (250, SeekOutcome::Eof, 250),
            (999, SeekOutcome::Eof, 250),
            (0, SeekOutcome::Ready, 0),
        ] {
            engine.apply(DeckEffects::one(DeckEffect::Seek {
                deck,
                position_ms: target,
            }));
            let request = SEEK_REQUESTS[i].take().unwrap();
            let result = execute_seek(i, request, Some(source), &mut producer, &mut files);
            assert_eq!(result.outcome, outcome);
            assert_eq!(result.position_ms, actual);
            // Producer can finish before the next control tick. No render needed.
            SEEK_RESULTS[i].put(result).unwrap();
            engine.transport();
            assert!(engine.seeking[i].is_none());
            assert_eq!(engine.deck.deck(deck).position_ms, actual);
            if outcome == SeekOutcome::Eof {
                assert!(!engine.playing[i]);
            }
        }
        engine.apply(DeckEffects::one(DeckEffect::Seek {
            deck,
            position_ms: 50,
        }));
        let old = SEEK_REQUESTS[i].take().unwrap();
        engine.apply(DeckEffects::one(DeckEffect::Seek {
            deck,
            position_ms: 125,
        }));
        let new = SEEK_REQUESTS[i].take().unwrap();
        SEEK_RESULTS[i]
            .put(execute_seek(
                i,
                old,
                Some(source),
                &mut producer,
                &mut files,
            ))
            .unwrap();
        engine.transport();
        assert_eq!(engine.seeking[i], Some(new));
        SEEK_RESULTS[i]
            .put(execute_seek(i, new, None, &mut producer, &mut files))
            .unwrap();
        engine.transport();
        assert!(engine.seeking[i].is_none());
        assert!(!engine.playing[i]);
        engine.apply(DeckEffects::one(DeckEffect::Seek {
            deck,
            position_ms: 0,
        }));
        let request = SEEK_REQUESTS[i].take().unwrap();
        files.fail_reads_after = Some(0);
        let failed = execute_seek(i, request, Some(source), &mut producer, &mut files);
        assert_eq!(failed.outcome, SeekOutcome::Failed);
        SEEK_RESULTS[i].put(failed).unwrap();
        engine.transport();
        assert!(engine.seeking[i].is_none());
        assert!(!engine.playing[i]);
        engine.control(&ControlEvent {
            deck: Some(deck),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        assert!(
            !engine.playing[i],
            "faulted source must not accept silent PLAY"
        );
        assert!(engine.load_allowed(deck));
    }
}

#[test]
fn media_revocation_discards_cached_audio_and_late_receipts() {
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 0,
            bpm_x100: 12000,
            track_id: [5; 16],
        },
    );
    serve(0);
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    assert_ne!(run(&mut mix, 5), 0); // block has unconsumed cached output
    let old = mix.engine().source[0].unwrap();
    mix.engine().apply(DeckEffects::one(DeckEffect::Seek {
        deck: DeckId::One,
        position_ms: 100,
    }));
    let seek = SEEK_REQUESTS[0].take().unwrap();
    crate::media_signal::revoke();
    assert_eq!(run(&mut mix, 1), 0);
    assert_eq!(mix.engine().playing(), [false, false]);
    assert!(mix.engine().source[0].is_none());
    LOAD_RESULTS[0]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: None,
            persisted_memory: None,
            unread: 0,
            serial: 0,
            request: old,
            ready: true,
            track_id: [5; 16],
            bpm_x100: 12000,
        })
        .unwrap();
    crate::deck_transport::SEEK_RESULTS[0]
        .put(crate::deck_transport::SeekResult {
            request: seek,
            outcome: SeekOutcome::Ready,
            epoch: RINGS[0].epoch(),
            position_ms: 100,
        })
        .unwrap();
    mix.tick();
    assert!(!mix.engine().loaded[0]);
    assert!(!mix.engine().request_load(DeckId::One, 0));
    assert_eq!(ruzina_legacy_engine_track(1), -1);
    crate::media_signal::reset();
}

#[test]
fn a_stick_gone_stops_only_the_deck_reading_it() {
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    crate::media_signal::reset();
    let lease = |id| {
        let ConnectResult::Accepted(lease) =
            MediaSession::new().on_connect(MediaSourceId::new(id).unwrap())
        else {
            panic!()
        };
        lease
    };
    let usb = [lease(0x5344_0001), lease(0x5344_0002)];
    for (source, lease) in usb.into_iter().enumerate() {
        crate::media_signal::activate_source(source, lease);
        MEDIA[source].take();
        MEDIA[source].put(lease).unwrap();
    }
    let mut engine = Engine::new();
    // Deck 1 plays track 3 of USB 1, deck 2 track 4 of USB 2.
    for (i, deck) in DECKS.into_iter().enumerate() {
        attach_ring(i);
        LOAD_REQUESTS[i].take();
        LOAD_RESULTS[i].take();
        assert_eq!(engine.try_load_from(deck, i, 3 + i as u32), Ok(()));
        let request = LOAD_REQUESTS[i].take().unwrap();
        assert_eq!(
            (request.source, request.lease, request.index),
            (i, usb[i], 3 + i as u32)
        );
        GATES[i].begin_replacement(request.permit).unwrap();
        LOAD_RESULTS[i]
            .put(LoadResult {
                source_cues: NO_CUES,
                persisted_cues: None,
                persisted_memory: None,
                unread: 0,
                serial: 0,
                request,
                ready: true,
                track_id: [i as u8 + 1; 16],
                bpm_x100: 12000,
            })
            .unwrap();
        engine.transport();
        assert!(engine.loaded[i]);
        engine.control(&ControlEvent {
            deck: Some(deck),
            control: SemanticControl::Play,
            value: ControlValue::Pressed(true),
        });
        assert!(engine.playing[i]);
    }

    // USB 2 pulled out: deck 2 stops and empties, deck 1 plays on, nothing is muted.
    // Deck 1 stays published as playing, so no flash write starts under it.
    crate::media_signal::playback([true, true], [0, 0]);
    crate::media_signal::revoke_source(1);
    assert_eq!(crate::media_signal::playing(), [true, true]);
    engine.transport();
    assert_eq!(
        (engine.loaded, engine.playing),
        ([true, false], [true, false])
    );
    assert!(engine.source[1].is_none() && engine.source[0].is_some());
    assert!(!crate::media_signal::muted());
    let refused = engine.refused_loads();
    assert_eq!(
        engine.try_load_from(DeckId::Two, 1, 0),
        Err(LoadRefused::NoMedia)
    );
    assert_eq!(engine.refused_loads(), refused + 1, "every refusal counts");
    // Deck 2 may still load from USB 1.
    assert_eq!(engine.try_load_from(DeckId::Two, 0, 5), Ok(()));
    let request = LOAD_REQUESTS[1].take().unwrap();
    assert_eq!(request.source, 0);
    GATES[1].finish(request.permit);

    // USB 1 too: deck 1 stops, and with no stick left the decks are muted.
    crate::media_signal::revoke_source(0);
    assert_eq!(crate::media_signal::playing(), [false, false]);
    engine.transport();
    assert_eq!(engine.loaded, [false, false]);
    assert!(crate::media_signal::muted());
    crate::media_signal::reset();
}

/// A fresh lease for stick slot `id`.
fn fresh_lease(id: u32) -> ruzina_media_session::MediaLease {
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let ConnectResult::Accepted(lease) =
        MediaSession::new().on_connect(MediaSourceId::new(id).unwrap())
    else {
        panic!()
    };
    lease
}

/// Both sticks in, and deck 1 playing track 3 of stick `from`.
fn deck_1_plays_from(from: usize) -> (Engine, [ruzina_media_session::MediaLease; 2]) {
    crate::media_signal::reset();
    let usb = [fresh_lease(0x5344_0011), fresh_lease(0x5344_0012)];
    for (source, lease) in usb.into_iter().enumerate() {
        crate::media_signal::activate_source(source, lease);
        MEDIA[source].take();
        MEDIA[source].put(lease).unwrap();
    }
    let mut engine = Engine::new();
    attach_ring(0);
    LOAD_REQUESTS[0].take();
    LOAD_RESULTS[0].take();
    assert_eq!(engine.try_load_from(DeckId::One, from, 3), Ok(()));
    let request = LOAD_REQUESTS[0].take().unwrap();
    GATES[0].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[0]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: None,
            persisted_memory: None,
            unread: 0,
            serial: 0,
            request,
            ready: true,
            track_id: [3; 16],
            bpm_x100: 12000,
        })
        .unwrap();
    engine.transport();
    engine.deck.set_load_lock(false);
    engine.control(&ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::Play,
        value: ControlValue::Pressed(true),
    });
    assert!(engine.loaded[0] && engine.playing[0]);
    (engine, usb)
}

#[test]
fn a_stick_pulled_during_a_load_from_it_leaves_the_track_from_the_other_stick_playing() {
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    for (from, to) in [(0, 1), (1, 0)] {
        // The load is still reserved: the producer has not closed the playing track.
        let (mut engine, _) = deck_1_plays_from(from);
        let playing = engine.source[0];
        assert_eq!(engine.try_load_from(DeckId::One, to, 7), Ok(()));
        let request = LOAD_REQUESTS[0].take().unwrap();
        crate::media_signal::revoke_source(to);
        engine.transport();
        assert_eq!((engine.playing[0], engine.source[0]), (true, playing));
        assert!(engine.pending_load[0].is_none() && GATES[0].is_idle());
        // The producer's claim now fails, so it keeps the old track open.
        assert!(GATES[0].begin_replacement(request.permit).is_err());
        // The next load of that deck goes through.
        assert_eq!(engine.try_load_from(DeckId::One, from, 8), Ok(()));
        GATES[0].finish(LOAD_REQUESTS[0].take().unwrap().permit);

        // The producer had begun the replacement: the old track is closed, the deck empties.
        let (mut engine, _) = deck_1_plays_from(from);
        assert_eq!(engine.try_load_from(DeckId::One, to, 7), Ok(()));
        let request = LOAD_REQUESTS[0].take().unwrap();
        GATES[0].begin_replacement(request.permit).unwrap();
        crate::media_signal::revoke_source(to);
        engine.transport();
        assert!(!engine.playing[0] && !engine.loaded[0] && engine.source[0].is_none());
        assert!(GATES[0].is_idle());
    }
    crate::media_signal::reset();
}

#[test]
fn a_new_session_seen_before_the_old_one_ended_frees_the_deck_for_the_next_load() {
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let (mut engine, usb) = deck_1_plays_from(0);
    let playing = engine.source[0];
    // A load from USB 2; before the engine runs again, USB 2 goes and another stick
    // takes its place.
    assert_eq!(engine.try_load_from(DeckId::One, 1, 7), Ok(()));
    let request = LOAD_REQUESTS[0].take().unwrap();
    assert_eq!(request.lease, usb[1]);
    crate::media_signal::revoke_source(1);
    let again = fresh_lease(0x5344_0013);
    assert_ne!(again, usb[1]);
    crate::media_signal::activate_source(1, again);
    MEDIA[1].put(again).unwrap();
    // The old load's failure arrives too, late.
    LOAD_RESULTS[0]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: None,
            persisted_memory: None,
            unread: 0,
            serial: 0,
            request,
            ready: false,
            track_id: [0; 16],
            bpm_x100: 0,
        })
        .unwrap();
    engine.transport();
    assert_eq!((engine.playing[0], engine.source[0]), (true, playing));
    assert!(engine.pending_load[0].is_none() && GATES[0].is_idle());
    assert_eq!(engine.leases[1], Some(again));
    // The next load from the new session goes through.
    assert_eq!(engine.try_load_from(DeckId::One, 1, 7), Ok(()));
    let request = LOAD_REQUESTS[0].take().unwrap();
    assert_eq!(request.lease, again);
    GATES[0].finish(request.permit);
    crate::media_signal::reset();
}

#[cfg(feature = "soak-autoplay")]
#[test]
fn the_soak_dj_plays_deck_2_from_usb_2_while_its_catalog_is_in() {
    use crate::soak_autoplay::publish_catalog;
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    crate::media_signal::reset();
    let usb = [0x5344_0001, 0x5344_0002].map(|id| {
        let ConnectResult::Accepted(lease) =
            MediaSession::new().on_connect(MediaSourceId::new(id).unwrap())
        else {
            panic!()
        };
        lease
    });
    for (source, lease) in usb.into_iter().enumerate() {
        crate::media_signal::activate_source(source, lease);
    }
    publish_catalog(0, 10);
    publish_catalog(1, 6);
    // A new engine, given both sticks, at its first turn.
    let loads = |engine: &mut Engine| {
        for i in 0..2 {
            attach_ring(i);
            LOAD_REQUESTS[i].take();
            MEDIA[i].take();
            MEDIA[i].put(usb[i]).unwrap();
        }
        engine.transport();
        engine.autoplay();
        DECKS.map(|deck| {
            let request = LOAD_REQUESTS[index(deck)].take().unwrap();
            GATES[index(deck)].finish(request.permit);
            (request.source, request.index)
        })
    };
    // Deck 1 takes USB 1's first even track, deck 2 USB 2's first odd one.
    assert_eq!(loads(&mut Engine::new()), [(0, 0), (1, 1)]);
    // Without USB 2's catalog, both decks load from USB 1.
    publish_catalog(1, 0);
    assert_eq!(loads(&mut Engine::new()), [(0, 0), (0, 1)]);
    publish_catalog(0, 0);
    crate::media_signal::reset();
}

#[test]
fn controller_disconnect_releases_a_cue_preview_without_resuming_it() {
    let _lock = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 0,
            bpm_x100: 12000,
            track_id: [6; 16],
        },
    );
    mix.tick();
    press(&mut mix, SemanticControl::Cue, true);
    assert!(mix.engine().playing()[0]);
    mix.engine().connection(false);
    assert!(!mix.engine().playing()[0]);
    assert_eq!(SEEK_REQUESTS[0].take().unwrap().target_ms, 0);
    mix.engine().connection(true);
    assert!(!mix.engine().playing()[0]);
}

/// A seek while playing resumes only once the new epoch has buffered a
/// cushion: resuming on the seek's first block underran on the device. A
/// producer that never catches up holds the deck for at most a second.
#[test]
fn shift_and_the_jog_or_a_tap_on_the_overview_move_the_track() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 5,
            bpm_x100: 12_000,
            track_id: [5; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 10);
    let from = deck(&mut mix).position_ms;
    // Shift and the jog: 40 ms a tick, while it plays.
    mix.control(&event(
        SemanticControl::JogSearch,
        ControlValue::Relative(100),
    ));
    assert_eq!(take_seek(), Some(from + 4_000));
    assert!(deck(&mut mix).playing);
    acknowledge_seek(&mut mix);
    // A tap on the overview: straight there.
    assert_eq!(mix.engine().seek_to(DeckId::One, 50_000), Ok(()));
    assert_eq!(take_seek(), Some(50_000));
    acknowledge_seek(&mut mix);
    use ruzina_controller_core::{DeckExtAction, DeckExtActionValue};
    // Censor held across a seek ends with it and waits for a fresh press: the new
    // position has no history behind it to play backwards.
    let censor = |pressed| {
        event(
            SemanticControl::DeckExtAction,
            ControlValue::DeckExtAction(DeckExtActionValue {
                action: DeckExtAction::Censor,
                pressed,
            }),
        )
    };
    mix.control(&censor(true));
    assert!(deck(&mut mix).censor_active);
    assert_eq!(mix.engine().seek_to(DeckId::One, 20_000), Ok(()));
    assert!(!deck(&mut mix).censor_active, "the seek ends Censor");
    assert_eq!(take_seek(), Some(20_000));
    acknowledge_seek(&mut mix);
    assert_eq!(
        mix.engine().censor(),
        [false, false],
        "still held, not restarted"
    );
    mix.control(&censor(false));
    mix.control(&censor(true));
    assert_eq!(mix.engine().censor(), [true, false], "a fresh press");
}

#[test]
fn cue_after_the_track_ran_out_goes_back_to_the_start() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 5,
            bpm_x100: 12_000,
            track_id: [5; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    RINGS[0].end();
    run(&mut mix, 1_000);
    assert!(!deck(&mut mix).playing);
    assert!(deck(&mut mix).position_ms > 0);
    // CUE goes back to the cue point, not one beat back from the end.
    press(&mut mix, SemanticControl::Cue, true);
    press(&mut mix, SemanticControl::Cue, false);
    assert_eq!(take_seek(), Some(0));
    assert_eq!(deck(&mut mix).cue_point_ms, 0);
    acknowledge_seek(&mut mix);
}

#[test]
fn a_seek_resumes_playback_only_after_a_buffered_cushion() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 5,
            bpm_x100: 12_000,
            track_id: [5; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    let before = mix.stats()[1];
    // A jog scrub would pause; a Hot Cue jump keeps playing.
    let pad = |pressed| {
        event(
            SemanticControl::PadAction,
            ControlValue::PadAction(PadAction {
                pad: 1,
                mode: PadMode::HotCue,
                shifted: false,
                pressed,
            }),
        )
    };
    mix.control(&pad(true));
    mix.control(&pad(false));
    let stored = deck(&mut mix).position_ms;
    run(&mut mix, 50);
    mix.control(&pad(true));
    mix.control(&pad(false));
    assert_eq!(take_seek(), Some(stored));
    // The seek completes with only its first block in the ring.
    let first = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 256];
    RINGS[0].restart_at(48_000, stored * 48);
    assert!(RINGS[0].push(&first));
    acknowledge_seek(&mut mix);
    assert_eq!(mix.engine().playing(), [true, false]);
    run(&mut mix, 20);
    // Held: nothing rendered from the thin epoch, no underrun, no movement.
    assert_eq!(mix.stats()[1], before);
    assert_eq!(mix.stats()[3], 256);
    assert_eq!(deck(&mut mix).position_ms, stored);
    // The producer catches up: playback resumes from the target.
    let rest = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 8_000];
    assert!(RINGS[0].push(&rest));
    run(&mut mix, 50);
    assert!(near(deck(&mut mix).position_ms, stored + 50, 3));
    assert_eq!(mix.stats()[1], before);

    // A producer that never catches up holds the deck for at most a second.
    mix.control(&pad(true));
    mix.control(&pad(false));
    take_seek().expect("hot cue seek");
    RINGS[0].restart_at(48_000, stored * 48);
    assert!(RINGS[0].push(&first));
    acknowledge_seek(&mut mix);
    run(&mut mix, 900);
    assert_eq!(deck(&mut mix).position_ms, stored);
    run(&mut mix, 200);
    assert!(deck(&mut mix).position_ms > stored);
}

#[test]
fn a_play_right_after_a_load_waits_for_a_buffered_cushion() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    // The producer publishes Ready with only the new track's first block.
    RINGS[0].restart_at(48_000, 0);
    let first = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 256];
    assert!(RINGS[0].push(&first));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 6,
            bpm_x100: 12_000,
            track_id: [6; 16],
        },
    );
    run(&mut mix, 1); // the load commits in the first block
    // Play at once, as the soak DJ does: accepted, but held.
    press(&mut mix, SemanticControl::Play, true);
    assert_eq!(mix.engine().playing(), [true, false]);
    let before = mix.stats()[1];
    run(&mut mix, 20);
    assert_eq!(mix.stats()[1], before, "no underrun while held");
    assert_eq!(mix.stats()[3], 256, "nothing consumed while held");
    assert_eq!(deck(&mut mix).position_ms, 0);
    // The producer catches up: the track plays from its start.
    let rest = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 8_000];
    assert!(RINGS[0].push(&rest));
    run(&mut mix, 50);
    assert!(near(deck(&mut mix).position_ms, 50, 3));
    assert_eq!(mix.stats()[1], before);
}

#[test]
fn loop_in_and_out_keep_the_deck_inside_the_loop_until_exit() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    // About 1 s more source, so the exit can play on past the loop end.
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 7,
            bpm_x100: 12_000,
            track_id: [7; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    assert_eq!(mix.engine().loop_leds()[0], (false, false));
    press(&mut mix, SemanticControl::LoopIn, true);
    assert_eq!(
        mix.engine().loop_leds()[0],
        (true, false),
        "In marks the start"
    );
    let start = deck(&mut mix).position_ms;
    run(&mut mix, 150);
    press(&mut mix, SemanticControl::LoopOut, true);
    assert_eq!(mix.engine().loop_leds()[0], (true, true), "the loop runs");
    let end = deck(&mut mix).position_ms;
    assert!(end > start + 100, "{start}..{end}");
    // Several passes: the position stays in the loop, with no seek and no
    // underrun.
    let underruns = mix.stats()[1];
    for _ in 0..10 {
        run(&mut mix, 37);
        let at = deck(&mut mix).position_ms;
        assert!((start..end + 3).contains(&at), "{at} not in {start}..{end}");
    }
    assert_eq!(take_seek(), None);
    assert_eq!(mix.stats()[1], underruns);
    // Reloop/Exit leaves the loop: playback runs past its end.
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert_eq!(mix.engine().loop_leds()[0], (false, false));
    run(&mut mix, 300);
    assert!(deck(&mut mix).position_ms > end + 100);
    assert_eq!(mix.stats()[1], underruns);
}

#[test]
fn the_four_beat_button_starts_a_loop_and_exits_it() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    // 480 BPM: 4 beats are 500 ms, so the test source covers several passes.
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 8,
            bpm_x100: 48_000,
            track_id: [8; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    let start = deck(&mut mix).position_ms;
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    let region = deck(&mut mix).loop_state.active.expect("a 4-beat loop");
    assert_eq!(mix.engine().loop_leds()[0], (true, true));
    assert_eq!((region.start_ms, region.end_ms), (start, start + 500));
    let underruns = mix.stats()[1];
    for _ in 0..20 {
        run(&mut mix, 90);
        let at = deck(&mut mix).position_ms;
        assert!((start..start + 503).contains(&at), "{at} from {start}");
    }
    assert_eq!(take_seek(), None);
    // Pressed again it exits: the track plays on past the loop end.
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    assert_eq!(deck(&mut mix).loop_state.active, None);
    assert_eq!(mix.engine().loop_leds()[0], (false, false));
    run(&mut mix, 600);
    let past = deck(&mut mix).position_ms;
    assert!(past > start + 500, "{past} from {start}");
    // And once more it starts a new 4-beat loop where the deck is now.
    press(&mut mix, SemanticControl::ReloopExit, true);
    let again = deck(&mut mix).loop_state.active.expect("a new 4-beat loop");
    assert_eq!((again.start_ms, again.end_ms), (past, past + 500));
    assert_eq!(mix.stats()[1], underruns);
}

/// The engine's answer to a Web Remote load onto deck 1, with `before` acting on the mix
/// as the controller would between the page's request and the USB task's turn.
#[cfg(feature = "web-remote")]
fn web_load(mix: &mut Mix, index: u32, revision: u32, before: impl FnOnce(&mut Mix)) -> Option<u8> {
    use crate::web_remote::{WEB_LOAD, engine_answer};
    engine_answer(&WEB_LOAD[0], [index + 1, revision, 0], mix, before)
}

/// The engine's answer to a Web Remote seek on deck 1.
#[cfg(feature = "web-remote")]
fn web_seek(mix: &mut Mix, position_ms: u32, generation: Option<u32>) -> Option<u8> {
    use crate::web_remote::{WEB_SEEK, engine_answer};
    let args = [
        position_ms,
        u32::from(generation.is_some()),
        generation.unwrap_or(0),
    ];
    engine_answer(&WEB_SEEK[0], args, mix, |_| {})
}

/// The producer's side of the load the engine asked for: ready, as `post_load` does.
#[cfg(feature = "web-remote")]
fn finish_load(mix: &mut Mix, track: u8) {
    let request = LOAD_REQUESTS[0].take().expect("a load asked for");
    GATES[0].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[0]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: None,
            persisted_memory: None,
            unread: 0,
            serial: 0,
            request,
            ready: true,
            bpm_x100: 12_000,
            track_id: [track; 16],
        })
        .unwrap();
    run(mix, 3);
}

#[cfg(feature = "web-remote")]
#[test]
fn the_web_remote_hears_what_the_engine_did_with_its_loads() {
    use crate::web_remote::{BUSY, CHANGED, DONE, LOCKED};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    LOAD_REQUESTS[0].take();
    LOAD_RESULTS[0].take();
    let mut mix = Mix::new();
    serve(0);
    let revision = crate::deck_view::library_revision(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 1,
            bpm_x100: 12_000,
            track_id: [1; 16],
        },
    );
    run(&mut mix, 3);
    // From a revision the deck's catalog no longer has: refused before the engine.
    assert_eq!(
        web_load(&mut mix, 2, revision.wrapping_add(1), |_| {}),
        Some(CHANGED)
    );
    assert!(LOAD_REQUESTS[0].take().is_none());
    // A Play on the controller between the page's request and the USB task's turn:
    // LOAD LOCK refuses, as it would the controller's LOAD.
    let play = |mix: &mut Mix| press(mix, SemanticControl::Play, true);
    assert_eq!(web_load(&mut mix, 2, revision, play), Some(LOCKED));
    assert!(LOAD_REQUESTS[0].take().is_none());
    run(&mut mix, 3);
    assert!(deck(&mut mix).playing);
    assert_eq!(
        web_load(&mut mix, 2, revision, |_| {}),
        Some(LOCKED),
        "playing"
    );
    // With LOAD LOCK off the engine lets a playing deck change track, so the page does.
    mix.engine().deck.set_load_lock(false);
    assert_eq!(web_load(&mut mix, 2, revision, |_| {}), Some(DONE));
    // A second load onto the same deck while the first is in flight.
    assert_eq!(web_load(&mut mix, 3, revision, |_| {}), Some(BUSY));
    finish_load(&mut mix, 2);
    assert_eq!(
        TRACK_INDEX[0].load(Ordering::Relaxed),
        2,
        "the first one's track"
    );
    mix.engine().deck.set_load_lock(true);
    empty_ring(0);
    empty_ring(1);
}

#[cfg(feature = "web-remote")]
#[test]
fn a_web_seek_lands_on_the_track_it_was_meant_for_or_says_why_not() {
    use crate::web_remote::{CHANGED, DONE, HELD, LOAD_GENERATIONS, NO_TRACK};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    LOAD_REQUESTS[0].take();
    LOAD_RESULTS[0].take();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    let mut mix = Mix::new();
    serve(0);
    assert_eq!(web_seek(&mut mix, 100, None), Some(NO_TRACK));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 9,
            bpm_x100: 48_000,
            track_id: [9; 16],
        },
    );
    run(&mut mix, 3);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    let first = mix.engine().load_generation(DeckId::One);
    // The status publishes the generation after the USB task's turn.
    assert_eq!(web_seek(&mut mix, 2_000, Some(first)), Some(DONE));
    assert_eq!(LOAD_GENERATIONS[0].load(Ordering::Relaxed), first);
    assert_eq!(take_seek(), Some(2_000));
    acknowledge_seek(&mut mix);
    // A seek meant for another track never moves this one.
    assert_eq!(
        web_seek(&mut mix, 3_000, Some(first.wrapping_add(1))),
        Some(CHANGED)
    );
    assert_eq!(take_seek(), None);
    // Inside a loop the deck holds its place.
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert!(deck(&mut mix).loop_state.active.is_some(), "a 4-beat loop");
    assert_eq!(web_seek(&mut mix, 3_000, Some(first)), Some(HELD));
    assert_eq!(take_seek(), None);
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 3);
    // Loading the same track again is a new generation: the old seek is refused.
    let revision = crate::deck_view::library_revision(0);
    assert_eq!(
        web_load(&mut mix, 9, revision, |_| {}),
        Some(crate::web_remote::DONE)
    );
    finish_load(&mut mix, 9);
    assert_ne!(mix.engine().load_generation(DeckId::One), first);
    assert_eq!(web_seek(&mut mix, 3_000, Some(first)), Some(CHANGED));
    assert_eq!(take_seek(), None);
    empty_ring(0);
    empty_ring(1);
}

#[cfg(feature = "web-remote")]
#[test]
fn the_web_loop_clear_does_not_bring_back_an_exited_loop() {
    use ruzina_controller_core::{DeckExtAction, DeckExtActionValue};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 9,
            bpm_x100: 48_000,
            track_id: [9; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert!(deck(&mut mix).loop_state.active.is_some(), "a 4-beat loop");
    run(&mut mix, 100);
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert_eq!(deck(&mut mix).loop_state.active, None, "exited, remembered");
    let clear = |pressed| ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::DeckExtAction,
        value: ControlValue::DeckExtAction(DeckExtActionValue {
            action: DeckExtAction::ReloopStop,
            pressed,
        }),
    };
    while crate::deck_view::WEB_EVENTS.pop().is_some() {}
    assert!(crate::deck_view::WEB_EVENTS.push(crate::deck_view::WebEvent::Control(clear(true))));
    assert!(crate::deck_view::WEB_EVENTS.push(crate::deck_view::WebEvent::Control(clear(false))));
    crate::web_remote::service(&mut mix);
    run(&mut mix, 20);
    assert_eq!(
        deck(&mut mix).loop_state.active,
        None,
        "the page's clear never resumes it"
    );
    // Inside a loop, the page's clear stops it, as Shift + 4 BEAT does.
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert!(deck(&mut mix).loop_state.active.is_some(), "the loop again");
    assert!(crate::deck_view::WEB_EVENTS.push(crate::deck_view::WebEvent::Control(clear(true))));
    assert!(crate::deck_view::WEB_EVENTS.push(crate::deck_view::WebEvent::Control(clear(false))));
    crate::web_remote::service(&mut mix);
    assert_eq!(deck(&mut mix).loop_state.active, None);
    empty_ring(0);
    empty_ring(1);
}

#[test]
fn shift_four_beat_brings_back_the_last_loop_then_stops_and_forgets_it() {
    use ruzina_controller_core::{DeckExtAction, DeckExtActionValue};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 9,
            bpm_x100: 48_000,
            track_id: [9; 16],
        },
    );
    run(&mut mix, 3);
    let shift_four_beat = |pressed| {
        event(
            SemanticControl::DeckExtAction,
            ControlValue::DeckExtAction(DeckExtActionValue {
                action: DeckExtAction::ReloopStop,
                pressed,
            }),
        )
    };
    // With nothing to bring back it changes nothing.
    mix.control(&shift_four_beat(true));
    mix.control(&shift_four_beat(false));
    assert_eq!(deck(&mut mix).loop_state.active, None);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    // A 4-beat loop, then exit: the deck remembers it.
    press(&mut mix, SemanticControl::ReloopExit, true);
    let region = deck(&mut mix).loop_state.active.expect("a 4-beat loop");
    run(&mut mix, 100);
    press(&mut mix, SemanticControl::ReloopExit, true);
    assert_eq!(deck(&mut mix).loop_state.active, None);
    run(&mut mix, 50);
    // Shift + 4 BEAT brings that same loop back, and the deck stays inside it.
    mix.control(&shift_four_beat(true));
    mix.control(&shift_four_beat(false));
    assert_eq!(deck(&mut mix).loop_state.active, Some(region));
    assert_eq!(mix.engine().loop_leds()[0], (true, true));
    for _ in 0..12 {
        run(&mut mix, 90);
        let at = deck(&mut mix).position_ms;
        assert!(
            (region.start_ms..region.end_ms + 3).contains(&at),
            "{at} outside {region:?}"
        );
    }
    assert_eq!(take_seek(), None);
    // With the loop running, it stops the loop and forgets it.
    mix.control(&shift_four_beat(true));
    assert_eq!(deck(&mut mix).loop_state.active, None);
    assert_eq!(deck(&mut mix).loop_state.last, None);
    assert_eq!(mix.engine().loop_leds()[0], (false, false));
    mix.control(&shift_four_beat(false));
    mix.control(&shift_four_beat(true));
    assert_eq!(deck(&mut mix).loop_state.active, None);
}

#[test]
fn the_jog_scratches_a_playing_and_a_paused_deck_and_release_plays_on() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 10,
            bpm_x100: 12_000,
            track_id: [10; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 300);
    let before = mix.stats()[1];
    // Touching the platter holds a playing deck, in silence.
    press(&mut mix, SemanticControl::JogTouch, true);
    assert_eq!(mix.engine().playing(), [true, false]);
    run(&mut mix, 10);
    assert_eq!(run(&mut mix, 3), 0);
    let held = deck(&mut mix).position_ms;
    assert_eq!(run(&mut mix, 50), 0);
    assert!(near(deck(&mut mix).position_ms, held, 2));
    // Backward: the position follows the platter, with audio and no underrun.
    let jog = |ticks| event(SemanticControl::JogScratch, ControlValue::Relative(ticks));
    let mut audible = 0;
    for _ in 0..40 {
        mix.control(&jog(-3));
        if run(&mut mix, 5) != 0 {
            audible += 1;
        }
    }
    assert!(audible > 20, "{audible}");
    let back = deck(&mut mix).position_ms;
    assert!(back + 100 < held, "{back} from {held}");
    assert_eq!(mix.stats()[1], before);
    // Release: the deck plays on from the head.
    press(&mut mix, SemanticControl::JogTouch, false);
    run(&mut mix, 100);
    let after = deck(&mut mix).position_ms;
    assert!(
        after > back + 50 && after < back + 200,
        "{after} from {back}"
    );
    assert_eq!(mix.stats()[1], before);
    // Paused, the platter still moves the audio, and release stays paused.
    press(&mut mix, SemanticControl::Play, true);
    assert_eq!(mix.engine().playing(), [false, false]);
    run(&mut mix, 5);
    press(&mut mix, SemanticControl::JogTouch, true);
    run(&mut mix, 3);
    let paused = deck(&mut mix).position_ms;
    for _ in 0..30 {
        mix.control(&jog(-3));
        run(&mut mix, 5);
    }
    let moved = deck(&mut mix).position_ms;
    assert!(moved + 50 < paused, "{moved} from {paused}");
    press(&mut mix, SemanticControl::JogTouch, false);
    run(&mut mix, 50);
    assert!(near(deck(&mut mix).position_ms, moved, 80));
    assert_eq!(mix.engine().playing(), [false, false]);
    assert_eq!(run(&mut mix, 3), 0);
}

/// The DDJ-SB3's VINYL button flips one deck's jog: with the Settings page, through the
/// saved setting, so that applying the settings keeps it; its lamp follows the mode.
#[test]
fn the_vinyl_button_flips_the_jog_and_its_lamp() {
    use ruzina_controller_core::{ControllerLedFrame, LedState, SemanticLedId as Led};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    crate::deck_settings::reset();
    let mut mix = Mix::new();
    mix.apply_settings();
    let mut leds = ControllerLedFrame::new();
    let mut vinyl = |mix: &Mix, deck| {
        mix.refresh_leds(&mut leds);
        leds.state(Led::VINYL, Some(deck)) == Some(LedState::On)
    };
    let toggle = |pressed| ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::DeckExtAction,
        value: ControlValue::DeckExtAction(DeckExtActionValue {
            action: DeckExtAction::JogToggle,
            pressed,
        }),
    };
    assert_eq!(deck(&mut mix).jog_mode, ruzina_deck::JogMode::Vinyl);
    assert!(vinyl(&mix, DeckId::One) && vinyl(&mix, DeckId::Two));

    mix.control(&toggle(true));
    mix.control(&toggle(false));
    assert_eq!(deck(&mut mix).jog_mode, ruzina_deck::JogMode::Cdj);
    assert!(!vinyl(&mix, DeckId::One) && vinyl(&mix, DeckId::Two));
    #[cfg(feature = "slint-ui")]
    {
        let saved = crate::deck_settings::current().jog_modes;
        assert_eq!(
            saved,
            [
                ruzina_settings::JogMode::Cdj,
                ruzina_settings::JogMode::Vinyl
            ]
        );
        // Applying the settings again keeps the flip.
        mix.apply_settings();
        assert_eq!(deck(&mut mix).jog_mode, ruzina_deck::JogMode::Cdj);
    }

    mix.control(&toggle(true));
    assert_eq!(deck(&mut mix).jog_mode, ruzina_deck::JogMode::Vinyl);
    assert!(vinyl(&mix, DeckId::One));
    crate::deck_settings::reset();
}

#[test]
fn the_settings_reach_the_engine_and_main() {
    use ruzina_settings::{CueMode, JogMode, MasterTrim};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    crate::deck_settings::reset();
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let more = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 30_000];
    assert!(RINGS[0].push(&more));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 10,
            bpm_x100: 12_000,
            track_id: [10; 16],
        },
    );
    mix.apply_settings();
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 300);
    let loud = run(&mut mix, 3);
    assert!(loud > 500, "{loud}");
    // Out of the box: LOAD LOCK keeps a playing deck's track; stereo headphones.
    assert!(!mix.engine().load_allowed(DeckId::One));
    assert!(!mix.headphone_gains().split_mono);
    crate::deck_settings::change(0, |s| {
        s.load_lock = false;
        s.jog_modes[0] = JogMode::Cdj;
        s.master_trim = MasterTrim::Minus6Db;
        s.cue_mode = CueMode::SplitMono;
    });
    mix.apply_settings();
    assert!(mix.engine().load_allowed(DeckId::One));
    assert!(mix.headphone_gains().split_mono);
    assert_eq!(deck(&mut mix).jog_mode, ruzina_deck::JogMode::Cdj);
    assert_eq!(
        mix.engine().deck(DeckId::Two).jog_mode,
        ruzina_deck::JogMode::Vinyl
    );
    // MAIN is 6 dB lower.
    run(&mut mix, 20);
    let quiet = run(&mut mix, 3);
    assert!(
        (i32::from(quiet) * 2 - i32::from(loud)).abs() < i32::from(loud) / 20,
        "{quiet} against {loud}"
    );
    // CDJ: touching the platter does not hold the playing deck.
    let before = deck(&mut mix).position_ms;
    press(&mut mix, SemanticControl::JogTouch, true);
    run(&mut mix, 100);
    assert!(deck(&mut mix).position_ms > before + 50);
    assert_ne!(run(&mut mix, 3), 0);
    press(&mut mix, SemanticControl::JogTouch, false);
    // Back to VINYL: the touch holds it again.
    crate::deck_settings::change(0, |s| s.jog_modes[0] = JogMode::Vinyl);
    mix.apply_settings();
    press(&mut mix, SemanticControl::JogTouch, true);
    run(&mut mix, 10);
    assert_eq!(run(&mut mix, 3), 0);
    press(&mut mix, SemanticControl::JogTouch, false);
    press(&mut mix, SemanticControl::Play, true);
    crate::deck_settings::reset();
}

#[test]
fn the_sampler_pads_call_the_tracks_memory_cues() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 10,
            bpm_x100: 12_000,
            track_id: [10; 16],
        },
    );
    run(&mut mix, 3);
    let sampler = |pad, shifted| {
        event(
            SemanticControl::PadAction,
            ControlValue::PadAction(PadAction {
                pad,
                mode: PadMode::Sampler,
                shifted,
                pressed: true,
            }),
        )
    };
    // No memory cues yet: the pads do nothing.
    mix.control(&sampler(0, false));
    assert_eq!(deck(&mut mix).position_ms, 0);
    assert_eq!(mix.engine().memory_masks(), [0, 0]);
    // A grid of another track's cues is not this track's.
    let memory: std::vec::Vec<(u32, Option<u32>)> = (0..10)
        .map(|n| (1_000 * (n + 1), (n == 1).then_some(2_500)))
        .collect();
    mix.engine().grids[0] = Some(Box::new(Grid {
        serial: 11,
        index: 11,
        beats: Box::new([]),
        memory: memory.clone().into(),
    }));
    mix.control(&sampler(0, false));
    assert_eq!(deck(&mut mix).position_ms, 0);
    mix.engine().grids[0] = Some(Box::new(Grid {
        serial: 10,
        index: 10,
        beats: Box::new([]),
        memory: memory.into(),
    }));
    assert_eq!(mix.engine().memory_masks(), [0xff, 0]);
    // Pad 1: the deck goes to the first memory point, and CUE now returns there.
    mix.control(&sampler(0, false));
    assert_eq!(take_seek(), Some(1_000));
    acknowledge_seek(&mut mix);
    let state = deck(&mut mix);
    assert_eq!((state.position_ms, state.cue_point_ms), (1_000, 1_000));
    // Pad 2: a memory loop runs.
    mix.control(&sampler(1, false));
    assert_eq!(take_seek(), Some(2_000));
    acknowledge_seek(&mut mix);
    assert!(deck(&mut mix).loop_state.active.is_some());
    // Shift and pad 2: memory cue 10, which leaves the loop.
    mix.control(&sampler(1, true));
    assert_eq!(take_seek(), Some(10_000));
    acknowledge_seek(&mut mix);
    assert!(deck(&mut mix).loop_state.active.is_none());
    assert_eq!(deck(&mut mix).cue_point_ms, 10_000);
    // Shift and pad 3 is memory cue 11, which the track does not have.
    mix.control(&sampler(2, true));
    assert_eq!(take_seek(), None);
    // The SAMPLER button lights SAMPLER; another pad mode takes it back.
    press(&mut mix, SemanticControl::PadModeSampler, true);
    assert_eq!(mix.engine().sampler_modes(), [true, false]);
    press(&mut mix, SemanticControl::PadModeHotCue, true);
    assert_eq!(mix.engine().sampler_modes(), [false, false]);
}

#[test]
fn the_memory_list_stores_deletes_and_resets_the_tracks_own_memory_cues() {
    use crate::deck_transport::CueSave;
    use ruzina_hot_cues::memory::{MemoryCue, MemoryCueBank};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    let id = MediaTrackId([12; 16]);
    let fixture = || LoadFixture {
        ready: true,
        index: 12,
        bpm_x100: 12_000,
        track_id: [12; 16],
    };
    let starts = |mix: &mut Mix| -> std::vec::Vec<(u32, Option<u32>)> {
        (0..16)
            .map_while(|n| mix.engine().memory_cue(0, n))
            .collect()
    };
    let memory_saves = |mix: &mut Mix| -> std::vec::Vec<CueSave> {
        mix.engine()
            .hot_cue_saves
            .iter()
            .flatten()
            .copied()
            .filter(|save| !matches!(save, CueSave::Hot(_)))
            .collect()
    };
    // No track: nothing to store.
    assert!(!store(&mut mix, DeckId::One));
    post_load(&mut mix, fixture());
    run(&mut mix, 3);
    let export = [(1_000, None), (3_000, Some(4_000))];
    mix.engine().grids[0] = Some(Box::new(Grid {
        serial: 12,
        index: 12,
        beats: Box::new([]),
        memory: export.into(),
    }));
    let list = {
        mix.engine().publish_memory_lists();
        crate::deck_view::take_memory(0)
    }
    .expect("published at the load");
    assert_eq!((list.serial, list.own), (12, None));
    assert_eq!(starts(&mut mix), export);
    assert!(!reset(&mut mix, DeckId::One), "nothing of its own yet");

    // STORE: where CUE returns to joins the export's cues, in time order.
    assert_eq!(mix.engine().seek_to(DeckId::One, 7_000), Ok(()));
    assert_eq!(take_seek(), Some(7_000));
    acknowledge_seek(&mut mix);
    press(&mut mix, SemanticControl::Cue, true);
    press(&mut mix, SemanticControl::Cue, false);
    assert_eq!(deck(&mut mix).cue_point_ms, 7_000);
    assert!(store(&mut mix, DeckId::One));
    assert_eq!(
        starts(&mut mix),
        [(1_000, None), (3_000, Some(4_000)), (7_000, None)]
    );
    assert_eq!(deck(&mut mix).position_ms, 7_000, "the deck does not move");
    let list = {
        mix.engine().publish_memory_lists();
        crate::deck_view::take_memory(0)
    }
    .expect("published");
    assert_eq!(list.own.map(|bank| bank.cues().len()), Some(3));
    // A running loop is stored whole.
    mix.engine().loop_ms[0] = Some((5_000, 5_500));
    assert!(store(&mut mix, DeckId::One));
    mix.engine().loop_ms[0] = None;
    assert_eq!(starts(&mut mix)[2], (5_000, Some(5_500)));

    // DELETE: memory cue 1 goes; flash gets only the newest list.
    assert!(delete(&mut mix, DeckId::One, 0));
    assert!(!delete(&mut mix, DeckId::One, 9));
    assert_eq!(
        starts(&mut mix),
        [(3_000, Some(4_000)), (5_000, Some(5_500)), (7_000, None)]
    );
    assert_eq!(mix.engine().memory_masks(), [0b111, 0]);
    let saves = memory_saves(&mut mix);
    assert_eq!(saves.len(), 1);
    let CueSave::Memory(bank) = saves[0] else {
        panic!("{saves:?}")
    };
    assert_eq!((bank.track_id(), bank.cues().len()), (id, 3));
    // The pads call the track's own list.
    mix.engine().call_memory(DeckId::One, 2);
    assert_eq!(take_seek(), Some(7_000));
    acknowledge_seek(&mut mix);

    // RESET: the export's cues are back, and flash drops the track's own.
    assert!(reset(&mut mix, DeckId::One));
    assert_eq!(starts(&mut mix), export);
    assert_eq!(memory_saves(&mut mix), [CueSave::MemoryReset(id)]);
    assert_eq!(
        {
            mix.engine().publish_memory_lists();
            crate::deck_view::take_memory(0)
        }
        .map(|list| list.own),
        Some(None)
    );

    // A reload while the reset still waits for flash keeps the export's cues, not what
    // flash held before.
    let mut held = MemoryCueBank::empty(id);
    held.put(MemoryCue {
        start_ms: 500,
        end_ms: None,
    })
    .unwrap();
    post_load_with_memory(&mut mix, fixture(), NO_CUES, None, Some(held));
    run(&mut mix, 3);
    assert_eq!(starts(&mut mix), export);
    // Once flash took it, a reload reads the track's own list from flash.
    mix.engine().hot_cue_saves = [None; HOT_CUE_SAVES_QUEUED];
    post_load_with_memory(&mut mix, fixture(), NO_CUES, None, Some(held));
    run(&mut mix, 3);
    assert_eq!(starts(&mut mix), [(500, None)]);
    let list = {
        mix.engine().publish_memory_lists();
        crate::deck_view::take_memory(0)
    }
    .expect("published at the load");
    assert_eq!(list.own, Some(held));
    // Another track's list on flash is not this one's.
    let other = MemoryCueBank::empty(MediaTrackId([13; 16]));
    post_load_with_memory(&mut mix, fixture(), NO_CUES, None, Some(other));
    run(&mut mix, 3);
    assert_eq!(starts(&mut mix), export);

    // Sixteen of its own: STORE has no room for a seventeenth.
    let mut full = MemoryCueBank::empty(id);
    for n in 0..16 {
        full.put(MemoryCue {
            start_ms: 10_000 + n * 1_000,
            end_ms: None,
        })
        .unwrap();
    }
    post_load_with_memory(&mut mix, fixture(), NO_CUES, None, Some(full));
    run(&mut mix, 3);
    assert!(!store(&mut mix, DeckId::One));
    assert!(delete(&mut mix, DeckId::One, 15));
    assert!(store(&mut mix, DeckId::One));
    mix.engine().hot_cue_saves = [None; HOT_CUE_SAVES_QUEUED];
    {
        mix.engine().publish_memory_lists();
        crate::deck_view::take_memory(0)
    };
}

/// Gives the mix's render graph its effect memory.
fn attach_fx(mix: &mut Mix) {
    use ruzina_audio_runtime::fx::FX_TOTAL_STORAGE_SAMPLES;
    let storage = std::vec![0.0_f32; FX_TOTAL_STORAGE_SAMPLES].leak();
    crate::deck_resources::FX_STORAGE
        .store(storage.as_mut_ptr(), core::sync::atomic::Ordering::Release);
    mix.attach_fx();
}

fn system_press(mix: &mut Mix, control: SemanticControl) {
    for pressed in [true, false] {
        mix.control(&ControlEvent {
            deck: None,
            control,
            value: ControlValue::Pressed(pressed),
        });
    }
}

/// Deck 1 loaded and playing a source that `Tone::feed` keeps going.
fn playing_mix() -> Mix {
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    attach_fx(&mut mix);
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 11,
            bpm_x100: 24_000,
            track_id: [11; 16],
        },
    );
    run(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    mix
}

/// Packets until the deck has played what `serve` put in front of the tone.
const TONE_AFTER_PACKETS: usize = 450;

/// A 1 kHz tone, pushed as fast as a 48 kHz deck plays it.
struct Tone(u32);
impl Tone {
    fn feed(&mut self) {
        let frames: std::vec::Vec<PcmFrame> = (0..48)
            .map(|_| {
                let angle = self.0 as f32 * 2.0 * core::f32::consts::PI / 48.0;
                self.0 = (self.0 + 1) % 48;
                let value = (8_000.0 * angle.sin()) as i16;
                PcmFrame {
                    left: value,
                    right: value,
                }
            })
            .collect();
        assert!(RINGS[0].push(&frames));
    }

    /// Plays `packets` 1 ms packets; returns MAIN's left channel.
    fn play(&mut self, mix: &mut Mix, packets: usize) -> std::vec::Vec<i32> {
        let (mut main, mut headphones) = ([PcmFrame::default(); 48], [PcmFrame::default(); 48]);
        let mut out = std::vec::Vec::new();
        for _ in 0..packets {
            self.feed();
            mix.fill(&mut main, &mut headphones, 48_000, [false, false]);
            out.extend(main.iter().map(|frame| i32::from(frame.left)));
        }
        out
    }
}

fn largest_step(samples: &[i32]) -> i32 {
    samples
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .max()
        .unwrap_or(0)
}

fn peak(samples: &[i32]) -> i32 {
    samples.iter().map(|v| v.abs()).max().unwrap_or(0)
}

/// A clean 1 kHz tone steps by 13 % of its peak per sample; a click steps by far
/// more, whatever the effect does to the level.
fn assert_smooth(samples: &[i32], what: &str) {
    let (step, level) = (largest_step(samples), peak(samples));
    assert!(step * 10 < level * 3, "{what}: step {step} of peak {level}");
}

#[test]
fn beat_fx_echo_rings_on_after_the_deck_stops() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    let mut tone = Tone(0);
    tone.play(&mut mix, 200);
    // Without an effect, a paused deck is silent at once.
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 3);
    assert_eq!(peak(&tone_silent(&mut mix, 20)), 0);
    press(&mut mix, SemanticControl::Play, true);
    tone.play(&mut mix, 50);
    system_press(&mut mix, SemanticControl::BeatFxSelectNext);
    system_press(&mut mix, SemanticControl::BeatFxOn);
    assert!(mix.engine().deck.beat_fx().enabled);
    tone.play(&mut mix, 400);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 3);
    assert!(peak(&tone_silent(&mut mix, 200)) > 100, "the echo rings on");
    // Clear ends it.
    system_press(&mut mix, SemanticControl::BeatFxClear);
    assert!(!mix.engine().deck.beat_fx().enabled);
    run(&mut mix, 3);
    assert_eq!(peak(&tone_silent(&mut mix, 20)), 0);
}

/// Plays `packets` with no source frames added; returns MAIN's left channel.
fn tone_silent(mix: &mut Mix, packets: usize) -> std::vec::Vec<i32> {
    let (mut main, mut headphones) = ([PcmFrame::default(); 48], [PcmFrame::default(); 48]);
    let mut out = std::vec::Vec::new();
    for _ in 0..packets {
        mix.fill(&mut main, &mut headphones, 48_000, [false, false]);
        out.extend(main.iter().map(|frame| i32::from(frame.left)));
    }
    out
}

#[test]
fn pad_fx_reach_the_audio_while_held() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    let mut tone = Tone(0);
    tone.play(&mut mix, TONE_AFTER_PACKETS);
    let dry = peak(&tone.play(&mut mix, 100)[2_400..]);
    assert!(dry > 0);
    press(&mut mix, SemanticControl::PadModePadFx1, true);
    let pad = |pad, pressed| {
        event(
            SemanticControl::PadAction,
            ControlValue::PadAction(PadAction {
                pad,
                mode: PadMode::PadFx1,
                shifted: false,
                pressed,
            }),
        )
    };
    for number in 0..8 {
        mix.control(&pad(number, true));
        assert!(deck(&mut mix).active_pad_fx.is_some(), "pad {number}");
        let held = tone.play(&mut mix, 700);
        let level = peak(&held[held.len() - 2_400..]);
        mix.control(&pad(number, false));
        assert!(deck(&mut mix).active_pad_fx.is_none(), "pad {number}");
        let released = tone.play(&mut mix, 100);
        tone.play(&mut mix, 2_100);
        // Pads 0 to 3 have effects; the filter pads may lower or raise a 1 kHz
        // tone, and the echoes raise it once they repeat.
        if number < 4 {
            assert!(
                level.abs_diff(dry) > dry as u32 / 20,
                "pad {number}: {level}"
            );
        } else {
            assert_eq!(level, dry, "pad {number}");
        }
        assert_smooth(&held, "pad press");
        assert_smooth(&released, "pad release");
    }
}

#[test]
fn turning_each_beat_fx_on_and_off_does_not_click() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    let mut tone = Tone(0);
    tone.play(&mut mix, TONE_AFTER_PACKETS);
    let dry = peak(&tone.play(&mut mix, 100)[2_400..]);
    assert_smooth(&tone.play(&mut mix, 100), "plain");
    for (effect, changes_level) in [
        ("filter", true),
        ("echo", true),
        ("flanger", true),
        ("delay", true),
    ] {
        system_press(&mut mix, SemanticControl::BeatFxOn);
        let on = tone.play(&mut mix, 400);
        // Before the first repeat of the time effects, which arrives whole.
        assert_smooth(&on[..9_600], effect);
        // One beat at 240 BPM is 250 ms, so the time effects have repeated.
        let level = peak(&on[on.len() - 4_800..]);
        assert_eq!(
            level.abs_diff(dry) > dry as u32 / 20,
            changes_level,
            "{effect}: {level}"
        );
        system_press(&mut mix, SemanticControl::BeatFxOn);
        // The fade and the tail end inside one second.
        assert_smooth(&tone.play(&mut mix, 100), effect);
        tone.play(&mut mix, 2_000);
        system_press(&mut mix, SemanticControl::BeatFxSelectNext);
    }
}

#[test]
fn nothing_starts_a_deck_while_an_update_holds_the_transport() {
    use crate::deck_transport::{
        claim_transport, hold_for_update, release_update, reset_transport,
    };
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    reset_transport();
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 12,
            bpm_x100: 12_000,
            track_id: [12; 16],
        },
    );
    run(&mut mix, 3);

    // A control in hand keeps the update out until the engine's turn ends.
    assert!(claim_transport());
    assert!(!hold_for_update());
    run(&mut mix, 1);
    assert!(hold_for_update());

    // While the update holds it, no input starts the deck: PLAY, a CUE preview, a pad
    // or a load.
    press(&mut mix, SemanticControl::Play, true);
    press(&mut mix, SemanticControl::Cue, true);
    mix.control(&hot_cue_pad(0, true));
    run(&mut mix, 3);
    assert_eq!(mix.engine().playing(), [false, false]);
    press(&mut mix, SemanticControl::Cue, false);
    mix.control(&hot_cue_pad(0, false));
    assert_eq!(
        mix.engine().try_load(DeckId::Two, 3),
        Err(LoadRefused::Busy)
    );

    // An update that ends unfinished gives the decks back.
    release_update();
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 3);
    assert_eq!(mix.engine().playing(), [true, false]);
    assert!(!hold_for_update(), "a deck plays");
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 3);
}

/// What the flash owner does after each bank it saved.
fn save_done() {
    crate::deck_transport::hot_cue_save_done(crate::deck_transport::SaveOutcome::Saved);
}

/// What the flash owner does when its journal fails on a bank: it stops taking banks
/// for the session and reports this one unsaved.
fn save_failed() {
    crate::deck_transport::HOT_CUE_STORE_UP.store(false, core::sync::atomic::Ordering::Release);
    crate::deck_transport::hot_cue_save_done(crate::deck_transport::SaveOutcome::Failed);
}

/// What the flash owner does when the journal works but refuses the bank: it goes on
/// taking banks.
fn save_refused() {
    crate::deck_transport::hot_cue_save_done(crate::deck_transport::SaveOutcome::Refused);
}

fn hot_cue_pad(pad: u8, pressed: bool) -> ControlEvent {
    event(
        SemanticControl::PadAction,
        ControlValue::PadAction(PadAction {
            pad,
            mode: PadMode::HotCue,
            shifted: false,
            pressed,
        }),
    )
}

/// A loaded deck 1, with the ring serving, and nothing left from other tests.
fn mix_with_cues(track: u8, source: HotCueBank, persisted: Option<HotCueBank>) -> Mix {
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    crate::deck_transport::HOT_CUE_SAVES.take();
    crate::deck_transport::HOT_CUE_STORE_UP.store(true, core::sync::atomic::Ordering::Release);
    serve(0);
    post_load_with_cues(
        &mut mix,
        LoadFixture {
            ready: true,
            index: u32::from(track),
            bpm_x100: 12_000,
            track_id: [track; 16],
        },
        source,
        persisted,
    );
    run(&mut mix, 3);
    mix
}

#[test]
fn rekordbox_cues_reach_the_pads_and_saved_cues_win_over_them() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([21; 16]);
    let mut source = HotCueBank::empty(id).as_source();
    assert!(source.set_single(0, 1_500));
    assert!(source.set_single(1, 2_500));
    let mut mix = mix_with_cues(21, source, None);
    assert_eq!(mix.engine().hot_cue_masks(), [0b11, 0]);
    let hot_cue = |mix: &mut Mix| mix.engine().deck.hot_cues(DeckId::One).unwrap();
    assert_eq!(hot_cue(&mut mix).slot(1).unwrap().pos_ms, 2_500);
    // The pad jumps to it, which stores nothing.
    mix.control(&hot_cue_pad(1, true));
    mix.control(&hot_cue_pad(1, false));
    assert_eq!(take_seek(), Some(2_500));
    assert_eq!(mix.engine().hot_cue_saves[0], None);

    // With a saved bank, a track loads with both: the saved slot wins.
    let mut saved = HotCueBank::empty(id);
    assert!(saved.set_single(1, 7_000));
    assert!(saved.set_single(2, 8_000));
    let mut mix = mix_with_cues(21, source, Some(saved));
    assert_eq!(mix.engine().hot_cue_masks(), [0b111, 0]);
    let bank = hot_cue(&mut mix);
    assert_eq!(bank.slot(0).unwrap().pos_ms, 1_500);
    assert_eq!(bank.slot(1).unwrap().pos_ms, 7_000);
}

#[test]
fn a_new_cue_waits_for_the_flash_owner_and_a_reload_keeps_it() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let saves = &crate::deck_transport::HOT_CUE_SAVES;
    let id = MediaTrackId([22; 16]);
    let mut mix = mix_with_cues(22, HotCueBank::empty(id), None);
    assert_eq!(mix.engine().hot_cue_masks(), [0, 0]);

    // A pad with no cue stores one. Nothing is offered before the flush.
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    assert_eq!(mix.engine().hot_cue_masks(), [1, 0]);
    assert!(saves.take().is_none());

    // A reload before the bank reached flash, whose copy is older, keeps it.
    post_load_with_cues(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 22,
            bpm_x100: 12_000,
            track_id: [22; 16],
        },
        HotCueBank::empty(id),
        None,
    );
    run(&mut mix, 3);
    assert_eq!(mix.engine().hot_cue_masks(), [1, 0]);

    // The flash owner gets the latest bank, one per track.
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    mix.engine().flush_hot_cues();
    let bank = saves.take().expect("offered").hot();
    assert_eq!(bank.track_id(), id);
    assert_eq!(bank.exists_mask(), 0b1001);
    mix.engine().flush_hot_cues();
    assert!(saves.take().is_none(), "nothing else waits");

    // Until the owner reports it done, a load of the track still gets that bank,
    // because flash may not hold it yet: the owner waits for a silent moment.
    post_load_with_cues(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 22,
            bpm_x100: 12_000,
            track_id: [22; 16],
        },
        HotCueBank::empty(id),
        None,
    );
    run(&mut mix, 3);
    assert_eq!(mix.engine().hot_cue_masks(), [0b1001, 0]);
    save_done();
    mix.engine().flush_hot_cues();
    assert!(mix.engine().hot_cue_in_flight.is_none());

    // A busy owner keeps the bank waiting, in order, with the oldest dropped
    // only when the queue is full.
    let waiting = |track: u8| {
        let mut bank = HotCueBank::empty(MediaTrackId([track; 16]));
        assert!(bank.set_single(0, u32::from(track)));
        bank
    };
    assert!(
        saves
            .put(crate::deck_transport::CueSave::Hot(waiting(200)))
            .is_ok()
    );
    for track in 0..17 {
        mix.engine()
            .queue_hot_cues(crate::deck_transport::CueSave::Hot(waiting(track)));
    }
    assert_eq!(mix.engine().hot_cues_lost, 1, "track 0, dropped");
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().unwrap().track_id(), MediaTrackId([200; 16]));
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().unwrap().track_id(), MediaTrackId([1; 16]));
    // One at a time: the next waits for the owner's report on this one.
    mix.engine().flush_hot_cues();
    assert!(saves.take().is_none());
    save_done();
    for track in 2..17 {
        mix.engine().flush_hot_cues();
        assert_eq!(saves.take().unwrap().track_id(), MediaTrackId([track; 16]));
        save_done();
    }
    mix.engine().flush_hot_cues();
    assert!(saves.take().is_none());
}

#[test]
fn a_bank_flash_did_not_take_stays_for_a_reload_and_goes_in_the_next_session() {
    use core::sync::atomic::Ordering::Relaxed;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let saves = &crate::deck_transport::HOT_CUE_SAVES;
    let id = MediaTrackId([23; 16]);
    let mut mix = mix_with_cues(23, HotCueBank::empty(id), None);
    let reload = |mix: &mut Mix| {
        post_load_with_cues(
            mix,
            LoadFixture {
                ready: true,
                index: 23,
                bpm_x100: 12_000,
                track_id: [23; 16],
            },
            HotCueBank::empty(id),
            None,
        );
        run(mix, 3);
    };

    // A cue goes to the owner, whose journal fails on it.
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().expect("offered").hot().exists_mask(), 1);
    save_failed();

    // The engine keeps it, offers nothing while the journal is down, and says so.
    mix.engine().flush_hot_cues();
    assert!(saves.take().is_none());
    assert!(mix.engine().hot_cue_in_flight.is_none());
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 1);

    // A reload in this session still gets it, flash's copy being older.
    reload(&mut mix);
    assert_eq!(mix.engine().hot_cue_masks(), [1, 0]);

    // A change meanwhile replaces it in the queue.
    mix.control(&hot_cue_pad(2, true));
    mix.control(&hot_cue_pad(2, false));
    mix.engine().flush_hot_cues();
    assert!(saves.take().is_none());
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 1);

    // The next media session opens the journal again: the newest bank goes, and is
    // let go only once flash holds it.
    crate::deck_transport::HOT_CUE_STORE_UP.store(true, core::sync::atomic::Ordering::Release);
    mix.engine().flush_hot_cues();
    assert_eq!(
        saves.take().expect("offered again").hot().exists_mask(),
        0b101
    );
    save_done();
    mix.engine().flush_hot_cues();
    assert!(mix.engine().hot_cue_in_flight.is_none());
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 0);
    assert_eq!(mix.engine().hot_cues_lost, 0);
}

#[test]
fn a_bank_the_journal_refused_stays_for_a_reload_and_the_next_bank_goes_on() {
    use crate::deck_transport::CueSave;
    use core::sync::atomic::Ordering::Relaxed;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let saves = &crate::deck_transport::HOT_CUE_SAVES;
    let id = MediaTrackId([24; 16]);
    let mut mix = mix_with_cues(24, HotCueBank::empty(id), None);
    let reload = |mix: &mut Mix| {
        post_load_with_cues(
            mix,
            LoadFixture {
                ready: true,
                index: 24,
                bpm_x100: 12_000,
                track_id: [24; 16],
            },
            HotCueBank::empty(id),
            None,
        );
        run(mix, 3);
    };
    let mut other = HotCueBank::empty(MediaTrackId([201; 16]));
    assert!(other.set_single(0, 1_000));

    // A cue goes to the owner, whose journal refuses it (its bucket full); another
    // track's bank waits behind it.
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().expect("offered").hot().exists_mask(), 1);
    mix.engine().queue_hot_cues(CueSave::Hot(other));
    save_refused();

    // The journal is still up: the next bank goes at once, and the refused one is kept
    // aside, not offered again.
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().expect("the next bank").hot(), other);
    assert_eq!(crate::deck_view::HOT_CUES_REFUSED.load(Relaxed), 1);
    save_done();
    mix.engine().flush_hot_cues();
    assert!(
        saves.take().is_none(),
        "the refused bank is not offered again"
    );
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 0);

    // A reload in this session still gets it.
    reload(&mut mix);
    assert_eq!(mix.engine().hot_cue_masks(), [1, 0]);

    // A newer bank of the track takes over from it and goes to flash.
    mix.control(&hot_cue_pad(2, true));
    mix.control(&hot_cue_pad(2, false));
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().expect("offered").hot().exists_mask(), 0b101);
    assert_eq!(crate::deck_view::HOT_CUES_REFUSED.load(Relaxed), 0);
    save_done();
    mix.engine().flush_hot_cues();
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 0);
    assert_eq!(mix.engine().hot_cues_lost, 0);
}

#[test]
fn refused_banks_go_oldest_first_and_a_new_refusal_of_an_old_one_is_newest() {
    use crate::deck_transport::CueSave;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    let bank = |track: u8, at: u32| {
        let mut bank = HotCueBank::empty(MediaTrackId([track; 16]));
        assert!(bank.set_single(0, at));
        CueSave::Hot(bank)
    };
    let tracks = |mix: &mut Mix| -> std::vec::Vec<u8> {
        mix.engine()
            .hot_cues_refused
            .iter()
            .map(|refused| refused.map_or(0, |refused| refused.track_id().0[0]))
            .collect()
    };
    for track in 1..=4 {
        mix.engine().refuse_hot_cues(bank(track, 1));
    }
    assert_eq!(tracks(&mut mix), [1, 2, 3, 4]);
    // Track 1 edited: its new bank waits for flash in place of the refused one...
    mix.engine().queue_hot_cues(bank(1, 2));
    assert_eq!(tracks(&mut mix), [2, 3, 4, 0]);
    // ...and refused again, it is the newest refusal.
    mix.engine().hot_cue_saves = [None; HOT_CUE_SAVES_QUEUED];
    mix.engine().refuse_hot_cues(bank(1, 2));
    assert_eq!(tracks(&mut mix), [2, 3, 4, 1]);
    // A fifth track's refusal drops the oldest, track 2, not track 1's new bank.
    let lost = mix.engine().hot_cues_lost;
    mix.engine().refuse_hot_cues(bank(5, 1));
    assert_eq!(tracks(&mut mix), [3, 4, 1, 5]);
    assert_eq!(mix.engine().hot_cues_lost, lost + 1);
    assert_eq!(
        mix.engine().hot_cues_for_load(MediaTrackId([1; 16])),
        Some(bank(1, 2).hot())
    );
}

#[test]
fn a_failed_bank_gives_way_to_a_newer_one_of_its_track() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let saves = &crate::deck_transport::HOT_CUE_SAVES;
    let id = MediaTrackId([24; 16]);
    let mut mix = mix_with_cues(24, HotCueBank::empty(id), None);
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    mix.engine().flush_hot_cues();
    assert_eq!(saves.take().expect("offered").hot().exists_mask(), 1);
    // A newer bank of the track waits while the older one is with the owner.
    mix.control(&hot_cue_pad(1, true));
    mix.control(&hot_cue_pad(1, false));
    save_failed();
    mix.engine().flush_hot_cues();
    crate::deck_transport::HOT_CUE_STORE_UP.store(true, core::sync::atomic::Ordering::Release);
    mix.engine().flush_hot_cues();
    assert_eq!(
        saves.take().expect("the newer bank").hot().exists_mask(),
        0b11
    );
    save_done();
    mix.engine().flush_hot_cues();
    assert!(
        saves.take().is_none(),
        "the older bank is not offered again"
    );
    assert!(mix.engine().hot_cue_saves.iter().all(Option::is_none));
}

#[test]
fn the_leds_follow_the_deck_and_mixer_and_all_reach_the_flx4() {
    use ruzina_controller_core::{ControllerLedFrame, LedState, LedUpdate, SemanticLedId as Led};
    use ruzina_controller_profile::Profile;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    let mut leds = ControllerLedFrame::new();
    let on = |mix: &Mix, leds: &mut ControllerLedFrame, led, deck| {
        mix.refresh_leds(leds);
        leds.state(led, deck) == Some(LedState::On)
    };
    let one = Some(DeckId::One);
    let two = Some(DeckId::Two);

    // Every LED of a new binding reaches the controller, and none is left out:
    // a global state for a per-deck LED would map to nothing. The FLX4 has no VINYL
    // lamp (the DDJ-SB3 does).
    mix.refresh_leds(&mut leds);
    let profile = Profile::parse(crate::controller_midi::FLX4_PROFILE).unwrap();
    let mut sent = 0;
    while let Some(update) = leds.take_next_dirty() {
        if update.led == Led::VINYL {
            assert!(profile.map_led_update(update).is_none());
            continue;
        }
        assert!(profile.map_led_update(update).is_some(), "{update:?}");
        sent += 1;
    }
    assert!(sent > 60, "{sent}");
    mix.refresh_leds(&mut leds);
    assert!(!leds.has_dirty(), "an unchanged state sends nothing");

    // Pad mode buttons: exactly the active mode, per deck.
    assert!(on(&mix, &mut leds, Led::PAD_MODE_HOT_CUE, one));
    assert!(!on(&mix, &mut leds, Led::PAD_MODE_SAMPLER, one));
    press(&mut mix, SemanticControl::PadModePadFx1, true);
    assert!(on(&mix, &mut leds, Led::PAD_MODE_PAD_FX1, one));
    assert!(!on(&mix, &mut leds, Led::PAD_MODE_HOT_CUE, one));
    assert!(on(&mix, &mut leds, Led::PAD_MODE_HOT_CUE, two));
    press(&mut mix, SemanticControl::PadModeBeatJump, true);
    assert!(on(&mix, &mut leds, Led::PAD_MODE_BEAT_JUMP, one));
    assert!(!on(&mix, &mut leds, Led::PAD_MODE_PAD_FX1, one));
    // The deck state has no Sampler mode; the engine keeps it, for the memory cues.
    press(&mut mix, SemanticControl::PadModeSampler, true);
    assert!(on(&mix, &mut leds, Led::PAD_MODE_SAMPLER, one));
    assert!(!on(&mix, &mut leds, Led::PAD_MODE_BEAT_JUMP, one));
    press(&mut mix, SemanticControl::PadModeBeatJump, true);
    assert!(on(&mix, &mut leds, Led::PAD_MODE_BEAT_JUMP, one));
    assert!(!on(&mix, &mut leds, Led::PAD_MODE_SAMPLER, one));

    // PFL per deck.
    assert!(!on(&mix, &mut leds, Led::PFL, one));
    press(&mut mix, SemanticControl::Pfl, true);
    press(&mut mix, SemanticControl::Pfl, false);
    assert!(on(&mix, &mut leds, Led::PFL, one));
    assert!(!on(&mix, &mut leds, Led::PFL, two));

    // The system buttons follow the mixer.
    let (cfx, fader, master) = (
        on(&mix, &mut leds, Led::SMART_CFX, None),
        on(&mix, &mut leds, Led::SMART_FADER, None),
        on(&mix, &mut leds, Led::MASTER_CUE, None),
    );
    system_press(&mut mix, SemanticControl::SmartCfx);
    system_press(&mut mix, SemanticControl::SmartFader);
    system_press(&mut mix, SemanticControl::MasterCue);
    assert_eq!(on(&mix, &mut leds, Led::SMART_CFX, None), !cfx);
    assert_eq!(on(&mix, &mut leds, Led::SMART_FADER, None), !fader);
    assert_eq!(on(&mix, &mut leds, Led::MASTER_CUE, None), !master);

    // Beat FX On is per deck on this controller.
    system_press(&mut mix, SemanticControl::BeatFxOn);
    assert!(on(&mix, &mut leds, Led::BEAT_FX_ON, one));
    assert!(on(&mix, &mut leds, Led::BEAT_FX_ON, two));
    let update = LedUpdate {
        led: Led::BEAT_FX_ON,
        deck: one,
        state: LedState::On,
    };
    assert_eq!(profile.map_led_update(update), Some([0x94, 0x47, 0x7f]));
}

#[test]
fn in_loop_adjust_the_jog_edits_the_loop_and_does_not_scratch() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = mix_with_cues(23, HotCueBank::empty(MediaTrackId([23; 16])), None);
    press(&mut mix, SemanticControl::Play, true);
    run(&mut mix, 100);
    press(&mut mix, SemanticControl::JogTouch, true);
    assert_eq!(mix.engine().take_scratch(0), Some(0), "a touch scratches");
    press(&mut mix, SemanticControl::JogTouch, false);
    assert_eq!(mix.engine().take_scratch(0), None);
    // With a loop in adjust mode, the same touch leaves the deck playing.
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    mix.control(&event(
        SemanticControl::DeckExtAction,
        ControlValue::DeckExtAction(ruzina_controller_core::DeckExtActionValue {
            action: ruzina_controller_core::DeckExtAction::LoopAdjustIn,
            pressed: true,
        }),
    ));
    let adjust = deck(&mut mix).loop_adjust_mode;
    assert_ne!(
        adjust,
        ruzina_deck::LoopAdjustMode::None,
        "needs loop adjust"
    );
    press(&mut mix, SemanticControl::JogTouch, true);
    assert_eq!(mix.engine().take_scratch(0), None);
    press(&mut mix, SemanticControl::JogTouch, false);
}

#[cfg(feature = "soak-autoplay")]
#[test]
fn the_soak_dj_does_everything_and_leaves_nothing_held() {
    use crate::soak_autoplay::{Exerciser, GESTURES};
    use std::collections::BTreeSet;
    let mut dj = Exerciser::new();
    let mut seen = BTreeSet::new();
    let mut held: BTreeSet<std::string::String> = BTreeSet::new();
    let mut idle_with_nothing_held = 0;
    // An hour at one call per 10 ms, as the USB client loop does at the least.
    for ms in (0..3_600_000u32).step_by(10) {
        let event = dj.next(ms, [true, true]);
        if let Some(started) = dj.take_started() {
            seen.insert(started >> 8);
            assert!(held.is_empty(), "a gesture ended with {held:?} held");
            idle_with_nothing_held += 1;
        }
        let Some(event) = event else { continue };
        let key = match event.value {
            ControlValue::Pressed(pressed) => Some((
                std::format!("{:?} {:?}", event.deck, event.control),
                pressed,
            )),
            ControlValue::PadAction(action) => Some((
                std::format!("{:?} {:?} {}", event.deck, action.mode, action.pad),
                action.pressed,
            )),
            _ => None,
        };
        if let Some((key, pressed)) = key {
            if pressed {
                held.insert(key);
            } else {
                held.remove(&key);
            }
        }
    }
    assert_eq!(seen.len(), GESTURES.len(), "{seen:?}");
    assert!(idle_with_nothing_held > 500, "{idle_with_nothing_held}");
}

#[cfg(feature = "soak-autoplay")]
#[test]
fn the_soak_dj_runs_through_the_mix_without_a_stuck_state() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    for ms in 0..120_000u32 {
        if ms % 10 == 0 {
            mix.exercise(ms);
            mix.engine().flush_hot_cues();
            crate::deck_transport::HOT_CUE_SAVES.take();
            save_done();
        }
        // Serve what the DJ's seeks ask for, as the producer would.
        if take_seek().is_some() {
            acknowledge_seek(&mut mix);
        }
        if ms % 1_000 == 0 {
            run(&mut mix, 1);
        }
    }
}

/// A grid of `count` beats `length` ms apart from `first`, numbered 0 to 3 in the bar
/// from `bar_from`.
fn grid(first: u32, length: u32, count: u32, bar_from: u16) -> std::vec::Vec<Beat> {
    (0..count)
        .map(|n| Beat {
            time_ms: first + n * length,
            phase: (bar_from + n as u16) % 4,
            bpm_x100: 6_000_000 / length,
        })
        .collect()
}

#[test]
fn the_phase_jump_lands_on_the_reference_beat_of_the_bar_at_its_place_in_the_beat() {
    // Reference: 500 ms beats; at 2_250 ms it is a quarter into beat 4, the bar's first.
    let reference = grid(125, 500, 40, 0);
    assert_eq!(beat_at(&reference, 2_250), Some((4, 0.25)));
    // Target: 480 ms beats from 50 ms. At 3_000 ms it is in beat 6 (number 2); the
    // bar starts around it are beats 4 (1_970 ms) and 8 (3_890 ms), the first nearer.
    let target = grid(50, 480, 40, 0);
    let jump = phase_jump_ms(&target, 3_000, &reference, 2_250);
    assert_eq!(jump, Some((1_970 + 120 - 3_000, 3_890 + 120 - 3_000)));
    // Already in phase: no jump, and the other way is a bar.
    assert_eq!(
        phase_jump_ms(&target, 4_010, &reference, 2_250),
        Some((0, 1_970 + 120 - 4_010))
    );
    // Beats numbered from another place in the bar shift the target's bars.
    let shifted = grid(50, 480, 40, 1);
    assert_eq!(
        phase_jump_ms(&shifted, 3_000, &reference, 2_250),
        Some((3_410 + 120 - 3_000, 1_490 + 120 - 3_000))
    );
    // Outside either grid there is no phase.
    assert_eq!(phase_jump_ms(&target, 10, &reference, 2_250), None);
    assert_eq!(phase_jump_ms(&target, 3_000, &reference, 100), None);
    assert_eq!(phase_jump_ms(&target, 3_000, &reference, 60_000), None);
}

fn pad(mode: PadMode, pad: u8, pressed: bool) -> ControlEvent {
    event(
        SemanticControl::PadAction,
        ControlValue::PadAction(PadAction {
            pad,
            mode,
            shifted: false,
            pressed,
        }),
    )
}

fn pad_leds(mix: &mut Mix) -> (u8, u8) {
    use ruzina_controller_core::{LedState, SemanticLedId};
    let mut leds = ControllerLedFrame::new();
    mix.refresh_leds(&mut leds);
    let lit = |led: fn(u8) -> Option<SemanticLedId>| {
        (0..8u8).fold(0, |mask, pad| {
            let on = leds.state(led(pad).unwrap(), Some(DeckId::One)) == Some(LedState::On);
            mask | u8::from(on) << pad
        })
    };
    (
        lit(SemanticLedId::beat_loop_pad),
        lit(SemanticLedId::beat_jump_pad),
    )
}

#[test]
fn beat_loop_pads_light_their_running_loop_and_beat_jump_pads_while_held() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = playing_mix();
    run(&mut mix, 100);
    assert_eq!(pad_leds(&mut mix), (0, 0));
    // A Beat Loop pad starts its loop and stays lit while the loop runs.
    mix.control(&pad(PadMode::BeatLoop, 3, true));
    assert_eq!(pad_leds(&mut mix), (1 << 3, 0));
    mix.control(&pad(PadMode::BeatLoop, 3, false));
    assert_eq!(pad_leds(&mut mix), (1 << 3, 0));
    // The 4 BEAT button's loop lights its pad, and exit puts it out.
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    assert_eq!(pad_leds(&mut mix), (0, 0));
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    assert_eq!(pad_leds(&mut mix), (1 << FOUR_BEAT_LOOP_PAD, 0));
    press(&mut mix, SemanticControl::ReloopExit, true);
    press(&mut mix, SemanticControl::ReloopExit, false);
    assert_eq!(pad_leds(&mut mix), (0, 0));
    // A Beat Jump pad lights while it is held.
    mix.control(&pad(PadMode::BeatJump, 5, true));
    assert_eq!(pad_leds(&mut mix), (0, 1 << 5));
    mix.control(&pad(PadMode::BeatJump, 5, false));
    assert_eq!(pad_leds(&mut mix), (0, 0));
    // It jumped, through a seek no producer serves here: drop it for the next test.
    assert!(SEEK_REQUESTS[0].take().is_some());
}

/// Deck `deck` loaded with catalog track `index` at 120 BPM, its ring serving a 48 kHz
/// source from the start, and a beat grid of 500 ms beats numbered from the bar's first.
fn load_with_grid(mix: &mut Mix, deck: DeckId, index: u32) {
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    if mix.engine().leases[0].is_none() {
        let mut session = MediaSession::new();
        let ConnectResult::Accepted(lease) = session.on_connect(MediaSourceId::new(7).unwrap())
        else {
            panic!()
        };
        crate::media_signal::activate(lease);
        mix.engine().leases[0] = Some(lease);
    }
    let i = usize::from(deck == DeckId::Two);
    RINGS[i].restart_at(48_000, 0);
    crate::deck_play::Reader::new().sync(&RINGS[i]);
    let frames = std::vec![PcmFrame { left: 10_000, right: 10_000 }; 20_000];
    assert!(RINGS[i].push(&frames));
    assert!(mix.engine().request_load(deck, index));
    let request = LOAD_REQUESTS[i].take().unwrap();
    GATES[i].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[i]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: None,
            persisted_memory: None,
            unread: 0,
            // The screen's serial of the view: one per track here.
            serial: index,
            request,
            ready: true,
            bpm_x100: 12_000,
            track_id: [index as u8; 16],
        })
        .unwrap();
    mix.engine().grids[i] = Some(Box::new(Grid {
        serial: index,
        index,
        beats: grid(0, 500, 60, 0).into(),
        memory: Box::new([]),
    }));
}

/// Empties deck `i`'s ring of whatever an earlier test left in it.
fn empty_ring(i: usize) {
    RINGS[i].restart_at(48_000, 0);
    crate::deck_play::Reader::new().sync(&RINGS[i]);
}

/// Renders `packets` 1 ms packets while both decks' producers keep 48 frames a packet
/// coming.
fn run_fed(mix: &mut Mix, packets: usize) {
    let (mut main, mut headphones) = ([PcmFrame::default(); 48], [PcmFrame::default(); 48]);
    let frames = [PcmFrame {
        left: 10_000,
        right: 10_000,
    }; 48];
    for _ in 0..packets {
        for ring in &RINGS {
            if ring.free() >= 48 {
                assert!(ring.push(&frames));
            }
        }
        mix.fill(&mut main, &mut headphones, 48_000, [false, false]);
    }
}

fn press_on(mix: &mut Mix, deck: DeckId, control: SemanticControl) {
    for pressed in [true, false] {
        mix.control(&ControlEvent {
            deck: Some(deck),
            control,
            value: ControlValue::Pressed(pressed),
        });
    }
}

#[test]
fn sync_puts_the_deck_in_the_reference_bar_at_once_without_a_seek() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    load_with_grid(&mut mix, DeckId::One, 31);
    load_with_grid(&mut mix, DeckId::Two, 32);
    run_fed(&mut mix, 3);
    press_on(&mut mix, DeckId::One, SemanticControl::Play);
    run_fed(&mut mix, 330);
    press_on(&mut mix, DeckId::Two, SemanticControl::Play);
    run_fed(&mut mix, 200);
    let positions = |mix: &mut Mix| {
        let engine = mix.engine();
        [DeckId::One, DeckId::Two].map(|deck| engine.deck(deck).position_ms)
    };
    let [one, two] = positions(&mut mix);
    assert!(near(one - two, 330, 30), "{one} {two}");
    press_on(&mut mix, DeckId::Two, SemanticControl::Sync);
    assert!(mix.engine().deck(DeckId::Two).sync_enabled);
    run_fed(&mut mix, 10);
    let (deck, event, value) = mix.engine().take_phase_report().expect("a jump");
    assert_eq!((deck, event), (1, PHASE_JUMPED));
    // Deck 2 has no earlier beat with deck 1's number, so it skips forward through its
    // ring to deck 1's place: by the distance between them.
    let jumped = value as i32 - PHASE_REPORT_ZERO;
    assert!(
        near(jumped as u32, one - two, 3),
        "{jumped} for {one} {two}"
    );
    let [one, two] = positions(&mut mix);
    assert!(two.abs_diff(one) <= 2, "{one} {two}");
    assert_eq!(SEEK_REQUESTS[1].take(), None, "no seek");
    // A second later the phase error is reported, and it is none.
    run_fed(&mut mix, 1_000);
    let (deck, event, value) = mix.engine().take_phase_report().expect("a check");
    assert_eq!((deck, event), (1, PHASE_ERROR));
    assert!((value as i32 - PHASE_REPORT_ZERO).abs() <= 2, "{value}");
    // A second SYNC press turns it off, and nothing more happens.
    press_on(&mut mix, DeckId::Two, SemanticControl::Sync);
    assert!(!mix.engine().deck(DeckId::Two).sync_enabled);
    run_fed(&mut mix, 1_000);
    assert_eq!(mix.engine().take_phase_report(), None);
}

#[test]
fn a_synced_deck_follows_the_other_decks_tempo_and_stays_in_phase() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    load_with_grid(&mut mix, DeckId::One, 33);
    load_with_grid(&mut mix, DeckId::Two, 34);
    run_fed(&mut mix, 3);
    press_on(&mut mix, DeckId::One, SemanticControl::Play);
    run_fed(&mut mix, 200);
    press_on(&mut mix, DeckId::Two, SemanticControl::Play);
    run_fed(&mut mix, 100);
    press_on(&mut mix, DeckId::Two, SemanticControl::Sync);
    run_fed(&mut mix, 10);
    mix.engine().take_phase_report();
    // Deck 1's Tempo fader to its top end, +10 %: deck 2 follows at once, in SYNC.
    mix.control(&ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::Tempo,
        value: ControlValue::Absolute {
            value: 0,
            max: 16_383,
        },
    });
    assert_eq!(mix.engine().transport().1, [1_000, 1_000]);
    assert!(mix.engine().deck(DeckId::Two).sync_enabled);
    let positions = |mix: &mut Mix| {
        let engine = mix.engine();
        [DeckId::One, DeckId::Two].map(|deck| engine.deck(deck).position_ms)
    };
    let [one, two] = positions(&mut mix);
    run_fed(&mut mix, 500);
    let [one_later, two_later] = positions(&mut mix);
    assert!(near(one_later - one, 550, 10), "{one} {one_later}");
    assert!(
        (two_later - two).abs_diff(one_later - one) <= 2,
        "deck 2 keeps pace: {two} {two_later}"
    );
    // Nothing left for the next test: requests taken, both rings emptied.
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    empty_ring(0);
    empty_ring(1);
}

/// SYNC with Master Tempo on `mt_deck`, the deck at +8 %: the phase error a second later.
fn sync_phase_with_master_tempo(mt_deck: DeckId, synced: DeckId) -> i32 {
    use crate::deck_view::TouchControl;
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    mix.attach_keylocks();
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    load_with_grid(&mut mix, DeckId::One, 35);
    load_with_grid(&mut mix, DeckId::Two, 36);
    run_fed(&mut mix, 3);
    let mt = usize::from(mt_deck == DeckId::Two);
    let fx = mix.engine().fx_view();
    for event in crate::controller_midi::touch_events(mt, TouchControl::MasterTempo, fx)
        .into_iter()
        .flatten()
    {
        mix.control(&event);
    }
    // The fader at +8 % of its 10 % range.
    mix.control(&ControlEvent {
        deck: Some(mt_deck),
        control: SemanticControl::Tempo,
        value: ControlValue::Absolute {
            value: 1_638,
            max: 16_383,
        },
    });
    press_on(&mut mix, DeckId::One, SemanticControl::Play);
    run_fed(&mut mix, 300);
    press_on(&mut mix, DeckId::Two, SemanticControl::Play);
    run_fed(&mut mix, 200);
    mix.engine().take_phase_report();
    press_on(&mut mix, synced, SemanticControl::Sync);
    let mut error = None;
    for _ in 0..1_500 {
        run_fed(&mut mix, 1);
        if let Some((_, event, value)) = mix.engine().take_phase_report()
            && event == PHASE_ERROR
        {
            error = Some(value as i32 - PHASE_REPORT_ZERO);
            break;
        }
    }
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    empty_ring(0);
    empty_ring(1);
    error.expect("a phase check")
}

#[test]
fn master_tempo_going_off_loses_no_audio() {
    use crate::deck_view::TouchControl;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    mix.attach_keylocks();
    SEEK_REQUESTS[0].take();
    empty_ring(1);
    load_with_grid(&mut mix, DeckId::One, 37);
    run_fed(&mut mix, 3);
    let toggle = |mix: &mut Mix| {
        let fx = mix.engine().fx_view();
        for event in crate::controller_midi::touch_events(0, TouchControl::MasterTempo, fx)
            .into_iter()
            .flatten()
        {
            mix.control(&event);
        }
    };
    toggle(&mut mix);
    mix.control(&ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::Tempo,
        value: ControlValue::Absolute {
            value: 1_638,
            max: 16_383,
        },
    });
    press_on(&mut mix, DeckId::One, SemanticControl::Play);
    run_fed(&mut mix, 500);
    let before = mix.engine().deck(DeckId::One).position_ms;
    // Master Tempo off: the frames the stretch took but did not play are played now.
    // The deck's place moves from the tempo's line to its last grain's, at most the
    // search's reach (256 frames, 5.3 ms here) either way.
    toggle(&mut mix);
    run_fed(&mut mix, 100);
    let after = mix.engine().deck(DeckId::One).position_ms;
    assert!(
        near(after - before, 108, 4 + 6),
        "100 ms at +8 % moved {} ms",
        after - before
    );
    SEEK_REQUESTS[0].take();
    empty_ring(0);
    empty_ring(1);
}

#[test]
fn sync_against_or_from_a_master_tempo_deck_lands_in_phase() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let against = sync_phase_with_master_tempo(DeckId::One, DeckId::Two);
    let from = sync_phase_with_master_tempo(DeckId::Two, DeckId::Two);
    std::println!("phase error: against MT {against} ms, from MT {from} ms");
    assert!(
        against.abs() <= 3,
        "against a Master Tempo deck: {against} ms"
    );
    assert!(from.abs() <= 3, "from a Master Tempo deck: {from} ms");
}

#[test]
fn sync_on_a_paused_deck_waits_for_its_grid_and_then_aligns() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    SEEK_REQUESTS[1].take();
    load_with_grid(&mut mix, DeckId::One, 34);
    load_with_grid(&mut mix, DeckId::Two, 35);
    // Deck 2's first beat comes 300 ms into its track.
    mix.engine().grids[1].as_mut().unwrap().beats = grid(300, 500, 60, 0).into();
    run_fed(&mut mix, 3);
    press_on(&mut mix, DeckId::One, SemanticControl::Play);
    run_fed(&mut mix, 400);
    press_on(&mut mix, DeckId::Two, SemanticControl::Sync);
    assert!(mix.engine().deck(DeckId::Two).sync_enabled);
    press_on(&mut mix, DeckId::Two, SemanticControl::Play);
    run_fed(&mut mix, 200);
    assert_eq!(
        mix.engine().take_phase_report(),
        None,
        "no phase before the grid"
    );
    run_fed(&mut mix, 200);
    let (deck, event, _) = mix.engine().take_phase_report().expect("a jump");
    assert_eq!((deck, event), (1, PHASE_JUMPED));
    run_fed(&mut mix, 1_000);
    let (deck, event, value) = mix.engine().take_phase_report().expect("a check");
    assert_eq!((deck, event), (1, PHASE_ERROR));
    assert!((value as i32 - PHASE_REPORT_ZERO).abs() <= 2, "{value}");
}

#[test]
fn quantize_puts_loops_and_new_cues_on_the_grid_and_beat_jump_keeps_the_offset() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    empty_ring(1);
    load_with_grid(&mut mix, DeckId::One, 33);
    run_fed(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run_fed(&mut mix, 330);
    assert!(deck(&mut mix).quantize_enabled, "on from the first event");
    let at = deck(&mut mix).position_ms;
    assert!(near(at, 330, 30), "{at}");
    // Loop In marks the nearest beat, 500 ms.
    press(&mut mix, SemanticControl::LoopIn, true);
    assert_eq!(deck(&mut mix).loop_state.pending_in_ms, Some(500));
    // A new Hot Cue lands on it too.
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    let bank = mix.engine().hot_cue_saves[0].expect("a new cue").hot();
    assert_eq!(bank.slot(0).unwrap().pos_ms, 500);
    // Beat Jump moves by a beat from where the deck is, not to a beat.
    let at = deck(&mut mix).position_ms;
    press(&mut mix, SemanticControl::BeatJumpForward, true);
    assert_eq!(
        SEEK_REQUESTS[0].take().map(|seek| seek.target_ms),
        Some(at + 500)
    );
}

#[test]
fn the_screen_gets_hot_cues_and_the_loop_and_shift_browse_zooms_faster() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    empty_ring(1);
    load_with_grid(&mut mix, DeckId::One, 36);
    run_fed(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run_fed(&mut mix, 330);
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    // Loop In shades from its beat while the loop waits for its Out.
    press(&mut mix, SemanticControl::LoopIn, true);
    mix.engine().publish_marks();
    assert_eq!(crate::deck_view::MARKS[0].load().1.pending_in, Some(500));
    mix.control(&pad(PadMode::BeatLoop, 7, true));
    mix.engine().publish_marks();
    let (_, marks) = crate::deck_view::MARKS[0].load();
    assert_eq!(marks.cues[3], Some(500), "on the beat");
    assert_eq!(marks.cues.iter().flatten().count(), 1);
    assert_eq!(marks.looped, Some((500, 2_500)), "4 beats from the beat");
    assert_eq!(marks.pending_in, None, "a running loop has no pending In");
    assert!(
        crate::deck_view::LIVE[0]
            .load()
            .has(crate::deck_view::QUANTIZE)
    );
    press(&mut mix, SemanticControl::ReloopExit, true);
    mix.engine().publish_marks();
    assert_eq!(crate::deck_view::MARKS[0].load().1.looped, None);

    // Shift + browse moves the zoom three steps a detent, from 16 beats to 4.
    crate::deck_view::zoom_by(-10);
    crate::deck_view::zoom_by(4);
    assert_eq!(crate::deck_view::window_ms(12_000), 8_000);
    mix.control(&ControlEvent {
        deck: None,
        control: SemanticControl::ShiftBrowseDelta,
        value: ControlValue::Relative(-1),
    });
    assert_eq!(crate::deck_view::window_ms(12_000), 2_000);
    crate::deck_view::zoom_by(3);
}

#[test]
fn the_hot_cues_page_sets_and_deletes_cues_as_the_pads_do() {
    use crate::controller_midi::touch_events;
    use crate::deck_view::TouchControl;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    SEEK_REQUESTS[0].take();
    empty_ring(1);
    load_with_grid(&mut mix, DeckId::One, 36);
    run_fed(&mut mix, 3);
    press(&mut mix, SemanticControl::Play, true);
    run_fed(&mut mix, 330);
    // A tap is the pad going down and then up.
    let tap = |mix: &mut Mix, pad, delete| {
        for down in [true, false] {
            let control = TouchControl::HotCue {
                pad,
                delete,
                down,
                serial: 36,
            };
            let fx = mix.engine().fx_view();
            for event in touch_events(0, control, fx).into_iter().flatten() {
                mix.control(&event);
            }
        }
    };
    tap(&mut mix, 5, false);
    mix.engine().publish_marks();
    assert_eq!(
        crate::deck_view::MARKS[0].load().1.cues[5],
        Some(500),
        "set on the beat, with Quantize"
    );
    tap(&mut mix, 2, true);
    mix.engine().publish_marks();
    assert_eq!(
        crate::deck_view::MARKS[0]
            .load()
            .1
            .cues
            .iter()
            .flatten()
            .count(),
        1,
        "deleting an empty pad changes nothing"
    );
    tap(&mut mix, 5, true);
    mix.engine().publish_marks();
    assert_eq!(crate::deck_view::MARKS[0].load().1.cues, [None; 8]);
    SEEK_REQUESTS[0].take();
}

#[test]
fn shift_sync_held_a_second_turns_master_tempo_over_and_a_short_press_steps_the_range() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    // A fresh source on each ring: the new readers must not sync to a source an earlier
    // test left, whose start the ring has long passed.
    empty_ring(0);
    empty_ring(1);
    let mut mix = Mix::new();
    let tempo_range = |mix: &mut Mix, down| {
        mix.control(&ControlEvent {
            deck: Some(DeckId::Two),
            control: SemanticControl::TempoRange,
            value: ControlValue::Pressed(down),
        });
    };
    let range = |mix: &mut Mix| mix.engine().deck(DeckId::Two).tempo_range_percent;
    let start = range(&mut mix);
    // A short press steps the range on release, and leaves Master Tempo alone.
    tempo_range(&mut mix, true);
    run_fed(&mut mix, 200);
    assert_eq!(range(&mut mix), start, "nothing until the release");
    tempo_range(&mut mix, false);
    let stepped = range(&mut mix);
    assert_ne!(stepped, start);
    assert_eq!(mix.engine().master_tempo(), [false, false]);
    // Held for a second: Master Tempo turns over while it is still held, the range stays.
    tempo_range(&mut mix, true);
    run_fed(&mut mix, 990);
    assert_eq!(
        mix.engine().master_tempo(),
        [false, false],
        "not before a second"
    );
    run_fed(&mut mix, 20);
    assert_eq!(mix.engine().master_tempo(), [false, true]);
    run_fed(&mut mix, 1_000);
    tempo_range(&mut mix, false);
    assert_eq!(mix.engine().master_tempo(), [false, true], "once per hold");
    assert_eq!(range(&mut mix), stepped);
    // Held again: Master Tempo off.
    tempo_range(&mut mix, true);
    run_fed(&mut mix, 1_010);
    tempo_range(&mut mix, false);
    assert_eq!(mix.engine().master_tempo(), [false, false]);
    // A hold cut short by a disconnect does nothing, not after the reconnect either.
    tempo_range(&mut mix, true);
    run_fed(&mut mix, 200);
    mix.engine().connection(false);
    mix.engine().connection(true);
    run_fed(&mut mix, 1_010);
    tempo_range(&mut mix, false);
    assert_eq!(mix.engine().master_tempo(), [false, false]);
    assert_eq!(range(&mut mix), stepped);
    empty_ring(0);
    empty_ring(1);
}

#[test]
fn a_tap_on_mt_turns_master_tempo_on_and_off_for_its_deck() {
    use crate::controller_midi::touch_events;
    use crate::deck_view::TouchControl;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    let tap = |mix: &mut Mix, deck| {
        let fx = mix.engine().fx_view();
        for event in touch_events(deck, TouchControl::MasterTempo, fx)
            .into_iter()
            .flatten()
        {
            mix.control(&event);
        }
        mix.engine().master_tempo()
    };
    assert_eq!(mix.engine().master_tempo(), [false; 2]);
    assert_eq!(tap(&mut mix, 1), [false, true]);
    assert_eq!(tap(&mut mix, 0), [true, true]);
    assert_eq!(tap(&mut mix, 1), [true, false]);
}

#[test]
fn the_fx_page_picks_the_effect_beat_channel_and_depth_and_turns_fx_on() {
    use crate::controller_midi::touch_events;
    use crate::deck_view::{FxSnapshot, FxTouch, TouchControl};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    let touch = |mix: &mut Mix, fx: FxTouch| {
        let now = mix.engine().fx_view();
        for event in touch_events(0, TouchControl::Fx(fx), now)
            .into_iter()
            .flatten()
        {
            mix.control(&event);
        }
        mix.engine().fx_view()
    };
    let start = mix.engine().fx_view();
    assert!(!start.on);
    for effect in [3, 1, 0, 2] {
        assert_eq!(touch(&mut mix, FxTouch::Effect(effect)).effect, effect);
    }
    for beat in [4, 0, 3, 1] {
        assert_eq!(touch(&mut mix, FxTouch::Beat(beat)).beat, beat);
    }
    for target in [1, 2, 0] {
        assert_eq!(touch(&mut mix, FxTouch::Target(target)).target, target);
    }
    assert_eq!(touch(&mut mix, FxTouch::Depth(127)).depth, 127);
    assert_eq!(touch(&mut mix, FxTouch::Depth(40)).depth, 40);
    assert!(touch(&mut mix, FxTouch::On).on);
    let fx = touch(&mut mix, FxTouch::On);
    assert_eq!(
        fx,
        FxSnapshot {
            effect: 2,
            beat: 1,
            target: 0,
            depth: 40,
            on: false,
        }
    );
    // Back to how the other tests expect it.
    mix.control(&ControlEvent {
        deck: None,
        control: SemanticControl::BeatFxClear,
        value: ControlValue::Pressed(true),
    });
}

#[test]
fn on_the_library_page_browse_moves_the_selection_and_load_loads_it() {
    use crate::deck_view::{LIBRARY_OPEN, LibraryRow, publish_library, select, selected};
    use core::sync::atomic::Ordering;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    let browse = |mix: &mut Mix, control, delta| {
        mix.control(&ControlEvent {
            deck: None,
            control,
            value: ControlValue::Relative(delta),
        });
    };
    publish_library(0, std::vec![LibraryRow::default(); 40]);
    select(3);
    let window = crate::deck_view::window_ms(12_000);
    LIBRARY_OPEN.store(true, Ordering::Relaxed);
    browse(&mut mix, SemanticControl::BrowseDelta, 2);
    assert_eq!(selected(), Some(5));
    browse(&mut mix, SemanticControl::ShiftBrowseDelta, 1);
    assert_eq!(selected(), Some(15));
    assert_eq!(crate::deck_view::window_ms(12_000), window, "no zoom");
    LIBRARY_OPEN.store(false, Ordering::Relaxed);
    browse(&mut mix, SemanticControl::BrowseDelta, 1);
    assert_eq!(selected(), Some(15), "the Overview zooms instead");
    browse(&mut mix, SemanticControl::BrowseDelta, -1);
    assert_eq!(crate::deck_view::window_ms(12_000), window);
    // LOAD asks for the selected track on its deck, from any page.
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let ConnectResult::Accepted(lease) =
        MediaSession::new().on_connect(MediaSourceId::new(7).unwrap())
    else {
        panic!()
    };
    crate::media_signal::activate(lease);
    mix.engine().leases[0] = Some(lease);
    LOAD_REQUESTS[1].take();
    mix.control(&ControlEvent {
        deck: Some(DeckId::Two),
        control: SemanticControl::Load,
        value: ControlValue::Pressed(true),
    });
    let request = LOAD_REQUESTS[1].take().expect("a load");
    assert_eq!(request.index, 15);
    GATES[1].finish(request.permit);
    publish_library(0, std::vec::Vec::new());
    crate::deck_view::take_library(0);
}

#[test]
fn load_takes_the_track_from_the_stick_the_library_shows() {
    use crate::deck_view::{LibraryRow, clear_shelf, publish_library, select, show_stick};
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    crate::media_signal::reset();
    let mut mix = Mix::new();
    publish_library(0, std::vec![LibraryRow::default(); 5]);
    publish_library(1, std::vec![LibraryRow::default(); 3]);
    let mut leases = [None; 2];
    for (stick, id) in [(0, 7), (1, 8)] {
        let ConnectResult::Accepted(lease) =
            MediaSession::new().on_connect(MediaSourceId::new(id).unwrap())
        else {
            panic!()
        };
        crate::media_signal::activate_source(stick, lease);
        mix.engine().leases[stick] = Some(lease);
        leases[stick] = Some(lease);
    }
    let load = |mix: &mut Mix| {
        mix.control(&ControlEvent {
            deck: Some(DeckId::One),
            control: SemanticControl::Load,
            value: ControlValue::Pressed(true),
        });
        let request = LOAD_REQUESTS[0].take().expect("a load");
        GATES[0].finish(request.permit);
        mix.engine().pending_load[0] = None;
        request
    };
    LOAD_REQUESTS[0].take();
    show_stick(1);
    select(2);
    let request = load(&mut mix);
    assert_eq!((request.source, request.index), (1, 2));
    assert_eq!(Some(request.lease), leases[1]);
    show_stick(0);
    select(4);
    let request = load(&mut mix);
    assert_eq!((request.source, request.index), (0, 4));
    assert_eq!(Some(request.lease), leases[0]);
    // USB 2 pulled: LOAD on its list asks for nothing.
    crate::media_signal::revoke_source(1);
    show_stick(1);
    mix.control(&ControlEvent {
        deck: Some(DeckId::One),
        control: SemanticControl::Load,
        value: ControlValue::Pressed(true),
    });
    assert!(LOAD_REQUESTS[0].take().is_none());
    clear_shelf();
    crate::media_signal::reset();
    for stick in 0..2 {
        publish_library(stick, std::vec::Vec::new());
        crate::deck_view::take_library(stick);
    }
}

#[test]
fn in_the_library_load_opens_a_playlist_and_loads_its_tracks() {
    use crate::deck_view::{
        LIBRARY_OPEN, Level, LibraryRow, Row, SHOW_LIBRARY, SHOW_OVERVIEW, Shelf, ShelfNode,
        clear_shelf, level, publish_library, publish_shelf, selected_row,
    };
    use core::sync::atomic::Ordering;
    use ruzina_media_session::{ConnectResult, MediaSession, MediaSourceId};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    let press = |mix: &mut Mix, deck, control| {
        mix.control(&ControlEvent {
            deck,
            control,
            value: ControlValue::Pressed(true),
        });
    };
    publish_library(0, std::vec![LibraryRow::default(); 3]);
    publish_shelf(
        0,
        Some(Shelf {
            top: std::vec![0],
            nodes: std::vec![ShelfNode {
                name: "Set".into(),
                tracks: std::vec![2, 0],
                ..ShelfNode::default()
            }],
        }),
    );
    let ConnectResult::Accepted(lease) =
        MediaSession::new().on_connect(MediaSourceId::new(7).unwrap())
    else {
        panic!()
    };
    crate::media_signal::activate(lease);
    mix.engine().leases[0] = Some(lease);
    LOAD_REQUESTS[1].take();

    // On another page the knob's press shows the Library as it was, and Shift and the
    // press show its playlists.
    LIBRARY_OPEN.store(false, Ordering::Relaxed);
    SHOW_LIBRARY.store(false, Ordering::Relaxed);
    press(&mut mix, None, SemanticControl::BrowsePress);
    assert!(SHOW_LIBRARY.swap(false, Ordering::Relaxed));
    assert_eq!(level(), Level::All);
    press(&mut mix, None, SemanticControl::ShiftBrowsePress);
    assert!(SHOW_LIBRARY.swap(false, Ordering::Relaxed));
    assert_eq!(level(), Level::Top);
    press(&mut mix, None, SemanticControl::ShiftBrowsePress);
    assert_eq!(level(), Level::Top, "already on the playlists");
    LIBRARY_OPEN.store(true, Ordering::Relaxed);
    // LOAD on a playlist opens it and loads nothing.
    press(&mut mix, Some(DeckId::Two), SemanticControl::Load);
    assert_eq!(level(), Level::Node(0));
    assert!(LOAD_REQUESTS[1].take().is_none());
    // Its first track is catalog track 2.
    assert_eq!(selected_row(), Some(Row::Track(2)));
    SHOW_OVERVIEW.store(false, Ordering::Relaxed);
    press(&mut mix, None, SemanticControl::BrowsePress);
    assert_eq!(
        level(),
        Level::Node(0),
        "the press on a track stays on the level"
    );
    assert!(
        SHOW_OVERVIEW.swap(false, Ordering::Relaxed),
        "and goes back to the Overview"
    );
    press(&mut mix, Some(DeckId::Two), SemanticControl::Load);
    let request = LOAD_REQUESTS[1].take().expect("a load");
    assert_eq!(request.index, 2);
    GATES[1].finish(request.permit);
    press(&mut mix, None, SemanticControl::ShiftBrowsePress);
    press(&mut mix, None, SemanticControl::ShiftBrowsePress);
    assert_eq!(level(), Level::All);

    LIBRARY_OPEN.store(false, Ordering::Relaxed);
    clear_shelf();
    publish_library(0, std::vec::Vec::new());
    crate::deck_view::take_library(0);
}

/// Deck 1 plays a rising 60000-frame source at `rate` (with Master Tempo if asked), then
/// holds Censor for 300 packets: what MAIN carried in the 40 packets before, and during.
fn censor_heard(rate: u32, master_tempo: bool) -> (std::vec::Vec<i16>, std::vec::Vec<i16>) {
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    mix.attach_keylocks();
    SEEK_REQUESTS[0].take();
    SEEK_RESULTS[0].take();
    serve(0);
    RINGS[0].restart_at(rate, 0);
    crate::deck_play::Reader::new().sync(&RINGS[0]);
    let ramp: std::vec::Vec<PcmFrame> = (0..60_000)
        .map(|i: i32| PcmFrame {
            left: (i / 2) as i16,
            right: (i / 2) as i16,
        })
        .collect();
    assert!(RINGS[0].push(&ramp));
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 10,
            bpm_x100: 12_000,
            track_id: [10; 16],
        },
    );
    run(&mut mix, 3);
    let ext = |action, pressed| {
        event(
            SemanticControl::DeckExtAction,
            ControlValue::DeckExtAction(DeckExtActionValue { action, pressed }),
        )
    };
    if master_tempo {
        mix.control(&ext(DeckExtAction::MasterTempo, true));
        mix.control(&ext(DeckExtAction::MasterTempo, false));
        assert!(deck(&mut mix).master_tempo);
    }
    press(&mut mix, SemanticControl::Play, true);
    let mut before = std::vec::Vec::new();
    for _ in 0..400 {
        before.push(run(&mut mix, 1));
    }
    assert_eq!(mix.engine().playing(), [true, false]);
    mix.control(&event(SemanticControl::Shift, ControlValue::Pressed(true)));
    mix.control(&ext(DeckExtAction::Censor, true));
    assert!(deck(&mut mix).censor_active, "deck state");
    assert_eq!(mix.engine().censor(), [true, false], "engine");
    let mut heard = std::vec::Vec::new();
    for packet in 0..300 {
        heard.push(run(&mut mix, 1));
        if packet >= 5 {
            assert_eq!(mix.censoring(), [true, false], "held, packet {packet}");
        }
    }
    mix.control(&ext(DeckExtAction::Censor, false));
    run(&mut mix, 20);
    assert_eq!(mix.censoring(), [false, false]);
    (before.split_off(360), heard)
}

#[test]
fn censor_reaches_the_reader_of_a_playing_deck() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    for (rate, mt) in [(48_000, false), (44_100, false), (44_100, true)] {
        let (before, heard) = censor_heard(rate, mt);
        // Rising before the press, falling from it through the whole hold.
        assert!(
            before.windows(2).all(|pair| pair[1] > pair[0]),
            "{rate} {mt}"
        );
        assert!(
            heard[20..].windows(2).all(|pair| pair[1] < pair[0]),
            "{rate} {mt}: {:?}",
            &heard[..40]
        );
        assert!(heard[20] < before[39], "{rate} {mt}");
    }
}

/// The list deck `deck`'s screen shows, as after the engine's last publish.
fn shown(mix: &mut Mix, deck: DeckId) -> u32 {
    mix.engine().memory_shown(usize::from(deck == DeckId::Two))
}

/// The memory banks waiting for flash, as their cue starts.
fn waiting_memory(mix: &mut Mix) -> std::vec::Vec<std::vec::Vec<u32>> {
    mix.engine()
        .unsaved()
        .filter_map(|save| match save {
            CueSave::Memory(bank) => Some(bank.cues().iter().map(|cue| cue.start_ms).collect()),
            _ => None,
        })
        .collect()
}

/// Both decks on track 31 with its export taken; the export has no memory cues.
fn same_track_on_both(mix: &mut Mix) {
    attach_ring(0);
    attach_ring(1);
    load_with_grid(mix, DeckId::One, 31);
    load_with_grid(mix, DeckId::Two, 31);
    run_fed(mix, 3);
}

#[test]
fn memory_cues_stored_on_both_decks_of_one_track_keep_both() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    mix.engine().loop_ms[1] = Some((2_000, 2_500));
    assert!(store(&mut mix, DeckId::One));
    assert!(store(&mut mix, DeckId::Two));
    assert_eq!(waiting_memory(&mut mix), [[1_000, 2_000]]);
    // Each deck lists both, and its screen hears of it.
    for i in 0..2 {
        assert_eq!(mix.engine().memory_count(i), 2);
    }
    mix.engine().publish_memory_lists();
    for deck in 0..2 {
        let list = crate::deck_view::take_memory(deck).expect("published");
        assert_eq!(list.own.map(|bank| bank.cues().len()), Some(2));
    }
    // RESET on one deck brings the export back on both.
    assert!(reset(&mut mix, DeckId::Two));
    assert_eq!(mix.engine().memory_count(0), 0);
    assert_eq!(mix.engine().memory_count(1), 0);
}

#[test]
fn hot_cues_set_on_both_decks_of_one_track_keep_both() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    for (deck, pad) in [(DeckId::One, 0), (DeckId::Two, 3)] {
        for pressed in [true, false] {
            let mut action = hot_cue_pad(pad, pressed);
            action.deck = Some(deck);
            mix.control(&action);
        }
    }
    let saved = mix
        .engine()
        .hot_cues_for_load(MediaTrackId([31; 16]))
        .unwrap();
    assert_eq!(saved.exists_mask(), 0b1001);
    // Deck 1's pads show deck 2's cue too.
    assert_eq!(mix.engine().hot_cue_masks(), [0b1001, 0b1001]);
}

#[test]
fn a_memory_edit_waits_for_the_loaded_tracks_export() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    load_with_grid(&mut mix, DeckId::One, 31);
    // The load commits in the fill before the USB task takes the grid.
    let mut arriving = mix.engine().grids[0].take().unwrap();
    arriving.memory = [(3_000, None)].into();
    run_fed(&mut mix, 3);
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    assert!(!store(&mut mix, DeckId::One), "the export is not here yet");
    // Another stick's track at the same catalog index is not this track's export.
    mix.engine().grids[0] = Some(Box::new(Grid {
        serial: 99,
        index: arriving.index,
        beats: Box::new([]),
        memory: arriving.memory.clone(),
    }));
    assert!(!store(&mut mix, DeckId::One));
    // With its export, STORE keeps the export's cue as well.
    mix.engine().grids[0] = Some(arriving);
    assert!(store(&mut mix, DeckId::One));
    let cues: std::vec::Vec<_> = (0..16)
        .map_while(|n| mix.engine().memory_cue(0, n))
        .collect();
    assert_eq!(cues, [(1_000, Some(1_500)), (3_000, None)]);
}

#[test]
fn a_memory_edit_tapped_on_a_replaced_list_does_nothing() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    load_with_grid(&mut mix, DeckId::One, 31);
    mix.engine().grids[0].as_mut().unwrap().memory = [(3_000, None), (6_000, None)].into();
    run_fed(&mut mix, 3);
    let before = shown(&mut mix, DeckId::One);
    // The list changes under the tap: STORE adds a cue at 1 s, first in the list.
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    assert!(mix.engine().memory_store(DeckId::One, before));
    // Row 0 was 3 s on the list tapped; now it would be 1 s.
    assert!(!mix.engine().memory_delete(DeckId::One, 0, before));
    assert!(
        !mix.engine().memory_reset(DeckId::One, before ^ 1),
        "another track"
    );
    assert_eq!(mix.engine().memory_count(0), 3);
    // On the list as it is now, the same tap deletes.
    assert!(delete(&mut mix, DeckId::One, 0));
    assert_eq!(mix.engine().memory_cue(0, 0), Some((3_000, None)));
    // A new track: a tap on the old track's list leaves it alone.
    let old = shown(&mut mix, DeckId::One);
    load_with_grid(&mut mix, DeckId::One, 32);
    run_fed(&mut mix, 3);
    assert!(!mix.engine().memory_reset(DeckId::One, old));
}

/// STORE, RESET and DELETE tapped on the list the screen shows now.
fn store(mix: &mut Mix, deck: DeckId) -> bool {
    let shown = shown(mix, deck);
    mix.engine().memory_store(deck, shown)
}
fn reset(mix: &mut Mix, deck: DeckId) -> bool {
    let shown = shown(mix, deck);
    mix.engine().memory_reset(deck, shown)
}
fn delete(mix: &mut Mix, deck: DeckId, row: usize) -> bool {
    let shown = shown(mix, deck);
    mix.engine().memory_delete(deck, row, shown)
}

#[test]
fn an_edit_where_flash_could_not_be_read_stays_off_flash_and_flash_keeps_its_cues() {
    // From the review of main f68993c: flash held pad A, the load could not read it,
    // and pad D was set; flash must still hold A once it works again.
    use crate::deck_transport::{HOT_CUE_SAVES, HOT_CUE_STORE_UP, UNREAD_HOT, UNREAD_MEMORY};
    use core::sync::atomic::Ordering::Relaxed;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([33; 16]);
    let mut original = HotCueBank::empty(id);
    assert!(original.set_single(0, 1_000));
    let mut mix = mix_with_cues(33, HotCueBank::empty(id), None);
    let fixture = LoadFixture {
        ready: true,
        index: 33,
        bpm_x100: 12_000,
        track_id: [33; 16],
    };
    // The journal is down: the load's read leaves both kinds unknown.
    HOT_CUE_STORE_UP.store(false, core::sync::atomic::Ordering::Release);
    post_load_read(
        &mut mix,
        fixture,
        HotCueBank::empty(id),
        None,
        None,
        UNREAD_HOT | UNREAD_MEMORY,
    );
    run(&mut mix, 3);
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    assert_eq!(mix.engine().hot_cue_masks()[0], 0b1000, "the deck has it");
    // The journal opens again: the edit is not offered, and the screen says so.
    HOT_CUE_STORE_UP.store(true, core::sync::atomic::Ordering::Release);
    mix.engine().flush_hot_cues();
    assert!(HOT_CUE_SAVES.take().is_none(), "a bank without pad A");
    assert_eq!(crate::deck_view::HOT_CUES_UNREAD.load(Relaxed), 1);
    assert_eq!(crate::deck_view::HOT_CUES_UNSAVED.load(Relaxed), 0);
    // Loaded again with flash read: flash's pad A, and nothing left unsaved.
    post_load_read(
        &mut mix,
        fixture,
        HotCueBank::empty(id),
        Some(original),
        None,
        0,
    );
    run(&mut mix, 3);
    mix.engine().flush_hot_cues();
    assert_eq!(mix.engine().hot_cue_masks()[0], 1);
    assert_eq!(crate::deck_view::HOT_CUES_UNREAD.load(Relaxed), 0);
    // An edit now goes to flash.
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    mix.engine().flush_hot_cues();
    assert_eq!(
        HOT_CUE_SAVES.take().expect("offered").hot().exists_mask(),
        0b1001
    );
    save_done();
    mix.engine().flush_hot_cues();
}

#[test]
fn a_memory_edit_where_flash_could_not_be_read_stays_on_the_decks() {
    use crate::deck_transport::UNREAD_MEMORY;
    use core::sync::atomic::Ordering::Relaxed;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    for i in 0..2 {
        mix.engine().cues_unread[i] = UNREAD_MEMORY;
    }
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    assert!(store(&mut mix, DeckId::One));
    assert!(reset(&mut mix, DeckId::Two));
    assert_eq!(mix.engine().unsaved().count(), 0, "nothing goes to flash");
    mix.engine().flush_hot_cues();
    assert_eq!(
        crate::deck_view::HOT_CUES_UNREAD.load(Relaxed),
        1,
        "one track on both decks"
    );
}

#[test]
fn an_unsaved_edit_goes_with_the_stick_its_track_was_on() {
    use crate::deck_transport::UNREAD_MEMORY;
    use core::sync::atomic::Ordering::Relaxed;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    for i in 0..2 {
        mix.engine().cues_unread[i] = UNREAD_MEMORY;
    }
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    assert!(store(&mut mix, DeckId::One));
    mix.engine().flush_hot_cues();
    assert_eq!(crate::deck_view::HOT_CUES_UNREAD.load(Relaxed), 1);
    // The stick is pulled out: both decks empty, and the Settings page counts nothing.
    let lease = mix.engine().source[0].expect("loaded").lease;
    mix.engine().media_gone(lease);
    assert_eq!(mix.engine().loaded, [false, false]);
    mix.engine().flush_hot_cues();
    assert_eq!(crate::deck_view::HOT_CUES_UNREAD.load(Relaxed), 0);
}

#[test]
fn a_late_load_of_a_track_on_the_other_deck_takes_that_decks_cues() {
    // From the review of main f68993c: deck 2's load read flash before deck 1's pad A
    // was saved, and came to the engine after.
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut mix = mix_with_cues(31, HotCueBank::empty(id), None);
    load_with_grid(&mut mix, DeckId::Two, 31);
    let pending = LOAD_RESULTS[1].take().unwrap();
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    mix.engine().flush_hot_cues();
    assert_eq!(
        crate::deck_transport::HOT_CUE_SAVES
            .take()
            .unwrap()
            .hot()
            .exists_mask(),
        1
    );
    save_done();
    mix.engine().flush_hot_cues();
    LOAD_RESULTS[1].put(pending).unwrap();
    run_fed(&mut mix, 3);
    assert_eq!(mix.engine().hot_cue_masks(), [1, 1], "deck 2 has pad A");
    for pressed in [true, false] {
        let mut action = hot_cue_pad(3, pressed);
        action.deck = Some(DeckId::Two);
        mix.control(&action);
    }
    assert_eq!(
        mix.engine().hot_cues_for_load(id).unwrap().exists_mask(),
        0b1001
    );
}

#[test]
fn a_track_flash_could_not_read_takes_a_later_read_on_the_other_deck() {
    // From Codex on #236: deck 1 loaded the track with the journal down and edited
    // nothing; deck 2's load, with flash read, gives both decks flash's cues.
    use crate::deck_transport::{HOT_CUE_SAVES, UNREAD_HOT, UNREAD_MEMORY};
    use core::sync::atomic::Ordering::Relaxed;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut stored = HotCueBank::empty(id);
    assert!(stored.set_single(0, 1_000));
    let mut memory = MemoryCueBank::empty(id);
    memory
        .put(MemoryCue {
            start_ms: 2_000,
            end_ms: None,
        })
        .unwrap();
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    // Deck 2 leaves the track; deck 1 loads it again with the journal down.
    load_with_grid(&mut mix, DeckId::Two, 32);
    run_fed(&mut mix, 3);
    attach_ring(0);
    post_load_read(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 31,
            bpm_x100: 12_000,
            track_id: [31; 16],
        },
        HotCueBank::empty(id),
        None,
        None,
        UNREAD_HOT | UNREAD_MEMORY,
    );
    run_fed(&mut mix, 3);
    // Deck 2 loads the track again, with flash read.
    assert_eq!(mix.engine().cues_unread, [UNREAD_HOT | UNREAD_MEMORY, 0]);
    assert!(mix.engine().request_load(DeckId::Two, 31));
    let request = LOAD_REQUESTS[1].take().unwrap();
    GATES[1].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[1]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: Some(stored),
            persisted_memory: Some(memory),
            unread: 0,
            serial: 31,
            request,
            ready: true,
            bpm_x100: 12_000,
            track_id: [31; 16],
        })
        .unwrap();
    run_fed(&mut mix, 3);
    assert_eq!(mix.engine().hot_cue_masks(), [1, 1]);
    assert_eq!(mix.engine().cues_unread, [0, 0]);
    assert_eq!(mix.engine().memory_count(0), 1);
    // Deck 1's edit now goes to flash with pad A.
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    mix.engine().flush_hot_cues();
    assert_eq!(
        HOT_CUE_SAVES.take().expect("offered").hot().exists_mask(),
        0b1001
    );
    save_done();
    mix.engine().flush_hot_cues();
    assert_eq!(crate::deck_view::HOT_CUES_UNREAD.load(Relaxed), 0);
}

#[test]
fn an_edit_where_flash_could_not_be_read_wins_over_a_later_read_on_the_other_deck() {
    use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut stored = HotCueBank::empty(id);
    assert!(stored.set_single(0, 1_000));
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    for i in 0..2 {
        mix.engine().cues_unread[i] = UNREAD_HOT | UNREAD_MEMORY;
    }
    // Deck 1 sets pad D while flash is unknown.
    mix.control(&hot_cue_pad(3, true));
    mix.control(&hot_cue_pad(3, false));
    // Deck 2 loads the track again with flash read: it keeps deck 1's edit.
    assert!(mix.engine().request_load(DeckId::Two, 31));
    let request = LOAD_REQUESTS[1].take().unwrap();
    GATES[1].begin_replacement(request.permit).unwrap();
    LOAD_RESULTS[1]
        .put(LoadResult {
            source_cues: NO_CUES,
            persisted_cues: Some(stored),
            persisted_memory: None,
            unread: 0,
            serial: 31,
            request,
            ready: true,
            bpm_x100: 12_000,
            track_id: [31; 16],
        })
        .unwrap();
    run_fed(&mut mix, 3);
    assert_eq!(mix.engine().hot_cue_masks(), [0b1000, 0b1000]);
    assert_eq!(mix.engine().cues_unread[1] & UNREAD_HOT, UNREAD_HOT);
    assert_eq!(mix.engine().unread_edited[1], UNREAD_HOT);
    // Memory cues: deck 1 did not edit them, so this read fills them in on both.
    assert_eq!(mix.engine().cues_unread, [UNREAD_HOT, UNREAD_HOT]);
}

#[test]
fn another_loads_grid_cannot_supply_sync_or_quantize() {
    // From the review of main f68993c: the grid left from an older load of the same
    // catalogue index is not this load's.
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    load_with_grid(&mut mix, DeckId::One, 31);
    run_fed(&mut mix, 3);
    assert!(mix.engine().grid(0).is_some());
    let foreign = mix.engine().grids[0].as_mut().unwrap();
    foreign.serial = 32;
    assert!(!foreign.beats.is_empty());
    assert!(mix.engine().exported_memory(0).is_none());
    assert!(mix.engine().grid(0).is_none());
}

#[cfg(feature = "slint-ui")]
#[test]
fn a_new_track_on_the_screen_edits_no_memory_cue_until_its_list_comes() {
    // From the review of main f68993c: the screen drew the new track before its list
    // came, and a DELETE tapped then carried the old track's key.
    use crate::deck_view as view;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    load_with_grid(&mut mix, DeckId::One, 31);
    mix.engine().grids[0].as_mut().unwrap().memory = [(1_000, None)].into();
    run_fed(&mut mix, 3);
    mix.engine().loop_ms[0] = Some((2_000, 2_500));
    assert!(store(&mut mix, DeckId::One));
    view::show_memory_key(0, shown(&mut mix, DeckId::One));
    load_with_grid(&mut mix, DeckId::One, 32);
    let next = LOAD_RESULTS[0].take().unwrap();
    // The new track's view comes; its list and its load result have not.
    view::show_track(0, Some(next.serial));
    let tagged = view::shown_memory_key(0);
    assert_eq!(tagged, view::NO_MEMORY_LIST);
    assert!(!mix.engine().memory_delete(DeckId::One, 0, tagged));
    assert!(!mix.engine().memory_store(DeckId::One, tagged));
    assert!(!mix.engine().memory_reset(DeckId::One, tagged));
    assert_eq!(mix.engine().memory_count(0), 2, "the old track keeps both");
    LOAD_RESULTS[0].put(next).unwrap();
    run_fed(&mut mix, 3);
}

#[test]
fn no_list_key_is_never_a_lists() {
    use crate::deck_view::{NO_MEMORY_LIST, memory_key};
    for serial in [0, 1, 0x1fff, 0x2000, u32::MAX] {
        for revision in 0..=u8::MAX {
            assert_ne!(memory_key(serial, revision), NO_MEMORY_LIST);
        }
    }
    // A revision and the next always differ, across the wrap too.
    for revision in 0..=u8::MAX {
        assert_ne!(
            memory_key(1, revision),
            memory_key(1, revision.wrapping_add(1))
        );
    }
}

#[cfg(feature = "slint-ui")]
#[test]
fn a_late_touch_cannot_delete_a_hot_cue_or_call_a_memory_cue_on_the_next_track() {
    // From the review of main f68993c: a Shift-pad tap queued for track A, taken after
    // track B's load.
    use crate::controller_midi::touch_events;
    use crate::deck_view::{TouchControl, TouchQueue};
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let bank = |track: u8| {
        let mut b = HotCueBank::empty(MediaTrackId([track; 16]));
        assert!(b.set_single(3, 5_000));
        b
    };
    let mut mix = mix_with_cues(35, NO_CUES, Some(bank(35)));
    let touches = TouchQueue::new();
    for down in [true, false] {
        assert!(touches.push(
            0,
            TouchControl::HotCue {
                pad: 3,
                delete: true,
                down,
                serial: 35,
            }
        ));
    }
    assert!(touches.push(
        0,
        TouchControl::Memory {
            n: 0,
            shown: crate::deck_view::memory_key(35, 0)
        }
    ));
    post_load_with_cues(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 36,
            bpm_x100: 12_000,
            track_id: [36; 16],
        },
        NO_CUES,
        Some(bank(36)),
    );
    run(&mut mix, 3);
    SEEK_REQUESTS[0].take();
    let mut taken = 0;
    while let Some((deck, control)) = touches.pop() {
        if !mix.engine().takes_touch(deck, control) {
            continue;
        }
        taken += 1;
        let fx = mix.engine().fx_view();
        for event in touch_events(deck, control, fx).into_iter().flatten() {
            mix.control(&event);
        }
    }
    assert_eq!(taken, 1, "only the pad's release");
    assert_eq!(
        mix.engine().hot_cue_masks()[0],
        0b1000,
        "track B keeps pad D"
    );
    assert!(SEEK_REQUESTS[0].take().is_none(), "no memory cue called");
    // A tap for the track the deck has goes.
    let now = TouchControl::HotCue {
        pad: 3,
        delete: true,
        down: true,
        serial: 36,
    };
    assert!(mix.engine().takes_touch(0, now));
}

#[test]
fn same_deck_reload_keeps_a_bank_acknowledged_after_the_read() {
    use crate::deck_transport::HOT_CUE_SAVES;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut mix = mix_with_cues(31, HotCueBank::empty(id), None);
    mix.control(&hot_cue_pad(0, true));
    mix.control(&hot_cue_pad(0, false));
    mix.engine().flush_hot_cues();
    // The producer passed its save check, then completed the reload with the old bank.
    post_load_with_cues(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 31,
            bpm_x100: 12_000,
            track_id: id.0,
        },
        NO_CUES,
        None,
    );
    let pending = LOAD_RESULTS[0].take().unwrap();
    // The next producer turn saves before handing over the completed load.
    mix.tick();
    let first = HOT_CUE_SAVES.take().unwrap();
    assert_eq!(first.hot().exists_mask(), 1);
    save_done();
    mix.engine().flush_hot_cues();
    assert_eq!(mix.engine().unsaved().count(), 0);
    LOAD_RESULTS[0]
        .put(LoadResult {
            serial: 32,
            ..pending
        })
        .unwrap();
    mix.tick();
    for pressed in [true, false] {
        mix.control(&hot_cue_pad(3, pressed));
    }
    mix.engine().flush_hot_cues();
    let saved = HOT_CUE_SAVES.take().unwrap().hot();
    assert_eq!(
        saved.exists_mask(),
        0b1001,
        "the next flash write must keep A and D"
    );
    #[cfg(feature = "idf-deck-engine")]
    crate::idf_media_bridge::check_journal_reopen(&[first, CueSave::Hot(saved)]);
    save_done();
    mix.engine().flush_hot_cues();
    assert!(mix.engine().saved_for_load.is_none());
}

#[test]
fn a_newer_edit_waits_only_for_the_original_load_permits() {
    use crate::deck_transport::HOT_CUE_SAVES;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut mix = mix_with_cues(31, NO_CUES, None);
    let engine = mix.engine();
    let mut bank = HotCueBank::empty(id);
    assert!(bank.set_single(0, 1000));
    engine.persist(CueSave::Hot(bank));
    engine.flush_hot_cues();
    assert_eq!(HOT_CUE_SAVES.take(), Some(CueSave::Hot(bank)));
    for deck in DECKS {
        assert!(engine.request_load(deck, 31));
    }
    save_done();
    engine.flush_hot_cues();
    assert_eq!(engine.hot_cues_for_load(id), Some(bank));
    assert!(bank.set_single(1, 2000));
    engine.persist(CueSave::Hot(bank));
    assert_eq!(engine.hot_cues_for_load(id), Some(bank));
    let cancel = |engine: &mut Engine, i: usize| {
        let request = LOAD_REQUESTS[i].take().unwrap();
        assert_eq!(GATES[i].claim_for_transport(), DeckClaim::CancelledLoad);
        assert_eq!(engine.pending_load[i].take(), Some(request.permit));
    };
    cancel(engine, 0);
    engine.flush_hot_cues();
    assert!(HOT_CUE_SAVES.take().is_none());
    assert!(engine.request_load(DeckId::One, 32));
    cancel(engine, 1);
    engine.flush_hot_cues();
    assert_eq!(HOT_CUE_SAVES.take(), Some(CueSave::Hot(bank)));
    cancel(engine, 0);
    save_done();
    engine.flush_hot_cues();
    assert!(engine.saved_for_load.is_none());
}

#[test]
fn same_deck_reload_keeps_a_saved_deletion_memory_store_and_reset() {
    use crate::deck_transport::HOT_CUE_SAVES;
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let id = MediaTrackId([31; 16]);
    let mut source = HotCueBank::empty(id);
    assert!(source.set_single(0, 3_000));
    let mut mix = mix_with_cues(31, source, None);
    let reload = |mix: &mut Mix, old_memory, expected: CueSave| {
        mix.engine().flush_hot_cues();
        post_load_with_memory(
            mix,
            LoadFixture {
                ready: true,
                index: 31,
                bpm_x100: 12_000,
                track_id: id.0,
            },
            source,
            None,
            old_memory,
        );
        assert_eq!(HOT_CUE_SAVES.take(), Some(expected));
        save_done();
        mix.engine().flush_hot_cues();
        mix.tick();
        mix.engine().flush_hot_cues();
        assert!(mix.engine().saved_for_load.is_none());
    };

    let mut clear = hot_cue_pad(0, true);
    if let ControlValue::PadAction(ref mut pad) = clear.value {
        pad.shifted = true;
    }
    mix.control(&clear);
    mix.control(&hot_cue_pad(0, false));
    let mut deleted = HotCueBank::empty(id);
    assert!(deleted.clear(0));
    reload(&mut mix, None, CueSave::Hot(deleted));
    assert_eq!(mix.engine().hot_cue_masks()[0], 0);

    let mut memory = MemoryCueBank::empty(id);
    memory
        .put(MemoryCue {
            start_ms: 2_000,
            end_ms: None,
        })
        .unwrap();
    mix.engine().keep_memory(memory);
    reload(&mut mix, None, CueSave::Memory(memory));
    assert_eq!(mix.engine().memory_own[0], Some(memory));
    assert!(reset(&mut mix, DeckId::One));
    reload(&mut mix, Some(memory), CueSave::MemoryReset(id));
    assert_eq!(mix.engine().memory_own[0], None);
    #[cfg(feature = "idf-deck-engine")]
    crate::idf_media_bridge::check_journal_reopen(&[
        CueSave::Hot(deleted),
        CueSave::Memory(memory),
        CueSave::MemoryReset(id),
    ]);
}

#[cfg(feature = "slint-ui")]
#[test]
fn review_0d5e_recall_must_not_jump_to_a_different_row() {
    use crate::controller_midi::touch_events;
    use crate::deck_view::{TouchControl, TouchQueue};
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    load_with_grid(&mut mix, DeckId::One, 31);
    mix.engine().grids[0].as_mut().unwrap().memory = [(3_000, None), (6_000, None)].into();
    run_fed(&mut mix, 3);
    SEEK_REQUESTS[0].take();
    let before = shown(&mut mix, DeckId::One);
    let touches = TouchQueue::new();
    assert!(touches.push(
        0,
        TouchControl::MemoryDelete {
            row: 0,
            shown: before
        }
    ));
    assert!(touches.push(
        0,
        TouchControl::Memory {
            n: 0,
            shown: before
        }
    ));
    while let Some((deck, control)) = touches.pop() {
        if let TouchControl::MemoryDelete { row, shown } = control {
            assert!(mix.engine().memory_delete(DeckId::One, row.into(), shown));
        } else if mix.engine().takes_touch(deck, control) {
            let fx = mix.engine().fx_view();
            for event in touch_events(deck, control, fx).into_iter().flatten() {
                mix.control(&event);
            }
        }
    }
    assert_eq!(take_seek(), None, "the only row tapped was at 3000 ms");
    let current = shown(&mut mix, DeckId::One);
    assert!(mix.engine().takes_touch(
        0,
        TouchControl::Memory {
            n: 0,
            shown: current
        }
    ));
}

#[cfg(feature = "slint-ui")]
#[test]
fn review_0d5e_queued_screen_load_must_not_follow_a_later_selection() {
    use crate::deck_view::{self as view, LibraryRow, TouchControl, TouchQueue};
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = mix_with_cues(31, NO_CUES, None);
    view::clear_shelf();
    view::show_stick(0);
    view::publish_library(0, std::vec![LibraryRow::default(); 5]);
    view::publish_view(0, view::Level::All, None, 1);
    let queue = TouchQueue::new();
    let target = || view::ShownLoad {
        stick: 0,
        revision: view::take_library(0).unwrap().revision,
        row: view::selected_row().unwrap(),
    };
    let stale = target();
    view::show_stick(1);
    mix.engine().load_shown(DeckId::One, stale);
    assert!(LOAD_REQUESTS[0].take().is_none());
    view::show_stick(0);
    view::publish_library(0, std::vec![LibraryRow::default(); 5]);
    mix.engine().load_shown(DeckId::One, stale);
    assert!(LOAD_REQUESTS[0].take().is_none());
    assert!(queue.push(0, TouchControl::Load(target())));
    view::select(4);
    let Some((0, TouchControl::Load(load))) = queue.pop() else {
        panic!()
    };
    mix.engine().load_shown(DeckId::One, load);
    let admitted = LOAD_REQUESTS[0].take().map(|request| {
        GATES[0].finish(request.permit);
        request.index
    });
    view::publish_library(0, std::vec::Vec::new());
    view::take_library(0);
    assert!(admitted == Some(1), "asked for 1, admitted {admitted:?}");
}

#[test]
fn review_0d5e_reset_must_not_discard_a_newer_list() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    attach_ring(0);
    attach_ring(1);
    let mut mix = Mix::new();
    same_track_on_both(&mut mix);
    mix.engine().loop_ms[0] = Some((1_000, 1_500));
    assert!(store(&mut mix, DeckId::One));
    let before = shown(&mut mix, DeckId::One);
    mix.engine().loop_ms[1] = Some((2_000, 2_500));
    assert!(store(&mut mix, DeckId::Two));
    assert_ne!(before, shown(&mut mix, DeckId::One));
    assert!(
        !mix.engine().memory_reset(DeckId::One, before),
        "stale reset discarded the peer edit"
    );
    let current = shown(&mut mix, DeckId::One);
    assert!(mix.engine().memory_reset(DeckId::One, current));
}

#[cfg(feature = "web-remote")]
#[test]
fn review_0d5e_web_pad_must_not_edit_the_next_song() {
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mix = mix_with_cues(31, NO_CUES, None);
    while crate::deck_view::WEB_EVENTS.pop().is_some() {}
    crate::web_remote::service(&mut mix);
    use crate::web_remote::tests::post;
    let before = mix.engine().load_generation(DeckId::One);
    let query = "action=hot_cue&deck=1&value=4";
    let stamped = std::format!("{query}&generation={before}");
    assert!(post(query).starts_with("HTTP/1.1 200"));
    assert!(post(&stamped).starts_with("HTTP/1.1 200"));
    // The audio fill commits the replacement before the next USB control service.
    post_load(
        &mut mix,
        LoadFixture {
            ready: true,
            index: 32,
            bpm_x100: 12_000,
            track_id: [32; 16],
        },
    );
    mix.tick();
    assert_eq!(mix.engine().hot_cue_masks()[0], 0);
    crate::web_remote::service(&mut mix);
    assert_eq!(
        mix.engine().hot_cue_masks()[0],
        0,
        "web HOT 4 on A created a cue on B"
    );
    assert!(post(&stamped).starts_with("HTTP/1.1 409"));
    let after = mix.engine().load_generation(DeckId::One);
    assert!(post(&std::format!("{query}&generation={after}")).starts_with("HTTP/1.1 200"));
    crate::web_remote::service(&mut mix);
    assert_eq!(mix.engine().hot_cue_masks()[0], 8);
}

#[cfg(feature = "web-remote")]
#[test]
fn web_hot_cue_on_deck_two_does_not_jump_after_reloading_the_same_index() {
    use crate::web_remote::{service, tests::post};
    let _guard = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    while crate::deck_view::WEB_EVENTS.pop().is_some() {}
    let mut mix = mix_with_cues(31, NO_CUES, None);
    let load = |mix: &mut Mix| {
        load_with_grid(mix, DeckId::Two, 32);
        let mut result = LOAD_RESULTS[1].take().unwrap();
        let mut bank = HotCueBank::empty(MediaTrackId(result.track_id));
        assert!(bank.set_single(3, 5_000));
        result.persisted_cues = Some(bank);
        LOAD_RESULTS[1].put(result).unwrap();
        run_fed(mix, 3);
        assert_eq!(mix.engine().hot_cue_masks(), [0, 8]);
    };
    let tap = |generation| {
        post(&std::format!(
            "action=hot_cue&deck=2&value=4&generation={generation}"
        ))
    };
    load(&mut mix);
    service(&mut mix);
    let old = mix.engine().load_generation(DeckId::Two);
    assert!(tap(old).starts_with("HTTP/1.1 200"));
    load(&mut mix);
    SEEK_REQUESTS[1].take();
    service(&mut mix);
    assert!(SEEK_REQUESTS[1].take().is_none());
    let current = mix.engine().load_generation(DeckId::Two);
    assert_ne!(old, current);
    assert!(tap(current).starts_with("HTTP/1.1 200"));
    service(&mut mix);
    assert_eq!(SEEK_REQUESTS[1].take().unwrap().target_ms, 5_000);
    assert!(SEEK_REQUESTS[0].take().is_none());
}

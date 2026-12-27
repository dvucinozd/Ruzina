use super::*;
use ruzina_controller_core::SemanticControl;
use std::string::String;
use std::sync::Mutex;
use std::vec;
use std::vec::Vec;

/// `(deck, control, kind, value, name)` as delivered to the C bridge.
type Delivered = (u32, u32, u32, i32, String);

static EVENTS: Mutex<Vec<Delivered>> = Mutex::new(Vec::new());
static UI: Mutex<Vec<(u32, u32, i32)>> = Mutex::new(Vec::new());

#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_midi_ui(action: u32, deck: u32, value: i32) {
    UI.lock().unwrap().push((action, deck, value));
}

#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_midi_event(
    deck: u32,
    control: u32,
    kind: u32,
    value: i32,
    _max: u32,
    name: *const u8,
    name_len: u32,
) {
    // SAFETY: the test bridge reads the lent name within the call.
    let name = unsafe { core::slice::from_raw_parts(name, name_len as usize) };
    EVENTS.lock().unwrap().push((
        deck,
        control,
        kind,
        value,
        String::from_utf8(name.to_vec()).unwrap(),
    ));
}

fn ingest(bytes: &[u8]) -> i32 {
    // SAFETY: `bytes` outlives the call.
    unsafe { ruzina_legacy_midi_ingest(bytes.as_ptr(), bytes.len() as u32) }
}

fn take_out(capacity: usize) -> Vec<[u8; 4]> {
    let mut buffer = vec![0u8; capacity];
    // SAFETY: `buffer` has `capacity` writable bytes for the call.
    let len = unsafe { ruzina_legacy_midi_take_out(buffer.as_mut_ptr(), capacity as u32) } as usize;
    assert_eq!(len % 4, 0);
    buffer[..len]
        .chunks_exact(4)
        .map(|p| [p[0], p[1], p[2], p[3]])
        .collect()
}

#[cfg(feature = "deck-engine")]
#[test]
fn the_flx4_sampler_button_and_pads_become_semantic_events() {
    use ruzina_controller_core::{PadAction, PadMode};
    let pad = |pad, shifted, pressed| {
        Some(ControlValue::PadAction(PadAction {
            pad,
            mode: PadMode::Sampler,
            shifted,
            pressed,
        }))
    };
    let value = |packet| sampler_event(packet).map(|event| event.value);
    let deck = |packet| sampler_event(packet).and_then(|event| event.deck);
    // The button on each deck's channel, down and up.
    let button = sampler_event([0x09, 0x91, 0x22, 0x7f]).unwrap();
    assert_eq!(
        (button.deck, button.control, button.value),
        (
            Some(DeckId::Two),
            SemanticControl::PadModeSampler,
            ControlValue::Pressed(true)
        )
    );
    assert_eq!(
        value([0x09, 0x90, 0x22, 0x00]),
        Some(ControlValue::Pressed(false))
    );
    // The pads on deck 1, with and without Shift, and deck 2's; a note off is a release.
    assert_eq!(value([0x09, 0x97, 0x30, 0x7f]), pad(0, false, true));
    assert_eq!(deck([0x09, 0x97, 0x30, 0x7f]), Some(DeckId::One));
    assert_eq!(value([0x09, 0x98, 0x37, 0x7f]), pad(7, true, true));
    assert_eq!(deck([0x09, 0x99, 0x33, 0x7f]), Some(DeckId::Two));
    assert_eq!(value([0x09, 0x9a, 0x31, 0x7f]), pad(1, true, true));
    assert_eq!(value([0x08, 0x87, 0x32, 0x40]), pad(2, false, false));
    // Other pad modes, other notes and other messages are the profile's.
    for packet in [
        [0x09, 0x97, 0x00, 0x7f],
        [0x09, 0x97, 0x38, 0x7f],
        [0x09, 0x92, 0x22, 0x7f],
        [0x0b, 0xb0, 0x22, 0x7f],
        [0x09, 0x90, 0x0b, 0x7f],
    ] {
        assert_eq!(sampler_event(packet), None, "{packet:x?}");
    }
}

// One test: the session is a single process-wide static, as on the device.
#[test]
fn flx4_play_presses_reach_the_semantic_session() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(ruzina_legacy_midi_bind(0x1234, 0x0045), 0);
    assert_eq!(ingest(&[0x09, 0x90, 0x0b, 0x7f]), -1);

    assert_eq!(ruzina_legacy_midi_bind(0x2b73, 0x0045), 1);
    EVENTS.lock().unwrap().clear();
    // USB-MIDI CIN 9 (note on): deck 1 play press, deck 2 play press, then
    // deck 1 play release, in one Bulk-IN payload.
    let delivered = ingest(&[
        0x09, 0x90, 0x0b, 0x7f, //
        0x09, 0x91, 0x0b, 0x7f, //
        0x09, 0x90, 0x0b, 0x00,
    ]);
    assert!(delivered >= 2);
    let events = EVENTS.lock().unwrap().clone();
    let play = SemanticControl::Play as u32;
    assert!(events.contains(&(1, play, kind::PRESSED, 1, "Play".into())));
    assert!(events.contains(&(2, play, kind::PRESSED, 1, "Play".into())));

    // The echo latched both decks' Play LEDs on (the deck 1 release does not
    // toggle): note-on 0x90/0x91 0x0B with a non-zero value, CIN 9, cable 0.
    // With the deck engine, Play on an empty deck is refused: the first LED
    // sync sends them off.
    // The first sync also clears the SAMPLER pads' LEDs.
    let out = take_out(1024);
    let engine = cfg!(feature = "deck-engine");
    let lit = |status: u8| {
        out.iter()
            .rev()
            .find(|p| p[1] == status && p[2] == 0x0b)
            .map(|p| (p[0], p[3]))
    };
    if engine {
        assert_eq!((lit(0x90), lit(0x91)), (Some((0x09, 0)), Some((0x09, 0))));
    } else {
        assert!(matches!(lit(0x90), Some((0x09, value)) if value != 0));
        assert!(matches!(lit(0x91), Some((0x09, value)) if value != 0));
    }
    assert!(take_out(512).is_empty());

    // A second deck 1 press turns its Play LED off; Cue follows the hold.
    ingest(&[
        0x09, 0x90, 0x0b, 0x7f, 0x09, 0x90, 0x0c, 0x7f, 0x09, 0x90, 0x0c, 0x00,
    ]);
    let out = take_out(512);
    let deck1 = |data1: u8| {
        out.iter()
            .filter(|p| p[1] == 0x90 && p[2] == data1)
            .map(|p| p[3])
            .collect::<Vec<_>>()
    };
    assert_eq!(deck1(0x0b).last(), if engine { None } else { Some(&0) });
    let cue = deck1(0x0c);
    assert_eq!(cue.len(), 2);
    assert!(cue[0] != 0 && cue[1] == 0);

    // The lamp test emits every profile output; a small buffer drains in parts.
    ruzina_legacy_midi_lamp(1);
    let first = take_out(16);
    assert_eq!(first.len(), 4);
    let rest = [take_out(512), take_out(512)].concat();
    // 129 FLX4 outputs: more than one 512-byte Bulk-OUT.
    assert_eq!(first.len() + rest.len(), 129);
    assert!(first.iter().chain(&rest).all(|p| p[0] == p[1] >> 4));
    assert_eq!(ruzina_legacy_midi_out_overflow(), 0);

    // The lamp test owns the LEDs. Its end clears them all, and the next sync
    // restores what they showed, or the active pad mode stays dark.
    #[cfg(feature = "deck-engine")]
    {
        with(|state| state.sync_leds());
        assert!(take_out(512).is_empty(), "the lamp test stays lit");
        ruzina_legacy_midi_lamp(0);
        assert_eq!([take_out(512), take_out(512)].concat().len(), 129);
        with(|state| state.sync_leds());
        let restored = [take_out(512), take_out(512)].concat();
        let lit = |status: u8, data1: u8| {
            restored
                .iter()
                .any(|p| p[1] == status && p[2] == data1 && p[3] != 0)
        };
        assert!(
            lit(0x90, 0x1b) && lit(0x91, 0x1b),
            "Hot Cue mode, both decks"
        );
        assert!(lit(0x96, 0x63), "Master Cue");
    }

    assert_eq!(ingest(&[0x09, 0x90, 0x0b]), -1);
    let mut totals = [0u32; 8];
    // SAFETY: eight writable slots.
    unsafe { ruzina_legacy_midi_totals(totals.as_mut_ptr()) };
    assert_eq!(totals[0], 6);
    assert_eq!(totals[1], 6);

    // Library UI: browse encoder +1 and -1 (CC 0xB6 0x40, two's complement),
    // browse press (0x96 0x41) and load deck 1 / deck 2 (0x96 0x46 / 0x47). The deck
    // screen's Library takes these in Rust instead of the C load screen.
    #[cfg(not(feature = "slint-ui"))]
    {
        UI.lock().unwrap().clear();
        ingest(&[
            0x0b, 0xb6, 0x40, 0x01, //
            0x0b, 0xb6, 0x40, 0x7f, //
            0x09, 0x96, 0x41, 0x7f, //
            0x09, 0x96, 0x41, 0x00, //
            0x09, 0x96, 0x46, 0x7f, //
            0x09, 0x96, 0x47, 0x7f,
        ]);
        let actions = UI.lock().unwrap().clone();
        assert_eq!(
            actions,
            [
                (ui::BROWSE, 0, 1),
                (ui::BROWSE, 0, -1),
                (ui::CHOOSE, 0, 0),
                (ui::LOAD, 1, 0),
                (ui::LOAD, 2, 0),
            ]
        );
    }

    // SAMPLER events keep their place among the profile's events in one
    // transfer: Play, a SAMPLER pad, Play, the SAMPLER button.
    #[cfg(feature = "deck-engine")]
    {
        EVENTS.lock().unwrap().clear();
        let delivered = ingest(&[
            0x09, 0x90, 0x0b, 0x7f, //
            0x09, 0x97, 0x30, 0x7f, //
            0x09, 0x91, 0x0b, 0x7f, //
            0x09, 0x91, 0x22, 0x7f,
        ]);
        let names: Vec<_> = EVENTS
            .lock()
            .unwrap()
            .iter()
            .map(|event| (event.0, event.4.clone()))
            .collect();
        assert_eq!(
            names,
            [
                (1, "Play".into()),
                (1, "PadAction".into()),
                (2, "Play".into()),
                (2, "PadModeSampler".into()),
            ]
        );
        assert_eq!(delivered, 4);
        take_out(1024);
    }

    ruzina_legacy_midi_unbind();
    assert_eq!(ingest(&[0x09, 0x90, 0x0b, 0x7f]), -1);
}

#[test]
fn sysex_goes_out_in_three_byte_packets() {
    let packets = |message: &[u8]| sysex_packets(message).collect::<Vec<_>>();
    assert_eq!(
        packets(&[0xf0, 1, 2, 3, 4, 0xf7]),
        vec![[0x4, 0xf0, 1, 2], [0x7, 3, 4, 0xf7]]
    );
    assert_eq!(
        packets(&[0xf0, 1, 2, 3, 0xf7]),
        vec![[0x4, 0xf0, 1, 2], [0x6, 3, 0xf7, 0]]
    );
    assert_eq!(
        packets(&[0xf0, 1, 2, 0xf7]),
        vec![[0x4, 0xf0, 1, 2], [0x5, 0xf7, 0, 0]]
    );
    assert!(packets(&[]).is_empty());
}

#[test]
fn only_the_flx4_has_sampler_notes() {
    let payload = [0x09, 0x90, 0x22, 0x7f, 0x09, 0x90, 0x0b, 0x7f];
    let (batch, sampler) = split_at_sampler(&payload, true);
    assert_eq!(
        batch.len(),
        if cfg!(feature = "deck-engine") { 4 } else { 8 }
    );
    assert_eq!(sampler.is_some(), cfg!(feature = "deck-engine"));
    assert_eq!(split_at_sampler(&payload, false), (&payload[..], None));
}

// The session is process-wide: this test holds the deck lock as the FLX4 test does.
#[test]
fn each_controller_binds_its_own_profile_and_initial_sysex() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    // Every profile parses, and no two name one VID:PID.
    for (index, controller) in CONTROLLERS.iter().enumerate() {
        let profile = Profile::parse(controller.profile).unwrap();
        assert_eq!(
            controller_for(profile.vid(), profile.pid()).map(|(found, _)| found),
            Some(index),
            "{}",
            controller.name
        );
    }
    assert_eq!(CONTROLLERS[FLX4].name, "Pioneer DDJ-FLX4");

    // The DDJ-400's initial SysEx goes out first, before the lamp test and the LEDs.
    assert_eq!(ruzina_legacy_midi_bind(0x2b73, 0x0026), 1);
    let sysex = Profile::parse(CONTROLLERS[1].profile).unwrap().init_sysex();
    let expected: Vec<[u8; 4]> = sysex_packets(sysex).collect();
    assert!(!expected.is_empty());
    let out = take_out(1024);
    assert_eq!(&out[..expected.len()], &expected[..]);
    assert_eq!(attached(), Some((0x2b73, 0x0026, Some("Pioneer DDJ-400"))));

    // The FLX4 sends none.
    assert_eq!(ruzina_legacy_midi_bind(0x2b73, 0x0045), 1);
    assert!(take_out(1024).iter().all(|packet| packet[0] & 0x0f > 0x07));
    assert_eq!(attached(), Some((0x2b73, 0x0045, Some("Pioneer DDJ-FLX4"))));

    // The Inpulse 500 mixes its own headphones; the FLX4 and no controller do not.
    #[cfg(feature = "deck-mix")]
    {
        let native = || crate::deck_mix::with(|mix| mix.native_headphones());
        assert!(!native());
        assert_eq!(ruzina_legacy_midi_bind(0x06f8, 0xb12b), 1);
        assert!(native());
        assert_eq!(ruzina_legacy_midi_bind(0x2b73, 0x0045), 1);
        assert!(!native());
        assert_eq!(ruzina_legacy_midi_bind(0x06f8, 0xb12b), 1);
        ruzina_legacy_midi_unbind();
        assert!(!native());
        take_out(4096);
    }

    // The S2 MK3 reports neither Master Volume nor Headphone Level: its knobs are in its
    // audio hardware, so both stay full; the FLX4 reports both, which start low again.
    #[cfg(feature = "deck-mix")]
    {
        use ruzina_mixer::MIXER_CONTROL_MAX;
        let levels = || crate::deck_mix::with(|mix| mix.levels());
        // The -12 dB headphone ceiling holds only while the deck sets their level.
        let ceiling = || crate::deck_mix::with(|mix| mix.headphone_ceiling());
        let quarter = MIXER_CONTROL_MAX / 4;
        assert_eq!(ruzina_legacy_midi_bind(0x17cc, 0x1710), 1);
        assert_eq!(levels(), [MIXER_CONTROL_MAX; 2]);
        assert_eq!(ceiling(), 1.0, "the S2 MK3's own knob is the level");
        assert_eq!(ruzina_legacy_midi_bind(0x2b73, 0x0045), 1);
        assert_eq!(levels(), [quarter; 2]);
        assert_eq!(ceiling(), 0.25, "the FLX4's knob goes through the deck");
        // The Inpulse 500 reports Master Volume and mixes its own headphones.
        assert_eq!(ruzina_legacy_midi_bind(0x06f8, 0xb12b), 1);
        assert_eq!(levels(), [quarter, MIXER_CONTROL_MAX]);
        assert_eq!(ceiling(), 1.0);
        // Without a controller both count as reported again.
        ruzina_legacy_midi_unbind();
        assert_eq!(levels(), [quarter; 2]);
        assert_eq!(ceiling(), 0.25);
        take_out(4096);
    }

    // MAIN may play on the external DAC only with a controller whose Master Volume goes
    // through the deck and whose headphones the deck mixes.
    #[cfg(feature = "deck-engine")]
    {
        for (index, controller) in CONTROLLERS.iter().enumerate() {
            let profile = Profile::parse(controller.profile).unwrap();
            assert_eq!(ruzina_legacy_midi_bind(profile.vid(), profile.pid()), 1);
            let refused = matches!(
                (profile.vid(), profile.pid()),
                (0x17cc, 0x1710) | (0x06f8, 0xb12b)
            );
            assert_eq!(
                crate::main_out::dac_suits(),
                !refused,
                "{index} {}",
                controller.name
            );
        }
        assert_eq!(ruzina_legacy_midi_bind(0x17cc, 0x1710), 1);
        assert!(!crate::main_out::dac_suits());
        ruzina_legacy_midi_unbind();
        assert!(crate::main_out::dac_suits(), "no controller");
        take_out(4096);
    }

    // A controller without a profile is shown by its VID:PID.
    assert_eq!(ruzina_legacy_midi_bind(0x1234, 0x5678), 0);
    assert_eq!(attached(), Some((0x1234, 0x5678, None)));
    ruzina_legacy_midi_unbind();
    assert_eq!(attached(), None);
}

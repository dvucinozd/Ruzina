use super::*;
use std::vec;
use std::vec::Vec;

#[cfg(feature = "idf-uac-profile")]
#[test]
fn profiling_six_packet_fill_preserves_pcm_and_failed_exit() {
    use crate::uac_profile::{self, Stage};
    let selected = select(
        &parse_playback_formats(&flx4_config()).unwrap(),
        UsbSpeed::High,
    )
    .unwrap();
    let make_state = || State {
        selected: Some(selected),
        stream: Some(Stream {
            format: selected.format.sample_format().unwrap(),
            rate: selected.rate,
            max_frames: selected.format.max_frames(),
            pace: Pace::Host,
        }),
        cadence: Cadence::new(selected.rate),
        map: Some(ChannelMap::new(4, Some(MAIN), Some(HEADPHONES)).unwrap()),
        phase: 0,
        packets: 0,
        frames: 0,
        toned_packets: 0,
        rejection: [0; 3],
        feedback: [0; 3],
        uac2: None,
        clock: None,
        clock_outcome: [0; 4],
    };
    let run = |enabled: bool, capacity: usize| {
        let mut state = make_state();
        let mut output = vec![0; capacity];
        let mut sizes = [0; 6];
        let mut ordinal = 0i16;
        if enabled {
            uac_profile::begin();
        }
        let bytes = {
            let _fill = uac_profile::fill_scope();
            fill_from(&mut state, &mut output, &mut sizes, |_, main, hp| {
                let _graph = uac_profile::scope(Stage::Graph);
                uac_profile::advance(7);
                for (m, h) in main.iter_mut().zip(hp) {
                    *m = PcmFrame {
                        left: ordinal,
                        right: -ordinal,
                    };
                    *h = PcmFrame {
                        left: ordinal / 2,
                        right: ordinal / 3,
                    };
                    ordinal += 1;
                }
                true
            })
        };
        let mut stats = [0; 20];
        if enabled {
            assert_eq!(unsafe { uac_profile::end(stats.as_mut_ptr(), 20) }, 20);
        }
        (bytes, output, sizes, stats)
    };
    let plain = run(false, 6 * 384);
    let profiled = run(true, 6 * 384);
    assert_eq!(
        (&plain.0, &plain.1, &plain.2),
        (&profiled.0, &profiled.1, &profiled.2)
    );
    assert_eq!(profiled.0, 6 * 384);
    assert_eq!(profiled.3[2], 6);
    assert_eq!(profiled.3[4 + Stage::Graph as usize], 42);
    assert_eq!(profiled.3[4..12].iter().sum::<u32>(), profiled.3[0]);
    let fail = run(true, 384);
    assert_eq!(fail.0, 0);
    assert_eq!(fail.3[2], 2);
    assert_eq!(fail.3[1], 0);
}

/// AS alternate as in the FLX4: Type I PCM, one 48 kHz rate, isochronous
/// synchronous OUT endpoint 0x01 at a 1 ms high-speed interval.
fn alternate(alternate: u8, bytes: u8, bits: u8, max_packet: u16) -> Vec<u8> {
    let mut out = vec![9, 4, 1, alternate, 1, 1, 2, 0, 0];
    out.extend_from_slice(&[7, 0x24, 1, 1, 1, 1, 0]);
    out.extend_from_slice(&[11, 0x24, 2, 1, 4, bytes, bits, 1, 0x80, 0xbb, 0x00]);
    out.extend_from_slice(&[
        9,
        5,
        0x01,
        0x0d,
        max_packet as u8,
        (max_packet >> 8) as u8,
        4,
        0,
        0,
    ]);
    out.extend_from_slice(&[7, 0x25, 1, 1, 0, 0, 0]);
    out
}

/// AudioControl, zero-bandwidth alternate, 24-bit alt 1 and 16-bit alt 2,
/// then a MIDI streaming interface.
fn flx4_config() -> Vec<u8> {
    let mut out = vec![9, 2, 0, 0, 3, 1, 0, 0x80, 250];
    out.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
    out.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
    out.extend_from_slice(&alternate(1, 3, 24, 576));
    out.extend_from_slice(&alternate(2, 2, 16, 384));
    out.extend_from_slice(&[9, 4, 4, 0, 2, 1, 3, 0, 0]);
    out.extend_from_slice(&[7, 5, 0x82, 0x02, 0x00, 0x02, 0]);
    out.extend_from_slice(&[7, 5, 0x03, 0x02, 0x00, 0x02, 0]);
    let total = out.len() as u16;
    out[2..4].copy_from_slice(&total.to_le_bytes());
    out
}

fn sample16(packet: &[u8], frame: usize, channel: usize) -> i16 {
    let at = frame * 8 + channel * 2;
    i16::from_le_bytes([packet[at], packet[at + 1]])
}

#[test]
fn flx4_headphone_tone_is_selected_requested_and_packed() {
    a_refused_configuration_names_its_reason();
    let config = flx4_config();
    let mut info = [0u32; 12];
    // SAFETY: `config` and `info` outlive the call.
    let selected = unsafe {
        ruzina_legacy_uac_select(config.as_ptr(), config.len() as u32, 1, info.as_mut_ptr())
    };
    assert_eq!(selected, 1);
    // Interface 1, the 16-bit alternate 2 (scored highest), endpoint 0x01,
    // 384-byte packets, four channels of two bytes at 48 kHz.
    assert_eq!(&info[..7], &[1, 2, 0x01, 384, 4, 2, 48_000]);

    let mut request = [0u8; 11];
    // SAFETY: eleven writable bytes.
    let len = unsafe { ruzina_legacy_uac_control(0, request.as_mut_ptr()) };
    assert_eq!(&request[..len as usize], &[0x01, 0x0b, 2, 0, 1, 0, 0, 0]);
    // SAFETY: as above.
    let len = unsafe { ruzina_legacy_uac_control(1, request.as_mut_ptr()) };
    assert_eq!(
        &request[..len as usize],
        &[0x22, 0x01, 0, 1, 0x01, 0, 3, 0, 0x80, 0xbb, 0]
    );
    // SAFETY: as above.
    let len = unsafe { ruzina_legacy_uac_control(2, request.as_mut_ptr()) };
    assert_eq!(&request[..len as usize], &[0x01, 0x0b, 0, 0, 1, 0, 0, 0]);

    let mut out = vec![0u8; 8 * 384];
    let mut sizes = [0u32; 8];
    let total = with(|state| fill(state, &mut out, &mut sizes, true, false));
    assert_eq!(sizes, [384; 8]);
    assert_eq!(total, 8 * 384);
    // Left headphone (channel 3 of 4) carries the sine; right headphone and
    // MAIN stay silent. Frame 12 is the positive peak.
    let first = &out[..384];
    assert_eq!(sample16(first, 12, 2), 2067);
    assert_eq!(sample16(first, 36, 2), -2067);
    for frame in 0..48 {
        assert_eq!(sample16(first, frame, 0), 0);
        assert_eq!(sample16(first, frame, 1), 0);
        assert_eq!(sample16(first, frame, 3), 0);
    }

    // Silence when no deck plays; counters cover both calls.
    with(|state| fill(state, &mut out, &mut sizes, false, false));
    assert!(out.iter().all(|byte| *byte == 0));
    let mut stats = [0u32; 3];
    // SAFETY: three writable slots.
    unsafe { ruzina_legacy_uac_stats(stats.as_mut_ptr()) };
    assert_eq!(stats, [16, 16 * 48, 8]);
}

fn reject() -> [u32; 3] {
    let mut out = [u32::MAX; 3];
    // SAFETY: three writable slots.
    unsafe { ruzina_legacy_uac_reject(out.as_mut_ptr()) };
    out
}

fn select_config(config: &[u8], high_speed: bool) -> i32 {
    let mut info = [0u32; 12];
    // SAFETY: `config` and `info` outlive the call.
    unsafe {
        ruzina_legacy_uac_select(
            config.as_ptr(),
            config.len() as u32,
            i32::from(high_speed),
            info.as_mut_ptr(),
        )
    }
}

/// 10.14 feedback bytes for `frames_per_ms`.
fn feedback_wire(frames_per_ms: f64) -> [u8; 3] {
    let value = (frames_per_ms * 16_384.0).round() as u32;
    [value as u8, (value >> 8) as u8, (value >> 16) as u8]
}

fn feedback(bytes: &[u8]) -> i32 {
    // SAFETY: `bytes` outlives the call.
    unsafe { ruzina_legacy_uac_feedback(bytes.as_ptr(), bytes.len() as u32) }
}

fn feedback_stats() -> [u32; 4] {
    let mut out = [0u32; 4];
    // SAFETY: four writable slots.
    unsafe { ruzina_legacy_uac_feedback_stats(out.as_mut_ptr()) };
    out
}

/// The Inpulse 500 at full speed: selected with its feedback endpoint, then
/// paced by what it reads back.
fn inpulse_500_is_paced_by_its_feedback(config: &[u8]) {
    let mut info = [0u32; 12];
    // SAFETY: `config` and `info` outlive the call.
    let chosen = unsafe {
        ruzina_legacy_uac_select(config.as_ptr(), config.len() as u32, 0, info.as_mut_ptr())
    };
    assert_eq!(chosen, 1);
    // Interface 1 alt 1, OUT 0x01 of 540 bytes, 4 x 3 bytes at 44.1 kHz,
    // no SET_CUR; feedback on IN 0x81, refreshed every 2^5 ms.
    assert_eq!(info, [1, 1, 0x01, 540, 4, 3, 44_100, 0, 0x81, 5, 0, 0]);
    assert_eq!(reject(), [0, 0, 0]);
    // The mix renders for the endpoint's rate.
    assert_eq!(with(|state| stream_rate(state)), 44_100);
    // Before any reading: the nominal 44.1 frames per ms.
    assert_eq!(feedback_stats(), [0, 0, 0, 44_100 * 65_536 / 1000]);
    let mut out = vec![0u8; 6 * 540];
    let mut sizes = [0u32; 6];
    let mut frames = 0;
    for _ in 0..100 {
        assert!(with(|state| fill(state, &mut out, &mut sizes, false, false)) > 0);
        frames += sizes.iter().map(|size| size / 12).sum::<u32>();
    }
    assert!((i64::from(frames) - 26_460).abs() <= 1, "{frames}");
    // Between refreshes the device answers with nothing: no new pace.
    assert_eq!(feedback(&[]), 0);
    // A device 2 % fast: 600 ms then take 2 % more frames, no packet over 45.
    assert_eq!(feedback(&feedback_wire(44.982)), 1);
    let mut frames = 0;
    for _ in 0..100 {
        with(|state| fill(state, &mut out, &mut sizes, false, false));
        assert!(sizes.iter().all(|size| *size <= 540 && *size % 12 == 0));
        frames += sizes.iter().map(|size| size / 12).sum::<u32>();
    }
    assert!((i64::from(frames) - 26_989).abs() <= 1, "{frames}");
    // Refused: 10 % fast, and a reading of the wrong length.
    assert_eq!(feedback(&feedback_wire(48.5)), -1);
    assert_eq!(feedback(&[1, 2]), -1);
    let [updates, empty, invalid, q16] = feedback_stats();
    assert_eq!([updates, empty, invalid], [1, 1, 2]);
    assert!((q16 as f64 / 65_536.0 - 44.982).abs() < 0.001, "{q16}");
}

fn clock_status() -> [u32; 4] {
    let mut out = [0u32; 4];
    // SAFETY: four writable slots.
    unsafe { ruzina_legacy_uac2_clock_status(out.as_mut_ptr()) };
    out
}

/// The S2 MK3 at high speed: selected for its UAC2 clock 0x11 on
/// AudioControl interface 0, then negotiated against a clock that ranges
/// 44.1 and 48 kHz and reports the old rate for a while after SET CUR.
fn s2_mk3_negotiates_its_clock(config: &[u8]) {
    let mut info = [0u32; 12];
    // SAFETY: `config` and `info` outlive the call.
    let chosen = unsafe {
        ruzina_legacy_uac_select(config.as_ptr(), config.len() as u32, 1, info.as_mut_ptr())
    };
    assert_eq!(chosen, 2);
    assert_eq!(info, [1, 1, 0x01, 112, 4, 4, 48_000, 0, 0x81, 4, 0x11, 0]);
    let (mut out, mut reply, mut out_len, mut wait) = ([0u8; 12], 0u32, 0u32, 0u32);
    // SAFETY: twelve writable bytes and one u32.
    let len = unsafe { ruzina_legacy_uac2_clock_begin(out.as_mut_ptr(), &mut reply) };
    assert_eq!(&out[..len as usize], &[0xa1, 2, 0, 1, 0, 0x11, 2, 0]);
    assert_eq!(reply, 2);
    let mut range = 2u16.to_le_bytes().to_vec();
    for rate in [44_100u32, 48_000] {
        for value in [rate, rate, 0] {
            range.extend_from_slice(&value.to_le_bytes());
        }
    }
    let mut now = 10_000u32;
    let mut sent = std::vec::Vec::new();
    loop {
        sent.push(out[..8].to_vec());
        let answer: std::vec::Vec<u8> = match (out[1], out[3], out[6]) {
            (2, 1, 2) => range[..2].to_vec(),
            (2, 1, _) => range.clone(),
            (1, 1, 4) if out[0] == 0x21 => std::vec::Vec::new(),
            // GET CUR: still 44.1 kHz for the first two reads.
            (1, 1, 4) => if sent.len() < 6 { 44_100u32 } else { 48_000 }
                .to_le_bytes()
                .to_vec(),
            (1, 2, 1) => std::vec![1],
            other => panic!("{other:?}"),
        };
        // SAFETY: the buffers outlive the call.
        let action = unsafe {
            ruzina_legacy_uac2_clock_done(
                1,
                answer.as_ptr(),
                answer.len() as u32,
                now,
                out.as_mut_ptr(),
                &mut out_len,
                &mut reply,
                &mut wait,
            )
        };
        match action {
            0 => {}
            1 => {
                assert_eq!(wait, 50);
                now += wait;
            }
            2 => break,
            other => panic!("action {other}, status {:?}", clock_status()),
        }
        assert!(out_len == 8 || out_len == 12);
        now += 1;
    }
    let [state, rate, retries, detail] = clock_status();
    assert_eq!((state, rate, detail), (2, 48_000, 0));
    assert_eq!(retries, 2);
    // The mix renders for the clock's rate. A UAC2 alternate has no UAC1 selection,
    // whose rate the fill once read: the S2 MK3 then got a mix at 0 Hz, silence.
    assert_eq!(
        with(|state| (state.selected.is_none(), stream_rate(state))),
        (true, 48_000)
    );
    // Ready: SET_INTERFACE to alternate 1 of interface 1, no endpoint SET_CUR.
    let mut request = [0u8; 11];
    // SAFETY: eleven writable bytes.
    let len = unsafe { ruzina_legacy_uac_control(0, request.as_mut_ptr()) };
    assert_eq!(&request[..len as usize], &[0x01, 0x0b, 1, 0, 1, 0, 0, 0]);
    // SAFETY: as above.
    assert_eq!(
        unsafe { ruzina_legacy_uac_control(1, request.as_mut_ptr()) },
        0
    );
    // 48 packets of one microframe: 6 frames of four 24-in-32 channels each.
    let mut packets = std::vec![0u8; 48 * 112];
    let mut sizes = [0u32; 48];
    assert_eq!(
        with(|state| fill(state, &mut packets, &mut sizes, false, false)),
        48 * 96
    );
    assert!(sizes.iter().all(|size| *size == 96));
    // A 16.16 reading of 6.25 frames per microframe (4 % fast) paces the next
    // packets: 6 and 7 frames, never over the endpoint's 7. 6.5 would be 8 %
    // fast, past the 5 % a reading may differ.
    assert_eq!(feedback(&((13u32 << 16) / 2).to_le_bytes()), -1);
    assert_eq!(feedback(&((25u32 << 16) / 4).to_le_bytes()), 1);
    assert_eq!(feedback(&[1, 2, 3]), -1);
    with(|state| fill(state, &mut packets, &mut sizes, false, false));
    let frames: u32 = sizes.iter().map(|size| size / 16).sum();
    assert_eq!(frames, 48 * 25 / 4);
    assert!(sizes.iter().all(|size| *size == 96 || *size == 112));
    // A stalled request fails the negotiation; nothing else is in flight.
    // SAFETY: twelve writable bytes and one u32.
    unsafe { ruzina_legacy_uac2_clock_begin(out.as_mut_ptr(), &mut reply) };
    // SAFETY: the buffers outlive the call.
    let action = unsafe {
        ruzina_legacy_uac2_clock_done(
            0,
            core::ptr::null(),
            0,
            now,
            out.as_mut_ptr(),
            &mut out_len,
            &mut reply,
            &mut wait,
        )
    };
    assert_eq!(action, 3);
    assert_eq!(clock_status()[0..1], [3]);
    assert_eq!(clock_status()[3], 1);
}

/// The DDJ-SB3 at full speed: its one alternate says four channels of packed 24-bit at
/// 44.1 or 48 kHz, and its configuration ends in one lone byte. Its profile makes the
/// packets 16-bit, 8 bytes a frame.
fn ddj_sb3_takes_16_bit_samples_when_its_profile_asks() {
    let sb3 = include_bytes!(
        "../../../../../firmware-rust/crates/ruzina-uac/tests/fixtures/ddj_sb3_fs.bin"
    );
    let mut info = [0u32; 12];
    // SAFETY: `sb3` and `info` outlive the call.
    let chosen =
        unsafe { ruzina_legacy_uac_select(sb3.as_ptr(), sb3.len() as u32, 0, info.as_mut_ptr()) };
    assert_eq!(chosen, 1);
    // No profile bound here: the descriptor's 3-byte samples at the preferred rate (it
    // offers both), with SET_CUR.
    assert_eq!(info, [1, 1, 0x01, 576, 4, 3, PREFERRED_RATE, 1, 0, 0, 0, 0]);
    let selected = with(|state| state.selected).unwrap();
    let described = uac1_stream(&selected, false).unwrap();
    assert_eq!(described.format, SampleFormat::Packed24);
    assert_eq!(described.max_frames, 48);

    let wire = uac1_stream(&selected, true).unwrap();
    assert_eq!(wire.format, SampleFormat::Pcm16);
    assert_eq!(
        (wire.rate, wire.max_frames, wire.pace),
        (PREFERRED_RATE, 51, Pace::Host)
    );
    with(|state| state.stream = Some(wire));
    let mut out = vec![0u8; 6 * 576];
    let mut sizes = [0u32; 6];
    let total = with(|state| fill(state, &mut out, &mut sizes, true, false));
    // 48 frames of 8 bytes at 48 kHz; 44 or 45 at 44.1 kHz.
    let frames = PREFERRED_RATE.div_ceil(1000);
    assert!(
        sizes
            .iter()
            .all(|size| *size % 8 == 0 && (frames - 1..=frames).contains(&(size / 8))),
        "{sizes:?}"
    );
    assert_eq!(total, sizes.iter().sum::<u32>());
    // The left headphone, channel 3 of 4, in the high and low bytes of a 16-bit word.
    assert_eq!(sample16(&out[..384], 12, 2), 2067);

    // A profile's s16le does not touch an alternate that is 16-bit already.
    let flx4 = flx4_config();
    assert_eq!(select_config(&flx4, true), 1);
    let selected = with(|state| state.selected).unwrap();
    assert_eq!(uac1_stream(&selected, true), uac1_stream(&selected, false));
}

/// The FLX4 on the FS port (`--fs-host`): a full-speed endpoint counts bInterval in 1 ms
/// frames, so its descriptor says 1 where the high-speed one says 4 (8 microframes).
/// The same alternate is chosen, with the same 384-byte packets; a high-speed interval
/// read at full speed is refused.
fn flx4_streams_at_full_speed() {
    let high = flx4_config();
    let mut full = high.clone();
    let mut at = 0;
    while at + 7 <= full.len() {
        let length = usize::from(full[at]);
        if full[at + 1] == 5 && full[at + 3] & 3 == 1 {
            full[at + 6] = 1;
        }
        at += length.max(1);
    }
    let mut info = [0u32; 12];
    // SAFETY: `full` and `info` outlive the call.
    let chosen =
        unsafe { ruzina_legacy_uac_select(full.as_ptr(), full.len() as u32, 0, info.as_mut_ptr()) };
    assert_eq!(chosen, 1);
    assert_eq!(&info[..7], &[1, 2, 0x01, 384, 4, 2, 48_000]);
    assert_eq!(reject(), [0, 0, 0]);
    assert_eq!(with(|state| stream_rate(state)), 48_000);
    assert_eq!(select_config(&high, false), 0);
    assert_eq!(reject()[0], 8, "INTERVAL");
}

/// Part of the FLX4 test below: both use the one selection state.
fn a_refused_configuration_names_its_reason() {
    // The donor's captures (firmware-rust/crates/ruzina-uac/tests/fixtures).
    let hercules = include_bytes!(
        "../../../../../firmware-rust/crates/ruzina-uac/tests/fixtures/hercules_inpulse_500_fs.bin"
    );
    let s2 = include_bytes!(
        "../../../../../firmware-rust/crates/ruzina-uac/tests/fixtures/s2_mk3_hs.bin"
    );
    // Inpulse 500 at high speed: FEEDBACK on interface 1, alternate 1 (it
    // is a full-speed device; the deck follows feedback at full speed only).
    assert_eq!(select_config(hercules, true), 0);
    assert_eq!(reject(), [7, 1, 1]);
    inpulse_500_is_paced_by_its_feedback(hercules);
    // S2 MK3 at high speed: UAC2 on interface 1, alternate 1, whose clock the
    // deck negotiates; at full speed nothing it can drive.
    s2_mk3_negotiates_its_clock(s2);
    assert_eq!(select_config(s2, false), 0);
    assert_eq!(reject(), [13, 1, 1]);
    ddj_sb3_takes_16_bit_samples_when_its_profile_asks();
    flx4_streams_at_full_speed();
    // A selection clears the reason; the FLX4 has no feedback to follow.
    assert_eq!(select_config(&flx4_config(), true), 1);
    assert_eq!(reject(), [0, 0, 0]);
    assert_eq!(with(|state| stream_rate(state)), 48_000);
    assert_eq!(feedback(&feedback_wire(48.0)), -1);
    assert_eq!(feedback_stats(), [0, 0, 0, 0]);
}

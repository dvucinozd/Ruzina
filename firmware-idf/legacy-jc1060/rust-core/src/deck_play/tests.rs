use super::*;
use std::boxed::Box;
use std::vec::Vec;

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../firmware-rust/crates/ruzina-audio-runtime/tests/fixtures/codecs/",
            $name
        ))
        .as_slice()
    };
}

const WAV: &[u8] = fixture!("stereo.wav");
const FLAC: &[u8] = fixture!("stereo.flac");
const CBR: &[u8] = fixture!("cbr.mp3");
const VBR_44K: &[u8] = fixture!("vbr.mp3");
const LONG_ID3: &[u8] = fixture!("long-vbr.mp3");

#[test]
fn in_place_core_reset_matches_fresh_decoder_across_sources() {
    fn decode(decoder: &mut nanomp3_core::Decoder, data: &[u8]) -> Vec<i16> {
        let mut rest = data;
        let mut output = Vec::new();
        let mut pcm = [0i16; nanomp3_core::MAX_SAMPLES_PER_FRAME];
        while !rest.is_empty() {
            let (consumed, result) = decoder.decode(rest, &mut pcm);
            if consumed == 0 {
                break;
            }
            assert!(consumed <= rest.len());
            rest = &rest[consumed..];
            if let Ok(info) = result {
                output.extend_from_slice(
                    &pcm[..info.samples_produced * info.channels.num() as usize],
                );
            }
        }
        assert!(!output.is_empty());
        output
    }
    let mut reused = nanomp3_core::Decoder::new_minimp3_compat();
    for data in [CBR, VBR_44K, fixture!("mono.mp3"), LONG_ID3, CBR] {
        let _dirty_state = decode(&mut reused, LONG_ID3);
        reused.reset();
        reused.reset();
        let mut fresh = nanomp3_core::Decoder::new();
        assert_eq!(decode(&mut reused, data), decode(&mut fresh, data));
    }
}

#[cfg(feature = "producer-profile")]
mod service_model;

#[cfg(feature = "producer-profile")]
#[test]
fn source_profile_measures_slow_read_and_keeps_real_pcm_and_failure() {
    struct Slow {
        inner: Memory,
        clock: core::cell::Cell<u64>,
    }
    impl SourceFiles for Slow {
        type File = &'static [u8];
        fn open(&mut self, path: &str) -> Option<Self::File> {
            self.inner.open(path)
        }
        fn len(&self, file: &Self::File) -> u64 {
            self.inner.len(file)
        }
        fn close(&mut self, file: Self::File) {
            self.inner.close(file)
        }
        fn now_us(&self) -> u64 {
            self.clock.get()
        }
        fn read_at(&mut self, file: &mut Self::File, offset: u64, out: &mut [u8]) -> Option<usize> {
            self.clock.set(self.clock.get() + 5000);
            self.inner.read_at(file, offset, out)
        }
    }
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Slow {
        inner: Memory::new(&[WAV]),
        clock: core::cell::Cell::new(1),
    };
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    let mut pcm = Vec::new();
    for _ in 0..100_000 {
        let start = files.now_us();
        let head = ring.profile_head();
        let (busy, _) = producer.poll(&mut files, ring, &commands, path);
        producer.profile_poll(ring, start, files.now_us(), busy, head);
        pcm.extend(drain(&mut reader, ring));
        if !busy {
            break;
        }
    }
    assert_eq!(pcm, wav_pcm());
    let words = producer.profile.words();
    let total =
        |stage: usize| u64::from(words[17 + stage * 4]) | (u64::from(words[18 + stage * 4]) << 32);
    assert_eq!(total(1), (2..6).map(total).sum::<u64>());
    assert!(total(3) >= 5000);
    assert_eq!(words[19 + 3 * 4], 5000);
    assert_eq!(words[11] as usize, pcm.len());
    assert_eq!((words[13], words[14]), (0, 0));
    files.inner.fail_reads_after = Some(files.inner.reads);
    commands.load(0);
    let mut failed = false;
    for _ in 0..10 {
        failed |= matches!(
            producer.poll(&mut files, ring, &commands, path).1,
            Some(Event::Failed { .. })
        );
        if failed {
            break;
        }
    }
    assert!(failed);
}

/// Tracks by catalog index, read from memory.
pub(crate) struct Memory {
    files: Vec<&'static [u8]>,
    reads: usize,
    pub(crate) fail_reads_after: Option<usize>,
}

impl Memory {
    pub(crate) fn new(files: &[&'static [u8]]) -> Self {
        Self {
            files: files.to_vec(),
            reads: 0,
            fail_reads_after: None,
        }
    }
}

impl SourceFiles for Memory {
    type File = &'static [u8];
    fn open(&mut self, path: &str) -> Option<Self::File> {
        self.files.get(path.parse::<usize>().ok()?).copied()
    }
    fn len(&self, file: &Self::File) -> u64 {
        file.len() as u64
    }
    fn read_at(&mut self, file: &mut Self::File, offset: u64, out: &mut [u8]) -> Option<usize> {
        self.reads += 1;
        if self
            .fail_reads_after
            .is_some_and(|limit| self.reads > limit)
        {
            return None;
        }
        let rest = file.get(offset as usize..)?;
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        Some(n)
    }
    fn close(&mut self, _: Self::File) {}
}

fn ring() -> &'static Ring {
    let ring = Box::leak(Box::new(Ring::new()));
    let storage = std::vec![PcmFrame::default(); RING_STORAGE_FRAMES].into_boxed_slice();
    assert!(ring.attach(Box::leak(storage)));
    ring
}

fn path(index: u32) -> Option<std::string::String> {
    (index < 100).then(|| std::format!("{index}"))
}

/// Polls until the producer goes idle; returns every event.
fn run(
    producer: &mut Producer<&'static [u8]>,
    files: &mut Memory,
    ring: &Ring,
    commands: &Commands,
) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..100_000 {
        let (busy, event) = producer.poll(files, ring, commands, path);
        events.extend(event);
        if !busy {
            return events;
        }
    }
    panic!("producer never went idle");
}

/// Drains everything the ring holds for the reader's epoch.
fn drain(reader: &mut Reader, ring: &Ring) -> Vec<PcmFrame> {
    reader.sync(ring);
    let mut frames = Vec::new();
    while let Some(frame) = reader.pop(ring) {
        frames.push(frame);
    }
    reader.commit(ring);
    frames
}

fn wav_pcm() -> Vec<PcmFrame> {
    WAV[44..]
        .chunks_exact(4)
        .map(|b| PcmFrame {
            left: i16::from_le_bytes([b[0], b[1]]),
            right: i16::from_le_bytes([b[2], b[3]]),
        })
        .collect()
}

#[test]
fn wav_and_flac_tracks_reach_the_ring_bit_exact() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[WAV, FLAC]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    for (index, codec) in [(0, 1), (1, 3)] {
        commands.load(index);
        let events = run(&mut producer, &mut files, ring, &commands);
        assert_eq!(
            events[0],
            Event::Ready {
                index,
                codec,
                rate: 48_000
            }
        );
        assert_eq!(
            events[1..],
            [Event::Ended {
                index,
                faulted: false
            }]
        );
        assert_eq!(drain(&mut reader, ring), wav_pcm());
        assert!(reader.ended(ring));
    }
}

#[test]
fn mp3_tracks_decode_at_their_own_rate() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[CBR, VBR_44K]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    for (index, rate) in [(0, 48_000), (1, 44_100)] {
        commands.load(index);
        let events = run(&mut producer, &mut files, ring, &commands);
        assert_eq!(
            events[0],
            Event::Ready {
                index,
                codec: 2,
                rate
            }
        );
        assert_eq!(drain(&mut reader, ring).len(), 12_000);
        assert_eq!(reader.rate, rate);
    }
}

#[test]
fn a_long_track_fills_the_ring_then_follows_the_consumer() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[LONG_ID3]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    let events = run(&mut producer, &mut files, ring, &commands);
    // Once the ring is full, the MP3 frame walk runs to the end of the file.
    assert_eq!(
        events,
        [
            Event::Ready {
                index: 0,
                codec: 2,
                rate: 44_100
            },
            Event::Indexed {
                index: 0,
                elapsed_ms: 0
            }
        ]
    );
    reader.sync(ring);
    assert!(reader.buffered(ring) > RING_FRAMES - PCM_STREAM_BLOCK_FRAMES as u32);
    // Eight seconds of 44.1 kHz in a ring of under two: the producer refills
    // as the consumer drains, and the track ends exactly once.
    let mut total = 0;
    let mut ended = Vec::new();
    for _ in 0..64 {
        total += drain(&mut reader, ring).len();
        ended.extend(run(&mut producer, &mut files, ring, &commands));
    }
    assert_eq!(
        ended,
        [Event::Ended {
            index: 0,
            faulted: false
        }]
    );
    assert!((total as i64 - 8 * 44_100).abs() < 2_000, "{total}");
}

#[test]
fn cue_restarts_the_track_and_load_replaces_a_full_ring() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[LONG_ID3, WAV]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    run(&mut producer, &mut files, ring, &commands);
    reader.sync(ring);
    let first: Vec<_> = (0..1000).filter_map(|_| reader.pop(ring)).collect();
    reader.commit(ring);
    commands.cue();
    // A reload walks the frames again.
    assert_eq!(
        run(&mut producer, &mut files, ring, &commands),
        [
            Event::Ready {
                index: 0,
                codec: 2,
                rate: 44_100
            },
            Event::Indexed {
                index: 0,
                elapsed_ms: 0
            }
        ]
    );
    let again = drain(&mut reader, ring);
    assert_eq!(again[..1000], first[..]);
    // The ring is full of the long track and the consumer has not caught up:
    // the new track's first block waits, then follows once the reader syncs.
    run(&mut producer, &mut files, ring, &commands);
    assert!(ring.free() < PCM_STREAM_BLOCK_FRAMES as u32);
    commands.load(1);
    assert_eq!(
        run(&mut producer, &mut files, ring, &commands),
        [Event::Ready {
            index: 1,
            codec: 1,
            rate: 48_000
        }]
    );
    reader.sync(ring);
    reader.commit(ring);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert_eq!(
        events,
        [Event::Ended {
            index: 1,
            faulted: false
        }]
    );
    assert_eq!(drain(&mut reader, ring), wav_pcm());
}

#[test]
fn unusable_tracks_fail_by_stage_and_silence_the_deck() {
    let (ring, commands) = (ring(), Commands::new());
    let text: &'static [u8] = b"not an audio file at all, just text";
    let mut files = Memory::new(&[WAV, text, &WAV[..40]]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    run(&mut producer, &mut files, ring, &commands);
    for (index, stage) in [(100, 1), (50, 2), (1, 3), (2, 3)] {
        commands.load(index);
        assert_eq!(
            run(&mut producer, &mut files, ring, &commands),
            [Event::Failed { index, stage }]
        );
        assert!(drain(&mut reader, ring).is_empty());
        assert_eq!(reader.rate, 0);
    }
    // A read failure mid-track ends it as faulted.
    files.fail_reads_after = Some(files.reads + 40);
    commands.load(0);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert_eq!(
        events[1..],
        [Event::Ended {
            index: 0,
            faulted: true
        }]
    );
}

#[test]
fn output_resamples_while_playing_and_counts_only_real_underruns() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[VBR_44K]);
    let mut producer = Producer::new();
    let mut output = Output::new();
    let mut packet = [PcmFrame { left: 1, right: 1 }; 48];
    output.render(ring, &mut packet, 48_000, true, 1 << 15);
    assert!(packet.iter().all(|f| *f == PcmFrame::default()));
    commands.load(0);
    run(&mut producer, &mut files, ring, &commands);
    // Paused: silence, nothing consumed.
    output.render(ring, &mut packet, 48_000, false, 1 << 15);
    assert!(packet.iter().all(|f| *f == PcmFrame::default()));
    assert_eq!(output.reader.buffered(ring), 12_000);
    // 0.2 s at 48 kHz takes 0.2 s of the 44.1 kHz source.
    for _ in 0..200 {
        output.render(ring, &mut packet, 48_000, true, 1 << 15);
    }
    let consumed = 12_000 - output.reader.buffered(ring);
    assert!((i64::from(consumed) - 8_820).abs() <= 2, "{consumed}");
    assert_eq!(output.underruns, 0);
    assert_eq!(output.played, 200 * 48);
    // Running out at the end of the track is not an underrun.
    for _ in 0..400 {
        output.render(ring, &mut packet, 48_000, true, 1 << 15);
    }
    assert_eq!(output.underruns, 0);
    assert!(packet.iter().all(|f| *f == PcmFrame::default()));
    // A track that cannot keep up is.
    let mut files = Memory::new(&[LONG_ID3]);
    let mut producer = Producer::new();
    commands.load(0);
    producer.poll(&mut files, ring, &commands, path);
    while producer.priming() {
        producer.poll(&mut files, ring, &commands, path);
    }
    for _ in 0..400 {
        output.render(ring, &mut packet, 48_000, true, 1 << 15);
    }
    assert!(output.underruns > 0);
}

#[test]
fn output_gain_follows_the_headphone_level() {
    assert_eq!(headphone_gain_q15(Some((0x3fff, 0x3fff))), 8192);
    assert_eq!(headphone_gain_q15(Some((0, 0x3fff))), 0);
    assert_eq!(headphone_gain_q15(None), 512);
    assert_eq!(headphone_gain_q15(Some((5, 0))), 512);
    assert_eq!(scale(i16::MAX, 8192), i16::MAX / 4);
    assert_eq!(scale(i16::MIN, 8192), i16::MIN / 4);
    assert_eq!(scale(-1000, 1 << 15), -1000);
}

#[test]
fn a_seek_reopens_the_track_at_its_position() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[WAV, LONG_ID3]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    // WAV: frame-exact. 100 ms at 48 kHz is frame 4800.
    commands.load(0);
    run(&mut producer, &mut files, ring, &commands);
    commands.seek(100);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert_eq!(
        events[0],
        Event::Seeked {
            index: 0,
            position_ms: 100,
            ok: true
        }
    );
    reader.sync(ring);
    assert_eq!(reader.position_ms(), 100);
    assert_eq!(drain(&mut reader, ring), wav_pcm()[4_800..]);
    assert_eq!(reader.position_ms(), 250);
    // A seek after the end revives the track.
    commands.seek(0);
    run(&mut producer, &mut files, ring, &commands);
    assert_eq!(drain(&mut reader, ring), wav_pcm());
    // MP3 behind an ID3 tag: forward, then back past the start, each epoch
    // starting at its target.
    commands.load(1);
    run(&mut producer, &mut files, ring, &commands);
    for target in [6_000, 1_000, 7_900] {
        reader.sync(ring);
        commands.seek(target);
        let events = run(&mut producer, &mut files, ring, &commands);
        assert!(
            matches!(events[0], Event::Seeked { ok: true, .. }),
            "{events:?}"
        );
        reader.sync(ring);
        assert_eq!(reader.position_ms(), target);
        // The full ring held the first block back until the reader followed.
        run(&mut producer, &mut files, ring, &commands);
        assert!(reader.pop(ring).is_some());
    }
    // Two seeks before the producer runs: the newer wins.
    commands.seek(2_000);
    commands.seek(3_000);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert!(matches!(
        events[0],
        Event::Seeked {
            position_ms: 3_000,
            ..
        }
    ));
    // Without a track there is nothing to seek.
    let mut idle = Producer::new();
    commands.seek(10);
    assert_eq!(idle.poll(&mut files, ring, &commands, path), (false, None));
}

#[test]
fn ring_keeps_its_first_storage() {
    let ring = ring();
    let other = std::vec![PcmFrame::default(); RING_STORAGE_FRAMES].into_boxed_slice();
    assert!(!ring.attach(Box::leak(other)));
    let short = std::vec![PcmFrame::default(); 8].into_boxed_slice();
    assert!(!Ring::new().attach(Box::leak(short)));
    assert!(!Ring::new().push(&[PcmFrame::default()]));
}

#[test]
fn descriptor_publication_rejects_busy_and_interleaved_reads() {
    let ring = ring();
    ring.restart_at(44_100, 123);
    let first = ring.snapshot().unwrap();
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    let tail = ring.tail.load(Ordering::Acquire);
    // Pause a writer before its first field, then after partial mutation.
    ring.descriptor_seq.fetch_add(1, Ordering::SeqCst);
    assert_eq!(ring.snapshot(), None);
    ring.origin.store(456, Ordering::SeqCst);
    assert!(!reader.sync(ring));
    assert_eq!((reader.epoch, reader.position), (first.epoch, 123));
    assert_eq!(ring.tail.load(Ordering::Acquire), tail);
    ring.origin.store(123, Ordering::SeqCst);
    ring.descriptor_seq.fetch_add(1, Ordering::SeqCst);
    // A complete restart between field reads and validation must be rejected.
    assert_eq!(ring.snapshot_with(|| ring.restart_at(48_000, 789)), None);
    assert!(reader.sync(ring));
    assert_eq!((reader.rate, reader.position), (48_000, 789));
    ring.end();
    assert!(reader.ended(ring));
    ring.restart_at(44_100, 10);
    assert!(!reader.ended(ring));
    assert!(reader.sync(ring));
    assert!(!reader.ended(ring));
}

#[test]
fn descriptor_wrap_and_full_ring_preserve_pcm_ownership() {
    let ring = ring();
    ring.head.store(u32::MAX - 99, Ordering::Relaxed);
    ring.tail.store(u32::MAX - 99, Ordering::Relaxed);
    ring.epoch.store(u32::MAX, Ordering::SeqCst);
    ring.descriptor_seq.store(u32::MAX - 1, Ordering::SeqCst);
    ring.restart_at(48_000, 10);
    assert_eq!(ring.snapshot().unwrap().epoch, 1);
    assert_eq!(ring.descriptor_seq.load(Ordering::SeqCst), 0);
    let frames = std::vec![PcmFrame { left: 12, right: 34 }; RING_FRAMES as usize];
    assert!(ring.push(&frames));
    assert_eq!(ring.free(), 0);
    ring.restart_at(44_100, 20);
    assert!(!ring.push(&[PcmFrame::default()]));
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    assert_eq!(reader.position, 20);
    assert_eq!(reader.buffered(ring), 0);
    assert_eq!(ring.free(), RING_FRAMES);
    assert!(ring.push(&frames[..10]));
    assert_eq!(drain(&mut reader, ring), frames[..10]);
}

#[test]
fn descriptor_snapshot_is_coherent_under_concurrent_restarts() {
    let ring = ring();
    let writer = std::thread::spawn(move || {
        for origin in 1..=200_000 {
            ring.restart_at(if origin % 2 == 0 { 48_000 } else { 44_100 }, origin);
            if origin % 7 == 0 {
                ring.end();
            }
        }
    });
    let mut reader = Reader::new();
    for _ in 0..200_000 {
        if reader.sync(ring) {
            assert_eq!(reader.position, reader.epoch);
            assert_eq!(
                reader.rate,
                if reader.epoch.is_multiple_of(2) {
                    48_000
                } else {
                    44_100
                }
            );
            assert_eq!(reader.tail, 0);
        }
    }
    writer.join().unwrap();
    reader.sync(ring);
    assert_eq!(reader.position, 200_000);
}

#[test]
fn slow_large_tag_prime_is_incremental_and_does_not_starve_playing_deck() {
    use std::cell::Cell;
    struct Slow {
        inner: Memory,
        clock: Cell<u64>,
    }
    impl SourceFiles for Slow {
        type File = &'static [u8];
        fn open(&mut self, p: &str) -> Option<Self::File> {
            self.inner.open(p)
        }
        fn len(&self, f: &Self::File) -> u64 {
            self.inner.len(f)
        }
        fn read_at(&mut self, f: &mut Self::File, o: u64, b: &mut [u8]) -> Option<usize> {
            self.clock.set(self.clock.get() + 500);
            self.inner.read_at(f, o, b)
        }
        fn close(&mut self, f: Self::File) {
            self.inner.close(f)
        }
        fn now_us(&self) -> u64 {
            self.clock.get()
        }
    }
    // Retain the real fixture's MP3 frames, replacing just its ID3 padding.
    let old_tag = 10
        + LONG_ID3[6..10]
            .iter()
            .fold(0usize, |n, b| (n << 7) | usize::from(*b));
    let tag_len = 512 * 1024usize;
    let mut tagged = std::vec![0u8;tag_len+10];
    tagged[..6].copy_from_slice(b"ID3\x04\x00\x00");
    for (i, b) in tagged[6..10].iter_mut().enumerate() {
        *b = ((tag_len >> (7 * (3 - i))) & 127) as u8;
    }
    tagged.extend_from_slice(&LONG_ID3[old_tag..]);
    let tagged = Box::leak(tagged.into_boxed_slice());
    let mut files = [
        Slow {
            inner: Memory::new(&[LONG_ID3]),
            clock: Cell::new(0),
        },
        Slow {
            inner: Memory::new(&[tagged]),
            clock: Cell::new(0),
        },
    ];
    let rings = [ring(), ring()];
    let commands = [Commands::new(), Commands::new()];
    let mut producers = [Producer::new(), Producer::new()];
    commands[0].load(0);
    run(
        &mut producers[0],
        &mut files[0].inner,
        rings[0],
        &commands[0],
    );
    let mut reader = Reader::new();
    reader.sync(rings[0]);
    commands[1].load(0);
    let mut primed = false;
    let mut rounds = 0;
    let mut minimum = RING_FRAMES;
    let mut max_reads = 0;
    for turn in 0..10_000 {
        rounds += 1;
        let before_time = files[0].clock.get() + files[1].clock.get();
        let order = crate::producer_schedule::order(rings, [true, false], [0, 0], turn % 2 == 0);
        assert_eq!(order, [0, 1]);
        for i in order {
            let reads = files[i].inner.reads;
            let (_, event) = producers[i].poll(&mut files[i], rings[i], &commands[i], path);
            max_reads = max_reads.max(files[i].inner.reads - reads);
            if i == 1 && matches!(event, Some(Event::Ready { .. })) {
                primed = true;
            }
        }
        let elapsed = files[0].clock.get() + files[1].clock.get() - before_time + 1000;
        let frames = (elapsed * 44_100).div_ceil(1_000_000);
        for _ in 0..frames {
            assert!(
                reader.pop(rings[0]).is_some(),
                "playing source starved while priming other deck"
            );
        }
        reader.commit(rings[0]);
        minimum = minimum.min(reader.buffered(rings[0]));
        if primed {
            break;
        }
    }
    assert!(primed);
    assert!(rings[1].prime_max_us.load(Ordering::Relaxed) >= 1000);
    // The decoder may skip the complete ID3 padding by offset; require
    // continuation across turns without assuming an inefficient linear scan.
    assert!(rounds > 1);
    assert!(max_reads <= 2, "per-turn read budget exceeded: {max_reads}");
    assert!(
        minimum > RING_FRAMES / 2,
        "unexpectedly low headroom: {minimum}"
    );
    // Scheduling compares time coverage, not raw frame counts.
    rings[0].restart(48_000);
    rings[1].restart(44_100);
    assert_eq!(
        crate::producer_schedule::order(rings, [false, true], [0, 0], false),
        [1, 0]
    );
}

/// The WAV fixture's PCM as a 24-bit WAVE_FORMAT_EXTENSIBLE file, each frame
/// `repeat` times at `rate`.
fn wav24(rate: u32, repeat: usize) -> &'static [u8] {
    let pcm = wav_pcm();
    let data = (pcm.len() * repeat * 6) as u32;
    let mut file = Vec::new();
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(4 + 48 + 8 + data).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&0xfffeu16.to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&rate.to_le_bytes());
    file.extend_from_slice(&(rate * 6).to_le_bytes());
    file.extend_from_slice(&6u16.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(&22u16.to_le_bytes());
    file.extend_from_slice(&24u16.to_le_bytes());
    file.extend_from_slice(&3u32.to_le_bytes());
    file.extend_from_slice(&[
        1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    file.extend_from_slice(b"data");
    file.extend_from_slice(&data.to_le_bytes());
    for frame in &pcm {
        for _ in 0..repeat {
            for sample in [frame.left, frame.right] {
                file.push(0);
                file.extend_from_slice(&sample.to_le_bytes());
            }
        }
    }
    Box::leak(file.into_boxed_slice())
}

/// The WAV fixture's PCM as a 16-bit big-endian AIFF file at 48 kHz.
fn aiff16() -> &'static [u8] {
    let pcm = wav_pcm();
    let data = (pcm.len() * 4) as u32;
    let mut file = Vec::new();
    file.extend_from_slice(b"FORM");
    file.extend_from_slice(&(4 + 26 + 16 + data).to_be_bytes());
    file.extend_from_slice(b"AIFFCOMM");
    file.extend_from_slice(&18u32.to_be_bytes());
    file.extend_from_slice(&2u16.to_be_bytes());
    file.extend_from_slice(&(pcm.len() as u32).to_be_bytes());
    file.extend_from_slice(&16u16.to_be_bytes());
    file.extend_from_slice(&[0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0]);
    file.extend_from_slice(b"SSND");
    file.extend_from_slice(&(8 + data).to_be_bytes());
    file.extend_from_slice(&[0; 8]);
    for frame in &pcm {
        file.extend_from_slice(&frame.left.to_be_bytes());
        file.extend_from_slice(&frame.right.to_be_bytes());
    }
    Box::leak(file.into_boxed_slice())
}

#[test]
fn wav_24_bit_and_aiff_tracks_reach_the_ring_bit_exact() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[wav24(48_000, 1), aiff16()]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    for index in [0, 1] {
        commands.load(index);
        let events = run(&mut producer, &mut files, ring, &commands);
        assert_eq!(
            events,
            [
                Event::Ready {
                    index,
                    codec: 1,
                    rate: 48_000
                },
                Event::Ended {
                    index,
                    faulted: false
                }
            ]
        );
        assert_eq!(drain(&mut reader, ring), wav_pcm());
    }
}

#[test]
fn a_96_khz_track_is_halved_to_48_khz() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[wav24(96_000, 2)]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert_eq!(
        events[0],
        Event::Ready {
            index: 0,
            codec: 1,
            rate: 48_000
        }
    );
    assert_eq!(drain(&mut reader, ring).len(), wav_pcm().len());
}

#[test]
fn a_96_khz_flac_track_is_halved_to_48_khz() {
    let (ring, commands) = (ring(), Commands::new());
    let mut files = Memory::new(&[fixture!("deep.flac")]);
    let mut producer = Producer::new();
    let mut reader = Reader::new();
    commands.load(0);
    let events = run(&mut producer, &mut files, ring, &commands);
    assert_eq!(
        events[0],
        Event::Ready {
            index: 0,
            codec: 3,
            rate: 48_000
        }
    );
    assert_eq!(drain(&mut reader, ring).len(), wav_pcm().len());
}

#[test]
fn riff_metadata_walk_yields_between_chunks() {
    let mut wav = std::vec::Vec::from(&WAV[..12]);
    for _ in 0..300 {
        wav.extend_from_slice(b"JUNK\x00\x00\x00\x00");
    }
    wav.extend_from_slice(&WAV[12..]);
    let len = wav.len() as u32 - 8;
    wav[4..8].copy_from_slice(&len.to_le_bytes());
    let fixture = Box::leak(wav.into_boxed_slice());
    let mut files = Memory::new(&[fixture]);
    let ring = ring();
    let commands = Commands::new();
    let mut producer = Producer::new();
    commands.load(0);
    let mut ready = false;
    for turn in 0..1000 {
        let reads = files.reads;
        let (busy, event) = producer.poll(&mut files, ring, &commands, path);
        assert!(busy);
        if turn < 300 {
            assert!(files.reads - reads <= 1);
            assert!(event.is_none());
        }
        if matches!(event, Some(Event::Ready { .. })) {
            ready = true;
            break;
        }
    }
    assert!(ready);
    let mut reader = Reader::new();
    run(&mut producer, &mut files, ring, &commands);
    assert_eq!(drain(&mut reader, ring), wav_pcm());
}

#[test]
fn producer_priority_uses_rate_and_pitch_time_coverage() {
    let rings = [ring(), ring()];
    rings[0].restart(44_100);
    rings[1].restart(48_000);
    let frames = std::vec![PcmFrame::default();2000];
    assert!(rings[0].push(&frames));
    assert!(rings[1].push(&frames));
    assert_eq!(
        crate::producer_schedule::order(rings, [true, true], [0, 0], false),
        [1, 0]
    );
    assert_eq!(
        crate::producer_schedule::order(rings, [true, true], [1000, 0], false),
        [0, 1]
    );
    assert_eq!(rings[0].low_supply_us.load(Ordering::Relaxed), u32::MAX);
    rings[0].record_supply(0);
    let first = rings[0].low_supply_us.load(Ordering::Relaxed);
    rings[0].record_supply(1000);
    assert!(rings[0].low_supply_us.load(Ordering::Relaxed) < first);
}

/// A far MP3 seek decodes from the start of the file until the frame walk
/// has run; with it, CBR, Xing-tagged VBR and untagged VBR seeks resume at
/// an indexed frame. Untagged VBR resets the codec there and counts the
/// walked frames itself. The PCM after the seek is identical either way.
#[test]
fn the_mp3_frame_walk_makes_a_far_seek_cheap() {
    const TARGET_MS: u32 = 7_000;
    fn seek(
        producer: &mut Producer<&'static [u8]>,
        files: &mut Memory,
        ring: &Ring,
        commands: &Commands,
    ) -> (usize, Vec<PcmFrame>) {
        let before = files.reads;
        commands.seek(TARGET_MS);
        let mut reads = None;
        for _ in 0..100_000 {
            if let (_, Some(Event::Seeked { ok, .. })) = producer.poll(files, ring, commands, path)
            {
                assert!(ok);
                reads = Some(files.reads - before);
                break;
            }
        }
        let reads = reads.expect("the seek completes");
        let mut reader = Reader::new();
        reader.sync(ring);
        assert_eq!(reader.position_ms(), TARGET_MS);
        let mut frames = Vec::new();
        while frames.len() < 4_096 {
            run(producer, files, ring, commands);
            reader.sync(ring);
            while let Some(frame) = reader.pop(ring) {
                frames.push(frame);
            }
            reader.commit(ring);
        }
        (reads, frames)
    }
    for data in [
        fixture!("long.mp3"),
        LONG_ID3,
        fixture!("long-vbr-untagged.mp3"),
    ] {
        // Cold: seek as soon as the load is ready, before the walk runs
        // (it only runs while the ring is full).
        let (ring, commands) = (ring(), Commands::new());
        let mut files = Memory::new(&[data]);
        let mut producer = Producer::new();
        commands.load(0);
        while !matches!(
            producer.poll(&mut files, ring, &commands, path).1,
            Some(Event::Ready { .. })
        ) {}
        assert!(!producer.indexed());
        let (cold_reads, cold) = seek(&mut producer, &mut files, ring, &commands);

        let (ring, commands) = (self::ring(), Commands::new());
        let mut files = Memory::new(&[data]);
        let mut producer = Producer::new();
        commands.load(0);
        // Once the ring is full the producer stays busy with the walk, one
        // read per turn, until the end of the file.
        run(&mut producer, &mut files, ring, &commands);
        assert!(producer.indexed());
        let (busy, event) = producer.poll(&mut files, ring, &commands, path);
        assert!(!busy && event.is_none());
        let (warm_reads, warm) = seek(&mut producer, &mut files, ring, &commands);
        assert!(
            warm_reads * 4 < cold_reads,
            "indexed seek {warm_reads} reads, cold {cold_reads}"
        );
        assert_eq!(warm, cold);
    }
}

/// Source frame `n` as a recognizable PCM value.
fn numbered(n: u32) -> PcmFrame {
    PcmFrame {
        left: (n % 30_000) as i16,
        right: -((n % 30_000) as i16),
    }
}

/// Pushes source frames `from..from + count` (fits the ring).
fn feed(ring: &Ring, from: u32, count: u32) {
    let frames: Vec<PcmFrame> = (from..from + count).map(numbered).collect();
    assert!(ring.push(&frames));
}

/// The source frame numbers of the next `count` frames, before any crossfade.
fn take(reader: &mut Reader, ring: &Ring, count: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for _ in 0..count {
        let frame = reader.next_source_frame(ring).expect("a frame");
        out.push(frame.left as u32);
    }
    reader.commit(ring);
    out
}

fn span(from: u32, to: u32) -> Vec<u32> {
    (from..to).collect()
}

#[test]
fn a_loop_replays_its_history_exactly_and_exits_into_the_ring() {
    let ring = ring();
    ring.restart_at(44_100, 1_000);
    feed(ring, 1_000, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    assert_eq!(take(&mut reader, ring, 500), span(1_000, 1_500));
    // Loop In behind the playhead, Loop Out ahead of it.
    reader.set_loop(1_200, 1_600);
    let played = take(&mut reader, ring, 1_000);
    let expected = [
        span(1_500, 1_600),
        span(1_200, 1_600),
        span(1_200, 1_600),
        span(1_200, 1_300),
    ]
    .concat();
    assert_eq!(played, expected);
    // The ring waits at the loop end while the history replays.
    assert_eq!(reader.buffered(ring), 20_000 - 600);
    assert_eq!(reader.position_ms(), 1_300 * 1000 / 44_100);
    assert!(reader.looping());
    // Exit: the rest of the loop from the history, then the ring onwards.
    reader.clear_loop();
    assert_eq!(take(&mut reader, ring, 400), span(1_300, 1_700));
    assert!(!reader.looping());
    assert_eq!(reader.buffered(ring), 20_000 - 700);
}

#[test]
fn a_loop_out_just_behind_the_playhead_wraps_at_once() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_500);
    // The reported position rounds down to the millisecond.
    reader.set_loop(1_000, 1_498);
    assert_eq!(
        take(&mut reader, ring, 600),
        [span(1_000, 1_498), span(1_000, 1_102)].concat()
    );
}

#[test]
fn a_longer_loop_plays_on_from_the_ring_before_it_wraps() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_000);
    reader.set_loop(500, 1_000);
    assert_eq!(take(&mut reader, ring, 200), span(500, 700));
    // Loop Double while replaying: history up to the ring, the ring to the
    // new end, then the wrap.
    reader.set_loop(500, 1_500);
    assert_eq!(
        take(&mut reader, ring, 1_000),
        [span(700, 1_500), span(500, 700)].concat()
    );
}

#[test]
fn a_loop_start_before_the_history_is_reported_once_and_played_through() {
    let ring = ring();
    ring.restart_at(44_100, 5_000);
    feed(ring, 5_000, 4_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 100);
    // Loop In before this epoch (the playhead was seeked past it).
    reader.set_loop(4_000, 5_200);
    assert_eq!(take(&mut reader, ring, 150), span(5_100, 5_250));
    assert_eq!(reader.take_loop_miss(90), Some(90));
    assert_eq!(reader.take_loop_miss(90), None);
    // The caller seeks to the loop start (landing one frame late); from then
    // on the history holds the whole loop and every wrap is seamless.
    ring.restart_at(44_100, 4_001);
    feed(ring, 4_001, 4_000);
    assert!(reader.sync(ring));
    assert_eq!(
        take(&mut reader, ring, 1_300),
        [span(4_001, 5_200), span(4_001, 4_102)].concat()
    );
    assert_eq!(reader.take_loop_miss(90), None);
}

#[test]
fn a_loop_older_than_the_history_is_reported() {
    let ring = ring();
    ring.restart_at(48_000, 0);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    let mut next = 0;
    while next < HISTORY_FRAMES + 2_000 {
        feed(ring, next, 1_000);
        next += 1_000;
        take(&mut reader, ring, 1_000);
    }
    feed(ring, next, 1_000);
    // [100, HISTORY + 2_500): its start fell out of the history.
    reader.set_loop(100, next + 500);
    take(&mut reader, ring, 600);
    assert_eq!(reader.take_loop_miss(2), Some(2));
}

#[test]
fn a_loop_end_past_the_end_of_the_track_wraps_at_the_last_frame() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    ring.end();
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 3_800);
    // 4 BEAT near the end of the track: the loop end is never reached.
    reader.set_loop(2_000, 50_000);
    assert_eq!(
        take(&mut reader, ring, 4_200),
        [span(3_800, 4_000), span(2_000, 4_000), span(2_000, 4_000)].concat()
    );
    assert!(reader.looping());
    // Exit: the rest of the history, then the track finishes.
    assert_eq!(take(&mut reader, ring, 100), span(2_000, 2_100));
    reader.clear_loop();
    assert_eq!(take(&mut reader, ring, 1_900), span(2_100, 4_000));
    assert!(!reader.looping());
    assert_eq!(reader.pop(ring), None);
}

#[test]
fn a_loop_set_at_the_very_end_lets_the_track_finish() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    ring.end();
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 3_900);
    reader.set_loop(3_900, 50_000);
    assert_eq!(take(&mut reader, ring, 100), span(3_900, 4_000));
    assert_eq!(reader.pop(ring), None);
    assert!(!reader.looping());
}

#[test]
fn a_seek_past_the_loop_end_returns_to_the_loop() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_100);
    reader.set_loop(1_000, 1_200);
    // Beat Jump past the loop end: a new epoch, without the loop start.
    ring.restart_at(44_100, 3_000);
    feed(ring, 3_000, 4_000);
    assert!(reader.sync(ring));
    assert_eq!(take(&mut reader, ring, 10), span(3_000, 3_010));
    assert_eq!(reader.take_loop_miss(22), Some(22));
    // The engine's seek to the start: from there the loop replays.
    ring.restart_at(44_100, 1_000);
    feed(ring, 1_000, 4_000);
    assert!(reader.sync(ring));
    assert_eq!(
        take(&mut reader, ring, 500),
        [span(1_000, 1_200), span(1_000, 1_200), span(1_000, 1_100)].concat()
    );
    assert_eq!(reader.take_loop_miss(22), None);
}

/// The left channel of the next `count` frames as played.
fn played(reader: &mut Reader, ring: &Ring, count: u32) -> Vec<i32> {
    let frames: Vec<PcmFrame> = (0..count)
        .map(|_| reader.pop(ring).expect("a frame"))
        .collect();
    reader.commit(ring);
    frames.iter().map(|frame| i32::from(frame.left)).collect()
}

fn largest_step(samples: &[i32]) -> i32 {
    samples
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .max()
        .unwrap_or(0)
}

#[test]
fn a_loop_wrap_crossfades_without_a_step_and_then_plays_exactly() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    assert_eq!(
        played(&mut reader, ring, 2_000),
        (0..2_000).collect::<Vec<i32>>()
    );
    // A ramp makes the raw wrap a step of 1000, from 1999 back to 1000.
    reader.set_loop(1_000, 2_000);
    let total = i32::from(LOOP_CROSSFADE_FRAMES);
    let wrap = played(&mut reader, ring, LOOP_CROSSFADE_FRAMES as u32);
    // It opens on the frame that would have followed the wrap, so nothing steps.
    assert_eq!(wrap[0], 2_000);
    assert!(
        largest_step(&wrap) <= 1_000 / total + 2,
        "{}",
        largest_step(&wrap)
    );
    // After the fade the loop plays its exact frames, up to the next wrap.
    let exact = played(&mut reader, ring, 1_000 - LOOP_CROSSFADE_FRAMES as u32);
    assert_eq!(exact, (1_000 + total..2_000).collect::<Vec<i32>>());
    // Every later wrap is the same: the history keeps the raw frames.
    let again = played(&mut reader, ring, LOOP_CROSSFADE_FRAMES as u32);
    assert_eq!(again, wrap);
    // The ring still waits at the loop end, and exit plays on from it.
    assert_eq!(reader.buffered(ring), 6_000);
    reader.clear_loop();
    let rest = played(&mut reader, ring, 1_000 - LOOP_CROSSFADE_FRAMES as u32);
    assert_eq!(rest, (1_000 + total..2_000).collect::<Vec<i32>>());
    assert_eq!(
        played(&mut reader, ring, 10),
        (2_000..2_010).collect::<Vec<i32>>()
    );
}

#[test]
fn a_short_loop_crossfades_over_half_its_length() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    played(&mut reader, ring, 1_100);
    reader.set_loop(1_000, 1_100);
    let wrap = played(&mut reader, ring, 100);
    assert!(
        largest_step(&wrap) <= 100 / 50 + 2,
        "{}",
        largest_step(&wrap)
    );
    assert_eq!(&wrap[50..], (1_050..1_100).collect::<Vec<i32>>());
}

#[test]
fn a_wrap_at_the_end_of_the_track_fades_from_the_last_frame() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 4_000);
    ring.end();
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    played(&mut reader, ring, 4_000);
    // No audio follows the wrap point: the last frame played is held.
    reader.set_loop(2_000, 50_000);
    let wrap = played(&mut reader, ring, LOOP_CROSSFADE_FRAMES as u32);
    assert_eq!(wrap[0], 3_999);
    assert!(largest_step(&wrap) <= 2_000 / i32::from(LOOP_CROSSFADE_FRAMES) + 2);
}

/// Plays `samples` output frames of a gesture, moving the platter `ticks` per
/// 256 frames; returns the left channel. Three ticks are about normal speed.
fn scratched(reader: &mut Reader, ring: &Ring, samples: u32, ticks: i16) -> Vec<i32> {
    let mut out = Vec::new();
    for sample in 0..samples {
        if sample % 256 == 0 {
            reader.scratch_jog(ticks);
        }
        out.push(i32::from(
            reader.pop(ring).expect("a gesture never starves").left,
        ));
    }
    reader.commit(ring);
    out
}

/// Frames of the fade each change of audio takes.
const FADE: usize = LOOP_CROSSFADE_FRAMES as usize;

#[test]
fn a_held_jog_fades_to_silence_and_release_resumes_where_it_was() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_000);
    let buffered = reader.buffered(ring);
    reader.begin_scratch(true);
    assert!(reader.scratching() && reader.looping());
    let held = scratched(&mut reader, ring, 2_000, 0);
    assert!(held[0] != 0, "fades out");
    assert!(held[FADE..].iter().all(|v| *v == 0));
    assert_eq!(
        reader.buffered(ring),
        buffered,
        "a held platter takes nothing"
    );
    assert_eq!(reader.position_ms(), 999 * 1000 / 44_100);
    reader.end_scratch(true);
    assert!(!reader.scratching());
    assert_eq!(take(&mut reader, ring, 3), [999, 1_000, 1_001]);
}

#[test]
fn a_backward_gesture_plays_the_history_in_reverse_and_release_plays_on_from_there() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 10_000);
    reader.begin_scratch(true);
    scratched(&mut reader, ring, FADE as u32, 0);
    let played = scratched(&mut reader, ring, 4_096, -3);
    let moving = &played[FADE + 256..];
    assert!(
        moving.windows(2).all(|pair| pair[1] <= pair[0]),
        "runs backward"
    );
    assert!(moving[0] > 9_000, "{}", moving[0]);
    let head = *moving.last().unwrap();
    assert!((6_000..7_000).contains(&head), "{head}");
    assert_eq!(reader.buffered(ring), 10_000, "the ring waits");
    // The platter coasts to a stop, and the frames from the head on are exact.
    let coast = scratched(&mut reader, ring, 4_096, 0);
    assert_eq!(*coast.last().unwrap(), 0, "stopped");
    let at = reader.cursor();
    assert!((5_000..head as u32).contains(&at), "{at} from {head}");
    reader.end_scratch(true);
    let resumed = take(&mut reader, ring, 10_000 - at + 5);
    assert_eq!(resumed, span(at, 10_005));
}

#[test]
fn a_forward_gesture_takes_the_ring_and_release_plays_on_without_a_gap() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_000);
    reader.begin_scratch(true);
    scratched(&mut reader, ring, FADE as u32, 0);
    let played = scratched(&mut reader, ring, 4_096, 3);
    let moving = &played[FADE + 256..];
    assert!(
        moving.windows(2).all(|pair| pair[1] >= pair[0]),
        "runs forward"
    );
    assert!(*moving.last().unwrap() > 4_000);
    assert!(
        reader.buffered(ring) < 19_000 - 3_000,
        "the ring fed the gesture"
    );
    scratched(&mut reader, ring, 4_096, 0);
    let at = reader.cursor();
    reader.end_scratch(true);
    assert_eq!(take(&mut reader, ring, 500), span(at, at + 500));
}

#[test]
fn half_a_platter_turn_moves_half_a_turn_of_normal_play() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 30_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 30_000);
    feed(ring, 30_000, 30_000);
    take(&mut reader, ring, 30_000);
    reader.begin_scratch(false);
    // 512 ticks, about 3 per 256 frames: 0.9 s of a 44.1 kHz track.
    for _ in 0..170 {
        scratched(&mut reader, ring, 256, -3);
    }
    scratched(&mut reader, ring, 2_048, 0);
    let moved = 60_000 - reader.cursor();
    assert!(moved.abs_diff(39_690) < 1_500, "{moved}");
}

#[test]
fn a_gesture_stops_at_both_edges_of_the_audio() {
    let ring = ring();
    ring.restart_at(44_100, 1_000);
    feed(ring, 1_000, 500);
    ring.end();
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 200);
    reader.begin_scratch(false);
    // Far backward: never before this epoch's first frame.
    let back = scratched(&mut reader, ring, 4_096, -12);
    assert!(back.iter().all(|v| *v < 1_500));
    assert_eq!(*back.last().unwrap(), 0, "silent at the edge");
    assert!(reader.cursor() <= 1_001);
    // Far forward: never past the last frame of the track.
    let forward = scratched(&mut reader, ring, 8_192, 12);
    assert!(forward.iter().all(|v| *v < 1_500));
    assert_eq!(*forward.last().unwrap(), 0, "silent at the edge");
    assert!(reader.cursor() >= 1_498);
    assert_eq!(reader.buffered(ring), 0);
    assert!(
        reader.looping(),
        "the jog keeps a finished track from stopping"
    );
    reader.end_scratch(true);
}

#[test]
fn a_new_source_ends_the_gesture_and_a_released_loop_still_wraps() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 3_000);
    reader.set_loop(2_000, 3_000);
    reader.begin_scratch(true);
    scratched(&mut reader, ring, 2_048, -3);
    scratched(&mut reader, ring, 4_096, 0);
    let at = reader.cursor();
    assert!(at < 2_000, "scratched back past the loop start: {at}");
    // Release before the loop: it plays up to the end and wraps as usual.
    reader.end_scratch(true);
    let until_end = 3_000 - at;
    assert_eq!(take(&mut reader, ring, until_end), span(at, 3_000));
    // The loop start stays in this epoch's history, so the wrap replays it.
    assert_eq!(take(&mut reader, ring, 100), span(2_000, 2_100));
    reader.begin_scratch(true);
    ring.restart_at(44_100, 6_000);
    feed(ring, 6_000, 100);
    assert!(reader.sync(ring));
    assert!(!reader.scratching());
    assert_eq!(reader.position_ms(), 6_000 * 1000 / 44_100);
}

#[test]
fn touch_stop_turn_and_release_never_step_the_audio() {
    let ring = ring();
    ring.restart_at(44_100, 10_000);
    feed(ring, 10_000, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    let mut out = played(&mut reader, ring, 5_000);
    // A hard edge here would step by about 15 000.
    reader.begin_scratch(true);
    out.extend(scratched(&mut reader, ring, 1_024, 0));
    assert_eq!(*out.last().unwrap(), 0, "silent while held");
    out.extend(scratched(&mut reader, ring, 2_048, -3));
    out.extend(scratched(&mut reader, ring, 4_096, 0));
    assert_eq!(*out.last().unwrap(), 0, "silent after the platter stopped");
    // Release from silence.
    reader.end_scratch(true);
    out.extend(played(&mut reader, ring, 1_024));
    assert!(*out.last().unwrap() != 0);
    // Touch and turn at once, then release while the platter moves.
    reader.begin_scratch(true);
    out.extend(scratched(&mut reader, ring, 2_048, 3));
    reader.end_scratch(true);
    out.extend(played(&mut reader, ring, 1_024));
    assert!(largest_step(&out) < 100, "{}", largest_step(&out));
}

#[test]
fn a_paused_deck_starts_from_silence_and_fades_before_it_stops() {
    let ring = ring();
    ring.restart_at(44_100, 10_000);
    feed(ring, 10_000, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    played(&mut reader, ring, 3_000);
    // The last frame played is long gone when a paused deck is touched.
    reader.begin_scratch(false);
    assert!(scratched(&mut reader, ring, 256, 0).iter().all(|v| *v == 0));
    let mut out = scratched(&mut reader, ring, 1_024, -3);
    assert!(*out.last().unwrap() != 0);
    let mut blocks = 0;
    loop {
        reader.end_scratch(false);
        if !reader.scratching() {
            break;
        }
        out.extend(scratched(&mut reader, ring, 128, 0));
        blocks += 1;
        assert!(blocks < 5, "ends after its fade");
    }
    assert!(
        out.last().unwrap().abs() < 100,
        "faded before the frames stop"
    );
    assert!(largest_step(&out) < 100, "{}", largest_step(&out));
    let at = reader.cursor();
    assert_eq!(take(&mut reader, ring, 50), span(at, at + 50));
}

#[test]
fn a_phase_jump_back_replays_the_history_and_plays_on_into_the_ring() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    assert_eq!(take(&mut reader, ring, 5_000), span(0, 5_000));
    assert!(reader.shift(ring, -3_000));
    assert_eq!(take(&mut reader, ring, 4_000), span(2_000, 6_000));
    // From the history while it trails, then the ring takes over.
    assert_eq!(reader.buffered(ring), 20_000 - 6_000);
    // Before the start of the history there is nothing to jump to.
    assert!(!reader.shift(ring, -6_001));
    assert_eq!(take(&mut reader, ring, 10), span(6_000, 6_010));
}

#[test]
fn a_phase_jump_forward_skips_buffered_frames_and_the_history_starts_there() {
    let ring = ring();
    ring.restart_at(44_100, 1_000);
    feed(ring, 1_000, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    assert_eq!(take(&mut reader, ring, 1_000), span(1_000, 2_000));
    // More than the ring holds is refused.
    assert!(!reader.shift(ring, 19_001));
    assert!(reader.shift(ring, 4_000));
    assert_eq!(take(&mut reader, ring, 1_000), span(6_000, 7_000));
    assert_eq!(reader.buffered(ring), 20_000 - 6_000);
    // The skipped frames are not in the history: a jump back stops at the jump.
    assert!(!reader.shift(ring, -1_001));
    assert!(reader.shift(ring, -1_000));
    assert_eq!(take(&mut reader, ring, 10), span(6_000, 6_010));
}

#[test]
fn a_phase_jump_waits_out_a_loop_and_a_gesture() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 3_000);
    reader.set_loop(1_000, 4_000);
    assert!(!reader.shift(ring, -500));
    reader.clear_loop();
    reader.begin_scratch(true);
    assert!(!reader.shift(ring, -500));
    reader.end_scratch(true);
    assert!(reader.shift(ring, -500));
}

#[test]
fn a_phase_jump_crossfades_without_a_step_both_ways() {
    let ring = ring();
    ring.restart_at(44_100, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    played(&mut reader, ring, 5_000);
    let total = i32::from(LOOP_CROSSFADE_FRAMES);
    // Back by 1000 frames: the ramp would step by 1000.
    assert!(reader.shift(ring, -1_000));
    let back = played(&mut reader, ring, 2 * LOOP_CROSSFADE_FRAMES as u32);
    assert_eq!(
        back[0], 5_000,
        "opens on the frame that would have followed"
    );
    assert!(
        largest_step(&back) <= 1_000 / total + 2,
        "{}",
        largest_step(&back)
    );
    assert_eq!(*back.last().unwrap(), 4_000 + 2 * total - 1);
    // Forward by 3000: the held last frame ramps into the frames after the jump, which
    // run on by a frame a frame meanwhile.
    let at = 4_000 + 2 * total as u32;
    assert!(reader.shift(ring, 3_000));
    let ahead = played(&mut reader, ring, 2 * LOOP_CROSSFADE_FRAMES as u32);
    assert!(
        largest_step(&ahead) <= (3_000 + 2 * total) / total + 2,
        "{}",
        largest_step(&ahead)
    );
    assert_eq!(*ahead.last().unwrap(), (at + 3_000) as i32 + 2 * total - 1);
}

/// Frames of Censor's fade in and out.
const CENSOR_FADE: usize = CENSOR_FADE_FRAMES as usize;

#[test]
fn censor_plays_backwards_from_the_heard_frame_and_returns_to_the_running_deck() {
    let ring = ring();
    ring.restart_at(48_000, 0);
    feed(ring, 0, 20_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 5_000);
    reader.set_censor(true);
    assert!(reader.censoring());
    let held = played(&mut reader, ring, 2_000);
    // Both lines start at the press, so the fade in has no step.
    assert!(
        largest_step(&held[..CENSOR_FADE]) <= 4,
        "{}",
        largest_step(&held)
    );
    // Then the history backwards, from the frame heard last.
    for (k, &sample) in held.iter().enumerate().skip(CENSOR_FADE) {
        assert_eq!(sample, 4_999 - k as i32);
    }
    // The deck ran on underneath, and its position with it; the screen shows the
    // backward audio's.
    assert_eq!(reader.position_ms(), 7_000 * 1000 / 48_000);
    assert_eq!(reader.censor_ms(), Some(3_000 * 1000 / 48_000));
    reader.set_censor(false);
    assert_eq!(reader.censor_ms(), None);
    let released = played(&mut reader, ring, 600);
    assert!(
        largest_step(&released) <= 6_000 / CENSOR_FADE as i32 + 2,
        "{}",
        largest_step(&released)
    );
    assert_eq!(released[CENSOR_FADE - 1], 7_000 + CENSOR_FADE as i32 - 1);
    assert_eq!(released[599], 7_599);
    assert!(!reader.censoring());
}

#[test]
fn censor_fades_to_silence_where_the_history_ends() {
    let ring = ring();
    ring.restart_at(48_000, 0);
    feed(ring, 0, 4_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 300);
    reader.set_censor(true);
    let held = played(&mut reader, ring, 800);
    // 300 frames back to the track's start, the edge fade, then silence.
    assert!(held[CENSOR_FADE..].iter().all(|&sample| sample == 0));
    assert!(reader.censoring());
    assert_eq!(reader.censor_stats(), [1, 300, 1, 0]);
    assert_eq!(reader.position_ms(), 1_100 * 1000 / 48_000);
}

#[test]
fn the_jog_and_a_new_source_end_censor() {
    let ring = ring();
    ring.restart_at(48_000, 0);
    feed(ring, 0, 8_000);
    let mut reader = Reader::new();
    assert!(reader.sync(ring));
    take(&mut reader, ring, 1_000);
    reader.set_censor(true);
    played(&mut reader, ring, 100);
    reader.begin_scratch(true);
    assert!(!reader.censoring());
    // Held through the gesture, it does not start under the jog.
    reader.set_censor(true);
    assert!(!reader.censoring());
    reader.end_scratch(true);
    reader.set_censor(true);
    assert!(reader.censoring());
    ring.restart_at(48_000, 2_000);
    feed(ring, 2_000, 1_000);
    assert!(reader.sync(ring));
    assert!(!reader.censoring());
    assert_eq!(reader.censor_stats()[0], 2);
    assert_eq!(reader.censor_stats()[3], 2, "the jog and the new source");
    // Still held after the seek, it does not start again over the new history,
    // which holds nothing behind the heard frame; a fresh press does.
    reader.set_censor(true);
    take(&mut reader, ring, 100);
    assert!(!reader.censoring());
    reader.set_censor(false);
    reader.set_censor(true);
    assert!(reader.censoring());
    played(&mut reader, ring, 50);
    assert_eq!(reader.censor_stats()[0], 3);
    assert_eq!(
        reader.censor_stats()[2],
        0,
        "the fresh press starts inside the history"
    );
}

/// A 16-bit big-endian AIFF file of `pcm` at `rate`: `COMM` declares `declared` frames,
/// `SSND` holds the frames after `offset` zero bytes, then `padding` bytes of 0x55, and
/// comes first with `sound_first`.
fn aiff_with(
    pcm: &[PcmFrame],
    rate: [u8; 10],
    declared: u32,
    offset: u32,
    padding: usize,
    sound_first: bool,
) -> &'static [u8] {
    let mut common = Vec::new();
    common.extend_from_slice(b"COMM");
    common.extend_from_slice(&18u32.to_be_bytes());
    common.extend_from_slice(&2u16.to_be_bytes());
    common.extend_from_slice(&declared.to_be_bytes());
    common.extend_from_slice(&16u16.to_be_bytes());
    common.extend_from_slice(&rate);
    let mut sound = Vec::new();
    let data = 8 + offset as usize + pcm.len() * 4 + padding;
    sound.extend_from_slice(b"SSND");
    sound.extend_from_slice(&(data as u32).to_be_bytes());
    sound.extend_from_slice(&offset.to_be_bytes());
    sound.extend_from_slice(&512u32.to_be_bytes());
    sound.extend(std::iter::repeat_n(0, offset as usize));
    for frame in pcm {
        sound.extend_from_slice(&frame.left.to_be_bytes());
        sound.extend_from_slice(&frame.right.to_be_bytes());
    }
    sound.extend(std::iter::repeat_n(0x55, padding));
    if data % 2 == 1 {
        sound.push(0);
    }
    let mut file = Vec::new();
    file.extend_from_slice(b"FORM");
    file.extend_from_slice(&((4 + common.len() + sound.len()) as u32).to_be_bytes());
    file.extend_from_slice(b"AIFF");
    if sound_first {
        file.extend_from_slice(&sound);
        file.extend_from_slice(&common);
    } else {
        file.extend_from_slice(&common);
        file.extend_from_slice(&sound);
    }
    Box::leak(file.into_boxed_slice())
}

const AIFF_48K: [u8; 10] = [0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0];
const AIFF_96K: [u8; 10] = [0x40, 0x0f, 0xbb, 0x80, 0, 0, 0, 0, 0, 0];

/// Loads `file` and gives what reached the ring, once it reported ready.
fn play_one(file: &'static [u8]) -> Vec<PcmFrame> {
    let mut files = Memory::new(&[file]);
    let (ring, commands) = (ring(), Commands::new());
    commands.load(0);
    let events = run(&mut Producer::new(), &mut files, ring, &commands);
    assert!(matches!(events[0], Event::Ready { .. }), "{events:?}");
    drain(&mut Reader::new(), ring)
}

#[test]
fn aiff_padding_after_the_declared_frames_never_reaches_the_ring() {
    // From the review of main 2993aac: the sound starts and ends on 512-byte blocks.
    let pcm = wav_pcm();
    let padding = (512 - (pcm.len() * 4) % 512) % 512;
    assert!(padding > 0);
    let file = aiff_with(&pcm, AIFF_48K, pcm.len() as u32, 512 - 54, padding, false);
    assert_eq!(play_one(file), pcm);
}

#[test]
fn an_aiff_with_its_sound_before_its_common_chunk_loads() {
    // From the review of main 2993aac: AIFF lets its chunks come in any order.
    let pcm = wav_pcm();
    let file = aiff_with(&pcm, AIFF_48K, pcm.len() as u32, 0, 0, true);
    assert_eq!(play_one(file), pcm);
    // With padding too, the declared frames still bound it.
    let file = aiff_with(&pcm, AIFF_48K, pcm.len() as u32, 16, 100, true);
    assert_eq!(play_one(file), pcm);
}

#[test]
fn a_short_aiff_sound_chunk_plays_the_frames_it_has() {
    let pcm = wav_pcm();
    let file = aiff_with(&pcm, AIFF_48K, pcm.len() as u32 + 100, 0, 0, false);
    assert_eq!(play_one(file), pcm);
}

#[test]
fn an_odd_96_khz_aiff_halves_to_its_whole_pairs_and_leaves_the_padding() {
    let pcm: Vec<PcmFrame> = wav_pcm().iter().flat_map(|&frame| [frame; 2]).collect();
    let mut odd = pcm.clone();
    odd.push(pcm[0]);
    let file = aiff_with(&odd, AIFF_96K, odd.len() as u32, 0, 512, false);
    assert_eq!(play_one(file).len(), pcm.len() / 2);
}

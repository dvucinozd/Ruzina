//! Host shims exercise the concrete Rust C ABI with concurrent owner/client.
//! They do not substitute for FreeRTOS SMP or actual SD DMA evidence.
use super::*;
use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::Duration;
use std::vec::Vec;

/// USB 1: the source the boundary tests read.
const MEDIA: usize = 0;
static LOCK: AtomicBool = AtomicBool::new(false);
static WORKER: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static CLIENT: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static EVENTS: Mutex<Vec<(u32, u32, u32)>> = Mutex::new(Vec::new());

#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_lock() {
    while LOCK
        .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        thread::yield_now();
    }
}
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_unlock() {
    LOCK.store(false, Ordering::Release);
}
fn notify(pair: &(Mutex<bool>, Condvar)) {
    *pair.0.lock().unwrap() = true;
    pair.1.notify_one();
}
fn wait(pair: &(Mutex<bool>, Condvar)) {
    let pending = pair.0.lock().unwrap();
    let (mut pending, _) = pair
        .1
        .wait_timeout_while(pending, Duration::from_millis(100), |p| !*p)
        .unwrap();
    *pending = false;
}
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_notify_worker(_source: u32) {
    notify(&WORKER);
}
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_notify_client() {
    notify(&CLIENT);
}
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_wait_client() {
    wait(&CLIENT);
}
/// The client side of the boundary test: reads sectors 0..8 pass after pass, as the
/// first bridge diagnostic did, until a read fails (-2) or a pass reads other bytes (-3).
/// Each pass records `(pass, 1, hash)`; a failed read `(pass, 2, sector)`.
fn read_passes() -> i32 {
    let Some(binding) = with_state(MEDIA, |state| state.as_ref().map(|s| s.binding)) else {
        return -1;
    };
    let mut client = ReadClient::new(Port(MEDIA), binding);
    let Some(mut buffer) = sector_buffer() else {
        return -1;
    };
    let mut expected = None;
    for pass in 1..=u32::MAX {
        let mut hash = 2166136261u32;
        for sector in 0..8 {
            buffer = match block_on(client.read_blocks_owned(sector, 1, buffer)) {
                Ok(buffer) => buffer,
                Err(_) => {
                    EVENTS.lock().unwrap().push((pass, 2, sector as u32));
                    return -2;
                }
            };
            for &byte in buffer.as_ref() {
                hash = (hash ^ u32::from(byte)).wrapping_mul(16777619);
            }
        }
        if expected.is_some_and(|expected| expected != hash) {
            EVENTS.lock().unwrap().push((pass, 3, hash));
            return -3;
        }
        expected = Some(hash);
        EVENTS.lock().unwrap().push((pass, 1, hash));
        thread::yield_now();
    }
    0
}
#[cfg(feature = "idf-stick-volume")]
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_fixture_yield() {
    thread::yield_now();
}
#[cfg(feature = "idf-media-load")]
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_load_report(_pass: u32, _event: u32, _value: u32) {}
#[cfg(feature = "idf-media-load")]
#[unsafe(no_mangle)]
extern "C" fn ruzina_bridge_load_title(
    _index: u32,
    _artist: *const u8,
    _artist_len: u32,
    _title: *const u8,
    _title_len: u32,
) {
}
#[cfg(feature = "idf-media-load")]
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
extern "C" fn ruzina_bridge_load_detail(
    _index: u32,
    _bpm_x100: u32,
    _duration_ms: u32,
    _key: *const u8,
    _key_len: u32,
    _beats: u32,
    _cues: u32,
    _memory_cues: u32,
    _peaks: *const u8,
    _peaks_len: u32,
) {
}

/// Serializes the tests that share the bridge's static sources and worker signal.
static BRIDGE: Mutex<()> = Mutex::new(());

#[repr(align(4))]
struct Bounce([u8; 512]);

#[test]
fn concrete_ffi_worker_client_and_fault_boundaries() {
    #[cfg(feature = "deck-play")]
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _bridge = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(feature = "deck-play")]
    struct ResetSignal;
    #[cfg(feature = "deck-play")]
    impl Drop for ResetSignal {
        fn drop(&mut self) {
            crate::media_signal::reset();
        }
    }
    #[cfg(feature = "deck-play")]
    let _reset = ResetSignal;

    assert_eq!(ruzina_legacy_bridge_init(0, 0), -2);
    assert_eq!(ruzina_legacy_bridge_init(0, 100), 0);
    assert_eq!(ruzina_legacy_bridge_init(0, 100), -1);
    let worker = thread::spawn(|| {
        let mut bounce = Bounce([0; 512]);
        for index in 0..17 {
            let (mut first, mut count) = (0, 0);
            loop {
                // SAFETY: disjoint aligned task-local outputs, one worker.
                let taken = unsafe { ruzina_legacy_bridge_take(0, &mut first, &mut count) };
                if taken == 1 {
                    break;
                }
                assert_eq!(taken, 0);
                wait(&WORKER);
            }
            assert_eq!(count, 1);
            assert_eq!(first, index % 8);
            assert_eq!(
                unsafe { ruzina_legacy_bridge_take(0, core::ptr::null_mut(), &mut count) },
                -1
            );
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(0, 0, core::ptr::null(), 512) },
                -1
            );
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(0, 0, bounce.0.as_ptr(), 511) },
                -1
            );
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(0, 0, bounce.0.as_ptr().add(1), 512) },
                -1
            );
            if index == 16 {
                // An invalidated in-flight request prevents hardware teardown.
                assert_eq!(ruzina_legacy_bridge_invalidate(0), 0);
                assert_eq!(
                    unsafe { ruzina_legacy_bridge_complete(0, 0x107, core::ptr::null(), 0) },
                    0
                );
                assert_eq!(ruzina_legacy_bridge_invalidate(0), 1);
                break;
            }
            bounce.0.fill(first as u8);
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(0, 0, bounce.0.as_ptr(), 512) },
                0
            );
            // Double completion cannot consume or overwrite another request.
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(0, 0, bounce.0.as_ptr(), 512) },
                -1
            );
        }
    });
    assert_eq!(read_passes(), -2);
    worker.join().unwrap();
    let mut expected = 2166136261u32;
    for sector in 0..8u32 {
        for _ in 0..512 {
            expected = (expected ^ sector).wrapping_mul(16777619);
        }
    }
    assert_eq!(
        *EVENTS.lock().unwrap(),
        [(1, 1, expected), (2, 1, expected), (3, 2, 0)]
    );
    assert_eq!(ruzina_legacy_bridge_invalidate(0), 1);
    with_state(MEDIA, |state| {
        assert!(state.as_ref().unwrap().active.is_none());
        assert!(state.as_ref().unwrap().queue.can_deinitialize());
    });
}

#[unsafe(no_mangle)]
extern "C" fn esp_timer_get_time() -> i64 {
    0
}

#[test]
fn a_second_source_reads_apart_and_ends_alone() {
    #[cfg(feature = "deck-play")]
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _bridge = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(feature = "deck-play")]
    struct ResetSignal;
    #[cfg(feature = "deck-play")]
    impl Drop for ResetSignal {
        fn drop(&mut self) {
            crate::media_signal::reset();
        }
    }
    #[cfg(feature = "deck-play")]
    let _reset = ResetSignal;

    // There is no third source.
    let (mut first, mut count) = (0u32, 0u32);
    assert_eq!(ruzina_legacy_bridge_init(2, 100), -1);
    assert_eq!(ruzina_legacy_bridge_invalidate(2), -1);
    // SAFETY: disjoint aligned outputs on this thread.
    assert_eq!(
        unsafe { ruzina_legacy_bridge_take(2, &mut first, &mut count) },
        -1
    );
    // USB 1 and USB 2, each with its medium (USB 1 after any session before).
    assert_eq!(ruzina_legacy_bridge_invalidate(0), 1);
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    assert_eq!(ruzina_legacy_bridge_init(0, 100), 0);
    assert_eq!(ruzina_legacy_bridge_init(1, 200), 0);
    let usb_1 = with_state(MEDIA, |s| s.as_ref().unwrap().binding);
    let usb_2 = with_state(1, |s| s.as_ref().unwrap().binding);
    // With the deck engine, the client starts USB 1's session once its catalog is in.
    #[cfg(feature = "idf-deck-engine")]
    crate::media_signal::activate(usb_1.lease);
    assert_ne!(usb_1.lease, usb_2.lease);
    assert_eq!(usb_2.geometry.block_count, 200);

    // A read on USB 2 goes to USB 2's owner only.
    let worker = thread::spawn(|| {
        let mut bounce = Bounce([0; 512]);
        let (mut first, mut count) = (0, 0);
        loop {
            // SAFETY: disjoint aligned task-local outputs, one worker per source.
            let taken = unsafe { ruzina_legacy_bridge_take(1, &mut first, &mut count) };
            if taken == 1 {
                break;
            }
            assert_eq!(taken, 0);
            wait(&WORKER);
        }
        // USB 1 has nothing to take, and its owner cannot complete USB 2's request.
        assert_eq!(
            unsafe { ruzina_legacy_bridge_take(0, &mut first, &mut count) },
            0
        );
        assert_eq!(
            unsafe { ruzina_legacy_bridge_complete(0, 0, bounce.0.as_ptr(), 512) },
            -1
        );
        bounce.0.fill(0xa5);
        assert_eq!(
            unsafe { ruzina_legacy_bridge_complete(1, 0, bounce.0.as_ptr(), 512) },
            0
        );
        (first, count)
    });
    let mut client = ReadClient::new(Port(1), usb_2);
    let Ok(buffer) = block_on(client.read_blocks_owned(199, 1, sector_buffer().unwrap())) else {
        panic!("USB 2 read failed");
    };
    assert!(buffer.as_ref().iter().all(|&byte| byte == 0xa5));
    assert_eq!(worker.join().unwrap(), (199, 1));

    // USB 2 goes: USB 1 stays, and so do the decks' media.
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    assert!(!Port(1).is_current(usb_2));
    assert!(Port(MEDIA).is_current(usb_1));
    #[cfg(feature = "deck-play")]
    assert!(!crate::media_signal::muted());
    // A stick put back in USB 2 is another medium: the old binding stays stale.
    assert_eq!(ruzina_legacy_bridge_init(1, 200), 0);
    let usb_2_again = with_state(1, |s| s.as_ref().unwrap().binding);
    assert_ne!(usb_2_again, usb_2);
    assert!(!Port(1).is_current(usb_2));
    assert!(Port(1).is_current(usb_2_again));

    // USB 1 goes: USB 2 stays, and the decks' media end.
    assert_eq!(ruzina_legacy_bridge_invalidate(0), 1);
    assert!(!Port(MEDIA).is_current(usb_1));
    assert!(Port(1).is_current(usb_2_again));
    #[cfg(feature = "deck-play")]
    assert!(crate::media_signal::muted());
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
}

/// One read-ahead line, aligned as the C owner's copy buffer is.
#[cfg(feature = "idf-deck-engine")]
#[repr(align(4))]
struct Line([u8; 8192]);

#[cfg(feature = "idf-deck-engine")]
#[test]
fn usb_2_catalog_is_read_between_turns_and_dropped_with_its_stick() {
    use super::sticks::{CATALOG, Change, FAILED, GONE, POLL_MAX_US, Stick, TOOK_MS};
    use core::cell::RefCell;
    use std::sync::Arc;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _bridge = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());

    // USB 2 holds a stick with one exported track; USB 2's owner reads it.
    let card = Arc::new(crate::media_load::tests::card().bytes);
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    assert_eq!(ruzina_legacy_bridge_init(1, (card.len() / 512) as u32), 0);
    let stop = Arc::new(AtomicBool::new(false));
    // The owner serves nothing until the second reader has tried the queue.
    let serving = Arc::new(AtomicBool::new(false));
    let worker = {
        let (card, stop, serving) = (card.clone(), stop.clone(), serving.clone());
        thread::spawn(move || {
            let mut line = std::boxed::Box::new(Line([0; 8192]));
            while !stop.load(Ordering::Acquire) {
                if !serving.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                let (mut first, mut count) = (0u32, 0u32);
                // SAFETY: disjoint aligned outputs, USB 2's only worker.
                match unsafe { ruzina_legacy_bridge_take(1, &mut first, &mut count) } {
                    1 => {
                        let (start, bytes) = (first as usize * 512, count as usize * 512);
                        line.0[..bytes].copy_from_slice(&card[start..start + bytes]);
                        let data = line.0.as_ptr();
                        // SAFETY: `bytes` initialized, aligned bytes owned by this worker.
                        assert_eq!(
                            unsafe { ruzina_legacy_bridge_complete(1, 0, data, bytes as u32) },
                            0
                        );
                    }
                    0 => wait(&WORKER),
                    _ => break,
                }
            }
        })
    };

    // The decode turns poll the import until its catalog is in.
    let events = RefCell::new(Vec::new());
    let report = |event, value| events.borrow_mut().push((event, value));
    let mut usb_2 = Stick::new(1);
    assert_eq!(usb_2.turn(&report), Change::default());
    // A read stays queued: a second reader finds the queue busy (why the client keeps
    // one `Stick` per stick for its whole life), the first one carries on.
    let late = RefCell::new(Vec::new());
    Stick::new(1).turn(&|event, value| late.borrow_mut().push((event, value)));
    assert!(
        late.borrow().iter().any(|&(event, _)| event == FAILED),
        "a second reader got the queue: {:?}",
        late.borrow()
    );
    serving.store(true, Ordering::Release);
    notify(&WORKER);
    let mut turns = 1;
    while !events.borrow().iter().any(|&(event, _)| event == CATALOG) {
        let change = usb_2.turn(&report);
        assert_eq!(
            change.ready,
            events.borrow().iter().any(|&(event, _)| event == CATALOG)
        );
        assert!(!change.gone);
        turns += 1;
        assert!(
            turns < 100_000,
            "USB 2's import never ended: {:?}",
            events.borrow()
        );
        thread::yield_now();
    }
    assert!(turns > 1, "the import ran in one poll");
    let seen: Vec<u32> = events.borrow().iter().map(|&(event, _)| event).collect();
    assert_eq!(seen, [POLL_MAX_US, TOOK_MS, CATALOG]);
    // Each event carries the stick in bits 24 and up.
    assert_eq!(events.borrow()[2], (CATALOG, 1 << 24 | 1));
    assert!(usb_2.is_ready());

    // Its session goes live for the engine.
    crate::media_signal::reset();
    let lease = usb_2.ready().unwrap().lease();
    assert!(usb_2.ready().unwrap().go_live());
    assert!(crate::media_signal::current(lease));
    assert_eq!(crate::deck_transport::MEDIA[1].take(), Some(lease));
    crate::media_signal::reset();

    // Further turns change nothing; the stick going drops its catalog once.
    assert_eq!(usb_2.turn(&report), Change::default());
    assert_eq!(events.borrow().len(), 3);
    stop.store(true, Ordering::Release);
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    worker.join().unwrap();
    // Gone between the turn that finished its import and the session going live:
    // the stick stays gone, and the engine is not handed its lease.
    crate::deck_transport::MEDIA[1].take();
    assert!(!usb_2.ready().unwrap().go_live());
    assert!(!crate::media_signal::current(lease));
    assert!(crate::deck_transport::MEDIA[1].take().is_none());
    crate::media_signal::reset();
    let gone = Change {
        gone: true,
        ready: false,
    };
    assert_eq!(usb_2.turn(&report), gone);
    assert_eq!(usb_2.turn(&report), Change::default());
    assert!(!usb_2.is_ready());
    assert_eq!(events.borrow()[3..], [(GONE, 1 << 24)]);
}

#[cfg(feature = "idf-web-remote")]
#[test]
fn review_0d5e_bad_volume_must_not_stay_reading() {
    use super::sticks::{FAILED, Stick};
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _bridge = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
    crate::media_signal::reset();
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    let other = ruzina_media_session::MediaLease {
        source: MediaSourceId::new(7).unwrap(),
        generation: ruzina_media_session::MediaGeneration::initial(),
    };
    crate::media_signal::activate(other);
    crate::media_signal::playback([true, false], [0, 0]);
    assert_eq!(ruzina_legacy_bridge_init(1, 8192), 0);
    let mut stick = Stick::new(1);
    let failed = core::cell::Cell::new(false);
    let report = |event, _| {
        if event == FAILED {
            failed.set(true)
        }
    };
    let line = Line([0; 8192]);
    for _ in 0..64 {
        stick.turn(&report);
        if failed.get() {
            break;
        }
        let (mut first, mut count) = (0, 0);
        // SAFETY: this is the only worker, with disjoint output variables.
        if unsafe { ruzina_legacy_bridge_take(1, &mut first, &mut count) } == 1 {
            assert!(count <= 16);
            // SAFETY: aligned, zero-filled sectors, emulating a readable blank drive.
            assert_eq!(
                unsafe { ruzina_legacy_bridge_complete(1, 0, line.0.as_ptr(), count * 512) },
                0
            );
        }
    }
    assert!(failed.get());
    for _ in 0..10 {
        stick.turn(&report);
    }
    use crate::media_signal::{self, StickState};
    let status = |expected: &str| {
        let response = crate::web_remote::tests::get("/api/settings");
        let sticks = response
            .split("\"sticks\":")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap();
        assert!(
            sticks.ends_with(&std::format!("\"media\":\"{expected}\"}}")),
            "{sticks}"
        );
    };
    status("unsupported");
    let stale = with_state(1, |s| s.as_ref().unwrap().binding);
    assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
    status("removed");

    // A readable exFAT volume without an export is a different failure.
    // Replace it immediately with a valid export, without an intervening turn.
    for (bytes, expected) in [
        (crate::stick_volume::tests::formatted(16).0, "catalog_error"),
        (crate::media_load::tests::card().bytes, "ready"),
    ] {
        assert_eq!(ruzina_legacy_bridge_init(1, (bytes.len() / 512) as u32), 0);
        assert!(!super::sticks::publish_state(
            1,
            stale,
            StickState::Unsupported
        ));
        status("reading");
        failed.set(false);
        for _ in 0..256 {
            if stick.turn(&report).ready || failed.get() {
                break;
            }
            let (mut first, mut count) = (0, 0);
            // SAFETY: sole worker with disjoint outputs and an aligned, complete transfer.
            if unsafe { ruzina_legacy_bridge_take(1, &mut first, &mut count) } == 1 {
                let mut line = Line([0; 8192]);
                let start = first as usize * 512;
                let len = count as usize * 512;
                line.0[..len].copy_from_slice(&bytes[start..start + len]);
                // SAFETY: all requested bytes are initialized and live across the call.
                assert_eq!(
                    unsafe { ruzina_legacy_bridge_complete(1, 0, line.0.as_ptr(), count * 512) },
                    0
                );
            }
        }
        if let Some(ready) = stick.ready() {
            ready.publish();
            assert!(ready.go_live());
        }
        status(expected);
        assert!(media_signal::current(other));
        assert_eq!(media_signal::playing(), [true, false]);
        assert_eq!(ruzina_legacy_bridge_invalidate(1), 1);
        status("removed");
    }
    crate::deck_transport::MEDIA[1].take();
    crate::deck_view::withdraw_library(1);
    crate::deck_view::take_library(1);
    media_signal::reset();
}

#[cfg(feature = "idf-slint-ui")]
#[test]
fn cover_read_yields_between_chunks_falls_back_and_discards_a_stale_serial() {
    use crate::stick_volume::tests::{entries, formatted, ready, setup_with};
    use core::cell::Cell;
    use core::task::Waker;
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let (mut bytes, heap) = formatted(100);
    let mut jpeg = include_bytes!("../../../../../firmware-rust/crates/ruzina-media-catalog/tests/fixtures/artwork/cover-420.jpg").to_vec();
    jpeg.resize(12_288, 0);
    let root = (1 + heap as usize) * 512;
    let mut offset = root;
    for (name, cluster, data) in [
        ("art_m.jpg", 3, &b"bad"[..]),
        ("art.jpg", 4, jpeg.as_slice()),
    ] {
        for entry in entries(name, cluster, data.len() as u64, false) {
            bytes[offset..offset + 32].copy_from_slice(&entry);
            offset += 32;
        }
        let start = root + (cluster as usize - 2) * 512;
        bytes[start..start + data.len()].copy_from_slice(data);
    }
    let (_, binding, client) = setup_with(bytes);
    let mut volume = ready(crate::stick_volume::mount_owned(
        client,
        binding.lease,
        &|| true,
    ))
    .unwrap();
    let valid = Cell::new(true);
    let current = || valid.get();
    let mut cx = Context::from_waker(Waker::noop());
    for cancel in [false, true] {
        let mut read = std::boxed::Box::pin(read_cover(&mut volume, "/art.jpg", &current));
        assert!(read.as_mut().poll(&mut cx).is_pending());
        valid.set(!cancel);
        if !cancel {
            assert!(read.as_mut().poll(&mut cx).is_pending());
        }
        let Poll::Ready(images) = read.as_mut().poll(&mut cx) else {
            panic!()
        };
        if cancel {
            assert!(images.is_empty());
        } else {
            assert_eq!(images.as_slice(), core::slice::from_ref(&jpeg));
        }
    }
}

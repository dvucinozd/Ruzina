//! Concrete task-only IDF transport. C owns the SD host, DMA bounce allocation
//! and static FreeRTOS task handles; Rust owns requests, buffers and completion
//! gating. No Rust object layout crosses the C ABI.

use crate::media_bridge::{
    Binding, ReadClient, ReadPort, ReadQueue, ReadRequest, ReadResult, Ticket,
};
use core::cell::UnsafeCell;
use core::future::Future;
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use ruzina_media_block::BlockGeometry;
use ruzina_media_io::OwnedBlockDevice;
use ruzina_media_session::{MediaHandle, MediaSourceId};

/// With the load path the transport carries heap read-ahead lines of up to
/// 16 sectors; the diagnostics without a heap read one stack sector.
#[cfg(feature = "media-load")]
type Buffer = ruzina_media_io::read_ahead::Line;
#[cfg(not(feature = "media-load"))]
type Buffer = [u8; 512];
/// What the filesystem reads, one sector at a time.
#[cfg(feature = "idf-deck-play")]
type Sector = [u8; 512];
struct State {
    queue: ReadQueue<Buffer>,
    binding: Binding,
    active: Option<ReadRequest<Buffer>>,
    /// The worker is copying its DMA bytes into `active`'s buffer outside the
    /// lock; the request is back in its hands until it completes.
    copying: bool,
    waker: Option<Waker>,
}
/// The media sources, each with its own queue, binding and C owner task: 0 is USB 1
/// (or the SD card), 1 is USB 2. One client task reads them all.
pub(crate) const SOURCES: usize = 2;
/// The source the decks and the catalog read, until each deck reads its own.
const MEDIA: usize = 0;
struct Shared(UnsafeCell<[Option<State>; SOURCES]>);
// SAFETY: all accesses use the same C portMUX critical section. Only task
// context may call these exports. The static storage outlives every request.
unsafe impl Sync for Shared {}
static SHARED: Shared = Shared(UnsafeCell::new([None, None]));

unsafe extern "C" {
    fn ruzina_bridge_lock();
    fn ruzina_bridge_unlock();
    fn ruzina_bridge_notify_worker(source: u32);
    fn ruzina_bridge_notify_client();
    fn ruzina_bridge_wait_client();
    fn ruzina_bridge_delay();
    fn ruzina_bridge_report(pass: u32, event: u32, value: u32);
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: paired with the same task's enter in with_state.
        unsafe { ruzina_bridge_unlock() }
    }
}
/// One source's state under the lock; `source` is below `SOURCES` (the exports check it).
fn with_state<R>(source: usize, f: impl FnOnce(&mut Option<State>) -> R) -> R {
    // SAFETY: task-only API; no reference escapes the closure or crosses C.
    unsafe { ruzina_bridge_lock() };
    let _guard = Guard;
    // SAFETY: the portMUX excludes both cores. State cannot escape this closure.
    f(&mut unsafe { &mut *SHARED.0.get() }[source])
}

/// A source index from C, if there is such a source.
fn source_index(source: u32) -> Option<usize> {
    let source = source as usize;
    (source < SOURCES).then_some(source)
}

/// The client's port to one source.
#[derive(Clone, Copy)]
struct Port(usize);
impl ReadPort for Port {
    type Buffer = Buffer;
    fn is_current(&self, binding: Binding) -> bool {
        with_state(self.0, |state| {
            state.as_ref().is_some_and(|s| s.queue.is_current(binding))
        })
    }
    fn submit(
        &mut self,
        binding: Binding,
        first: u64,
        count: u32,
        buffer: Buffer,
    ) -> Result<Ticket, (crate::media_bridge::Error, Buffer)> {
        // Keep the bounded owned result in this task's stack frame; no heap or
        // second large Result value is returned through the lock helper.
        let mut submitted = None;
        with_state(self.0, |state| {
            submitted = Some(match state.as_mut() {
                Some(s) => s.queue.submit(binding, first, count, buffer),
                None => Err((crate::media_bridge::Error::Stale, buffer)),
            });
        });
        let result = submitted.expect("locked submission always assigns result");
        if result.is_ok() {
            // SAFETY: no queue lock is held; notification is a retained hint to
            // this source's owner task.
            unsafe { ruzina_bridge_notify_worker(self.0 as u32) };
        }
        result
    }
    fn poll_completion(
        &mut self,
        ticket: Ticket,
        cx: &mut Context<'_>,
    ) -> Poll<ReadResult<Buffer>> {
        // Our static task waker has no allocation/locks/drop callback work.
        let waker = cx.waker().clone();
        with_state(self.0, |state| {
            let s = state.as_mut().expect("transport remains initialized");
            if let Some(result) = s.queue.take_completion(ticket) {
                Poll::Ready(result)
            } else {
                // Same lock as completion: no readiness/waker-registration gap.
                s.waker = Some(waker);
                Poll::Pending
            }
        })
    }
}

fn wake_client() {
    // SAFETY: fixed client task persists for the life of this diagnostic.
    unsafe { ruzina_bridge_notify_client() }
}
unsafe fn clone_waker(_: *const ()) -> RawWaker {
    raw_waker()
}
unsafe fn wake(_: *const ()) {
    wake_client();
}
unsafe fn wake_by_ref(_: *const ()) {
    wake_client();
}
unsafe fn drop_waker(_: *const ()) {}
static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_waker, wake, wake_by_ref, drop_waker);
fn raw_waker() -> RawWaker {
    RawWaker::new(core::ptr::null(), &VTABLE)
}

/// Runs only on the dedicated diagnostic client task. Pending sleeps that task,
/// not a product async executor. Task notifications persist across poll/wait.
fn block_on<F: Future>(future: F) -> F::Output {
    // SAFETY: static vtable owns no pointer/refcount and only notifies the static
    // C client task. clone/wake/drop remain valid until application reset.
    let waker = unsafe { Waker::from_raw(raw_waker()) };
    let mut cx = Context::from_waker(&waker);
    let mut future = core::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                // SAFETY: client task only; bounded wait also permits repolling.
                unsafe { ruzina_bridge_wait_client() };
            }
        }
    }
}

/// A medium is ready on `source` (0 USB 1, 1 USB 2): 0, or -1 while the last one's
/// memory can still be touched (or no such source), -2 for a geometry it cannot read.
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_bridge_init(source: u32, sectors: u32) -> i32 {
    let Some(index) = source_index(source) else {
        return -1;
    };
    // Each source its own identity; USB 1 keeps the one it always had.
    let source = MediaSourceId::new(0x5344_0001 + index as u32).unwrap();
    let geometry = BlockGeometry {
        block_size: 512,
        block_count: sectors.into(),
    };
    with_state(index, |state| {
        // A medium after the last one went (a stick put back): the same queue, once
        // nothing of the last session can still touch its memory, with a new lease and
        // handle. The last session's leases are stale from here on.
        if let Some(s) = state.as_mut() {
            if !(s.queue.can_deinitialize() && s.active.is_none() && !s.copying) {
                return -1;
            }
            s.queue.forget_stale();
            let Some(handle) = MediaHandle::new(s.binding.handle.get().wrapping_add(1).max(1))
            else {
                return -2;
            };
            let Ok(binding) = s.queue.activate(source, handle, geometry) else {
                return -2;
            };
            #[cfg(feature = "deck-play")]
            if index == MEDIA {
                crate::media_signal::activate(binding.lease);
            }
            s.binding = binding;
            s.waker = None;
            return 0;
        }
        let mut queue = ReadQueue::new();
        let Ok(binding) = queue.activate(source, MediaHandle::new(1).unwrap(), geometry) else {
            return -2;
        };
        #[cfg(feature = "deck-play")]
        if index == MEDIA {
            crate::media_signal::activate(binding.lease);
        }
        *state = Some(State {
            queue,
            binding,
            active: None,
            copying: false,
            waker: None,
        });
        0
    })
}

/// # Safety
/// `first` and `count` are valid, aligned, disjoint u32 outputs on the stack of
/// `source`'s single C owner task for this call; no ISR, other worker of that
/// source or reentrant caller exists.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_bridge_take(
    source: u32,
    first: *mut u32,
    count: *mut u32,
) -> i32 {
    let Some(source) = source_index(source) else {
        return -1;
    };
    if first.is_null()
        || count.is_null()
        || first == count
        || !(first as usize).is_multiple_of(4)
        || !(count as usize).is_multiple_of(4)
    {
        return -1;
    }
    with_state(source, |state| {
        let Some(s) = state.as_mut() else {
            return -1;
        };
        if s.active.is_some() || s.copying {
            return -1;
        }
        let Some(request) = s.queue.take_request() else {
            return 0;
        };
        // SAFETY: caller's task-stack outputs satisfy the contract above. Queue
        // admission limits geometry to u32 sectors and buffer to 16 sectors.
        unsafe {
            *first = request.first_block() as u32;
            *count = request.block_count();
        }
        s.active = Some(request);
        1
    })
}

/// # Safety
/// On success `data` points to `bytes` initialized DMA-complete bytes owned by
/// the C worker, aligned to 4 and disjoint from all Rust static/task storage;
/// `bytes` is the taken request's whole length. The caller retains
/// allocation/free ownership; Rust copies synchronously and never retains the
/// pointer. On IO failure data may be null and bytes is zero. Only `source`'s
/// owner task calls it, for the request it took from that source.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_bridge_complete(
    source: u32,
    status: i32,
    data: *const u8,
    bytes: u32,
) -> i32 {
    let Some(source) = source_index(source) else {
        return -1;
    };
    if status == 0
        && (data.is_null()
            || !(data as usize).is_multiple_of(4)
            || bytes == 0
            || bytes as usize > crate::media_bridge::MAX_READ_BYTES
            || (data as usize).checked_add(bytes as usize).is_none())
    {
        return -1;
    }
    // Take the request out to copy up to 8 KiB without holding the lock, which
    // masks interrupts on this core and spins the client on the other.
    let taken = with_state(source, |state| {
        let s = state.as_mut()?;
        if s.copying {
            return None;
        }
        let request = s.active.take()?;
        s.copying = true;
        Some(request)
    });
    let Some(mut request) = taken else {
        return -1;
    };
    if status == 0 && request.buffer_mut().len() != bytes as usize {
        // A length the request did not ask for: hand it back untouched.
        with_state(source, |state| {
            let s = state.as_mut().expect("a copying request keeps the state");
            s.active = Some(request);
            s.copying = false;
        });
        return -1;
    }
    let io_result = if status == 0 {
        // SAFETY: C owns a DMA-complete buffer satisfying the contract above.
        let input = unsafe { core::slice::from_raw_parts(data, bytes as usize) };
        request.buffer_mut().copy_from_slice(input);
        Ok(bytes as usize)
    } else {
        Err(status)
    };
    let (result, waker) = with_state(source, |state| {
        let s = state.as_mut().expect("a copying request keeps the state");
        s.copying = false;
        if io_result.is_err() {
            s.queue.invalidate();
        }
        let result = match s.queue.complete(request, io_result) {
            Ok(()) => 0,
            Err(request) => {
                s.active = Some(request);
                -1
            }
        };
        (result, s.waker.take())
    });
    if let Some(waker) = waker {
        waker.wake();
    }
    result
}

/// Ends `source`'s medium: 1 once nothing can still touch its memory, 0 while its
/// owner holds a request, -1 for no such source. Only USB 1 stops the decks so far.
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_bridge_invalidate(source: u32) -> i32 {
    let Some(source) = source_index(source) else {
        return -1;
    };
    if source == MEDIA {
        #[cfg(feature = "idf-deck-engine")]
        crate::deck_resources::GATE.fail();
        #[cfg(feature = "deck-play")]
        crate::media_signal::revoke();
    }
    let (safe, waker) = with_state(source, |state| {
        let Some(s) = state.as_mut() else {
            return (true, None);
        };
        s.queue.invalidate();
        (
            s.queue.can_deinitialize() && s.active.is_none() && !s.copying,
            s.waker.take(),
        )
    });
    if let Some(waker) = waker {
        waker.wake();
    }
    i32::from(safe)
}

#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_bridge_run() -> i32 {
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
                Err((_error, _returned)) => {
                    // SAFETY: report only POD scalars, no formatting ABI.
                    unsafe { ruzina_bridge_report(pass, 2, sector as u32) };
                    return -2;
                }
            };
            for &byte in buffer.as_ref() {
                hash = (hash ^ u32::from(byte)).wrapping_mul(16777619);
            }
        }
        if expected.is_some_and(|expected| expected != hash) {
            unsafe { ruzina_bridge_report(pass, 3, hash) };
            return -3;
        }
        expected = Some(hash);
        // SAFETY: POD telemetry and task-only cooperative delay.
        unsafe {
            ruzina_bridge_report(pass, 1, hash);
            ruzina_bridge_delay();
        }
    }
    0
}

/// One sector's transport buffer.
#[cfg(feature = "media-load")]
fn sector_buffer() -> Option<Buffer> {
    ruzina_media_io::read_ahead::Line::try_new(512)
}
#[cfg(not(feature = "media-load"))]
fn sector_buffer() -> Option<Buffer> {
    Some([0; 512])
}

/// The client as the filesystem reads it: through the read-ahead lines when
/// there is a heap, else one sector per request.
#[cfg(all(feature = "idf-exfat-fixture", feature = "media-load"))]
fn filesystem_device(
    client: ReadClient<Port>,
) -> Option<ruzina_media_io::read_ahead::ReadAhead<ReadClient<Port>>> {
    ruzina_media_io::read_ahead::ReadAhead::try_new(client).ok()
}
#[cfg(all(feature = "idf-exfat-fixture", not(feature = "media-load")))]
fn filesystem_device(client: ReadClient<Port>) -> Option<ReadClient<Port>> {
    Some(client)
}

/// USB 2's catalog, read while the decks play. Its mount and Rekordbox import run as one
/// future that owns the source's client, polled once per decode turn on the client task:
/// each poll runs only until the import waits for a read, which USB 2's own owner task
/// does. A blocking import would stop the decks for as long as it takes. The decks read
/// USB 1 only, until each deck reads its own track's stick.
#[cfg(feature = "idf-deck-engine")]
mod second_source {
    use super::{Binding, Port, ReadClient, ReadPort, filesystem_device, raw_waker, with_state};
    use alloc::boxed::Box;
    use core::future::Future;
    use core::pin::Pin;
    use core::task::{Context, Poll, Waker};
    use ruzina_media_load::pdb::{PdbNameStage, VecCatalogStage};

    /// USB 2.
    const SOURCE: usize = 1;
    /// Load events for USB 2: its catalog's track count; a failure, `stage << 8 | code`
    /// (1 mount, 2 allocation, 3 import); its longest poll in microseconds; the stick gone;
    /// the import's time in milliseconds.
    pub(super) const CATALOG: u32 = 60;
    pub(super) const FAILED: u32 = 61;
    pub(super) const POLL_MAX_US: u32 = 62;
    pub(super) const GONE: u32 = 63;
    pub(super) const TOOK_MS: u32 = 64;

    type Import = Pin<Box<dyn Future<Output = Result<(VecCatalogStage, u32), u32>>>>;

    #[derive(Default)]
    enum State {
        /// No stick in USB 2.
        #[default]
        Idle,
        Importing(Import),
        /// Its catalog, kept for the decks.
        Ready(#[allow(dead_code)] Box<VecCatalogStage>),
        /// The import failed: nothing more until the stick changes.
        Failed,
    }

    #[derive(Default)]
    pub(super) struct Usb2 {
        binding: Option<Binding>,
        state: State,
        poll_max_us: u32,
        started_us: u64,
    }

    fn now_us() -> u64 {
        unsafe extern "C" {
            fn esp_timer_get_time() -> i64;
        }
        // SAFETY: IDF monotonic task-safe clock, no retained pointer.
        unsafe { esp_timer_get_time() as u64 }
    }

    /// The stick's mount and catalog, owning its client (the volume borrows it).
    fn import(binding: Binding) -> Import {
        Box::pin(async move {
            let current = move || Port(SOURCE).is_current(binding);
            let mut client =
                filesystem_device(ReadClient::new(Port(SOURCE), binding)).ok_or(2u32 << 8 | 2)?;
            let mut volume = crate::exfat_fixture::mount(&mut client, binding.lease, &current)
                .await
                .map_err(|error| 1u32 << 8 | error as u32)?;
            let identity = crate::media_load::volume_identity(&volume);
            let (Ok(mut names), Ok(mut stage)) =
                (PdbNameStage::try_new(), VecCatalogStage::try_new())
            else {
                return Err(2u32 << 8);
            };
            stage.prepare_generation(binding.lease);
            // Boxed as in the load run: its owned read buffers stay in the PSRAM heap.
            Box::pin(crate::media_load::import_catalog(
                &mut volume,
                identity,
                &current,
                &mut names,
                &mut stage,
            ))
            .await
            .map_err(|_| 3u32 << 8)?;
            let tracks = stage
                .current()
                .map(|snapshot| snapshot.len())
                .ok_or(3u32 << 8)?;
            Ok::<_, u32>((stage, tracks as u32))
        })
    }

    /// The client task's `Usb2`, kept across USB 1's sessions: a read its import left
    /// queued when one session ended is taken by the next. Dropped with the session, that
    /// read would hold USB 2's queue busy until the stick came out.
    struct ClientOnly(core::cell::UnsafeCell<Option<Usb2>>);
    // SAFETY: only the client task reaches it, through `client_usb_2`.
    unsafe impl Sync for ClientOnly {}
    static CLIENT: ClientOnly = ClientOnly(core::cell::UnsafeCell::new(None));

    /// # Safety
    /// Client task only, while no other reference it returned is alive.
    pub(super) unsafe fn client_usb_2() -> &'static mut Usb2 {
        // SAFETY: the caller's contract: one task, one reference at a time.
        unsafe { &mut *CLIENT.0.get() }.get_or_insert_with(Usb2::default)
    }

    impl Usb2 {
        /// One decode turn's share: follows the stick in USB 2 (a new one starts its import,
        /// one gone drops what it had) and polls its import once.
        pub(super) fn turn(&mut self, report: &impl Fn(u32, u32)) {
            let binding = with_state(SOURCE, |state| state.as_ref().map(|s| s.binding))
                .filter(|&binding| Port(SOURCE).is_current(binding));
            if binding != self.binding {
                if self.binding.is_some() {
                    report(GONE, 0);
                }
                self.binding = binding;
                self.state =
                    binding.map_or(State::Idle, |binding| State::Importing(import(binding)));
                self.poll_max_us = 0;
                self.started_us = now_us();
            }
            let State::Importing(future) = &mut self.state else {
                return;
            };
            // SAFETY: the static vtable only notifies the client task this runs on.
            let waker = unsafe { Waker::from_raw(raw_waker()) };
            let start = now_us();
            let polled = future.as_mut().poll(&mut Context::from_waker(&waker));
            let end = now_us();
            self.poll_max_us = self
                .poll_max_us
                .max(end.saturating_sub(start).min(u64::from(u32::MAX)) as u32);
            let Poll::Ready(result) = polled else {
                return;
            };
            report(POLL_MAX_US, self.poll_max_us);
            report(TOOK_MS, (end.saturating_sub(self.started_us) / 1000) as u32);
            self.state = match result {
                Ok((stage, tracks)) => {
                    report(CATALOG, tracks);
                    State::Ready(Box::new(stage))
                }
                Err(code) => {
                    report(FAILED, code);
                    State::Failed
                }
            };
        }
    }
}

/// The decoders and the USB audio fill (main/fill_gap.h): a decode turn waits for a gap
/// between fills it fits, so the two do not compete for PSRAM. On s230p a decoder running
/// during a Master Tempo fill took 3.9 % of them over 3 ms, and 40 % with a screen frame
/// as well. A deck whose ring runs low decodes at once.
#[cfg(feature = "idf-deck-mix")]
mod decoder_gap {
    use crate::deck_play::{RING_FRAMES, Ring};

    /// A turn's longest run: the poll budget (1 ms) and one decode step after it.
    const TURN_BUDGET_US: u32 = 1_800;
    /// Below this many buffered frames, about 0.37 s at 44.1 kHz, a turn does not wait.
    const LOW_FRAMES: u32 = 1 << 14;

    #[cfg(not(test))]
    unsafe extern "C" {
        fn ruzina_uac_decoder_wait_gap(budget_us: u32) -> u32;
    }
    /// Host tests: no fills to wait for.
    #[cfg(test)]
    unsafe fn ruzina_uac_decoder_wait_gap(_: u32) -> u32 {
        0
    }

    pub(super) fn wait(ring: &Ring) {
        if RING_FRAMES - ring.free() >= LOW_FRAMES {
            // SAFETY: called on the decoders' task only, which the C side expects.
            unsafe { ruzina_uac_decoder_wait_gap(TURN_BUDGET_US) };
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "idf-exfat-fixture")]
unsafe extern "C" {
    fn ruzina_bridge_fs_report(pass: u32, event: u32, value: u32);
    fn ruzina_bridge_fixture_yield();
}

#[cfg(feature = "idf-exfat-fixture")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_exfat_run() -> i32 {
    let Some(binding) = with_state(MEDIA, |state| state.as_ref().map(|s| s.binding)) else {
        return -1;
    };
    let current = || Port(MEDIA).is_current(binding);
    let Some(mut client) = filesystem_device(ReadClient::new(Port(MEDIA), binding)) else {
        return -7;
    };
    let mut volume = match block_on(crate::exfat_fixture::mount(
        &mut client,
        binding.lease,
        &current,
    )) {
        Ok(volume) => volume,
        Err(error) => {
            // SAFETY: diagnostic telemetry uses three u32 POD values only.
            unsafe {
                ruzina_bridge_fs_report(0, 4, error as u32);
            }
            return -4;
        }
    };
    // SAFETY: queue geometry bounds all partition LBAs to u32. No borrowed
    // Rust object or filesystem layout is passed to the C logging function.
    unsafe {
        ruzina_bridge_fs_report(0, 1, volume.device().range().first_block() as u32);
    }
    for pass in 1..=u32::MAX {
        unsafe {
            ruzina_bridge_fs_report(pass, 2, crate::exfat_fixture::SIZE);
        }
        let result = block_on(crate::exfat_fixture::verify(&mut volume, &current, || {
            // SAFETY: dedicated task only; deliberately yield one tick/16KiB.
            unsafe {
                ruzina_bridge_fixture_yield();
            }
        }));
        if let Err(error) = result {
            unsafe {
                ruzina_bridge_fs_report(pass, 4, error as u32);
            }
            return -5;
        }
        if !current() {
            return -6;
        }
        unsafe {
            ruzina_bridge_fs_report(pass, 3, crate::exfat_fixture::SIZE);
            ruzina_bridge_delay();
        }
    }
    0
}

#[cfg(feature = "idf-media-load")]
unsafe extern "C" {
    fn ruzina_bridge_load_report(pass: u32, event: u32, value: u32);
    /// Lends UTF-8 bytes for the duration of the call; C copies a bounded
    /// prefix for the status display and keeps no pointer.
    fn ruzina_bridge_load_title(
        index: u32,
        artist: *const u8,
        artist_len: u32,
        title: *const u8,
        title_len: u32,
    );
    /// The selected track's catalog fields and analysis summary, with its
    /// preview peaks (0..255, one per PWAV column). Bytes are lent for the
    /// call only; zero counts and no peaks mean no analysis was loaded.
    fn ruzina_bridge_load_detail(
        index: u32,
        bpm_x100: u32,
        duration_ms: u32,
        key: *const u8,
        key_len: u32,
        beats: u32,
        cues: u32,
        memory_cues: u32,
        peaks: *const u8,
        peaks_len: u32,
    );
}

/// The track the display selected (`u32::MAX` none) and whether its detail is
/// still owed. Written by the C touch task, read by the load client task.
#[cfg(feature = "idf-media-load")]
static LOAD_SELECTED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
#[cfg(feature = "idf-media-load")]
static LOAD_DETAIL_OWED: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// Select a catalog track for the detail view. The load task preflights it
/// out of turn at its next track boundary and reports the detail once.
#[cfg(feature = "idf-media-load")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_load_select(index: u32) {
    use core::sync::atomic::Ordering;
    LOAD_SELECTED.store(index, Ordering::Relaxed);
    LOAD_DETAIL_OWED.store(true, Ordering::Release);
}

/// Preview peaks reported per selected track; PWAV previews hold 400 columns.
#[cfg(feature = "idf-media-load")]
const DETAIL_PEAKS: usize = 400;

/// Erases every stale spare sector of the Hot Cue journal, at boot, before the screen
/// and USB audio start: an erase then stalls nothing. Returns the sectors erased. App main
/// task, before the load task exists.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_hotcues_erase_spares() -> u32 {
    let mut store = hot_cue_flash::store();
    let mut erased = 0;
    // At most every sector once; a failing erase or read ends it.
    for _ in 0..ruzina_hot_cues::journal::HOT_CUE_JOURNAL_PARTITION_SIZE
        / ruzina_hot_cues::journal::HOT_CUE_JOURNAL_SECTOR_SIZE
    {
        match store.backend_mut().erase_spare() {
            Ok(Some(_)) => erased += 1,
            _ => break,
        }
    }
    erased
}

/// Reads the deck's settings at boot, before the screen and USB audio start, and
/// publishes them; then erases the sector the saves move on to once theirs is full, so
/// that no save erases (an erase stalls the USB audio fill and the screen). App main
/// task, before the load task exists.
///
/// Returns the screen's brightness in percent (bits 0-7); the record's state in bits
/// 8-11 (0 none yet, 1 read, 2 from a newer firmware, 3 refused, 4 flash failed); and
/// bit 12 when a slot was erased.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_settings_load() -> u32 {
    use ruzina_settings::owner::{RecordStatus, SettingsOwner};
    let (state, erased) = match SettingsOwner::load(settings_flash::Flash) {
        Ok((mut owner, report)) => {
            let state = match report.settings {
                RecordStatus::Defaults => 0,
                RecordStatus::Stored { .. } => {
                    crate::deck_settings::publish_loaded(&owner.settings());
                    1
                }
                RecordStatus::NewerPreserved { .. } => 2,
                RecordStatus::Rejected => 3,
            };
            (state, owner.erase_settings_spare() == Ok(true))
        }
        Err(_) => (4, false),
    };
    u32::from(crate::deck_settings::current().backlight_percent)
        | state << 8
        | u32::from(erased) << 12
}

/// The deck's settings on their own flash partition, in `ruzina-settings`' two-slot
/// records.
#[cfg(feature = "idf-deck-engine")]
mod settings_flash {
    use ruzina_settings::{ProductSettings, owner::SettingsOwner, store::SettingsFlash};

    unsafe extern "C" {
        fn ruzina_bridge_settings_read(offset: u32, out: *mut u8, len: u32) -> i32;
        fn ruzina_bridge_settings_write(offset: u32, data: *const u8, len: u32) -> i32;
        fn ruzina_bridge_settings_erase_sector(offset: u32) -> i32;
    }

    pub(super) struct Flash;

    impl SettingsFlash for Flash {
        type Error = ();

        fn read(&mut self, offset: u32, output: &mut [u8]) -> Result<(), ()> {
            // SAFETY: C writes `len` bytes into `output` and keeps no pointer.
            let status = unsafe {
                ruzina_bridge_settings_read(offset, output.as_mut_ptr(), output.len() as u32)
            };
            if status == 0 { Ok(()) } else { Err(()) }
        }

        fn write_nor(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
            // SAFETY: C reads `len` bytes from `data` and keeps no pointer.
            let status =
                unsafe { ruzina_bridge_settings_write(offset, data.as_ptr(), data.len() as u32) };
            if status == 0 { Ok(()) } else { Err(()) }
        }

        fn erase_sector(&mut self, offset: u32) -> Result<(), ()> {
            // SAFETY: scalar argument; the partition bounds the erase.
            let status = unsafe { ruzina_bridge_settings_erase_sector(offset) };
            if status == 0 { Ok(()) } else { Err(()) }
        }
    }

    pub(super) enum Saved {
        Yes,
        /// The write would have to erase a sector first, which was not allowed.
        Waits,
        Failed,
    }

    /// Commits `settings`, unless that needs an erase and `may_erase` is false. A record
    /// from a newer firmware is kept, and nothing is saved over it.
    pub(super) fn save(settings: &ProductSettings, may_erase: bool) -> Saved {
        let Ok((mut owner, _)) = SettingsOwner::load(Flash) else {
            return Saved::Failed;
        };
        match owner.settings_write_erases() {
            Err(_) => return Saved::Failed,
            Ok(true) if !may_erase => return Saved::Waits,
            Ok(_) => {}
        }
        match owner.apply(*settings) {
            Ok(_) => Saved::Yes,
            Err(_) => Saved::Failed,
        }
    }

    /// Erases the sector the saves move on to once theirs is full; `Ok(false)` when
    /// it already reads erased.
    pub(super) fn erase_spare() -> Result<bool, ()> {
        let (mut owner, _) = SettingsOwner::load(Flash).map_err(|_| ())?;
        owner.erase_settings_spare().map_err(|_| ())
    }
}

/// Settings events in the load log (`rust_load pass=0 event=…`); values are scalars.
#[cfg(feature = "idf-deck-engine")]
mod settings_event {
    /// The settings reached flash; value is the time it took in microseconds.
    pub const SAVED: u32 = 30;
    /// Saving failed, and the settings are not saved again until the next boot.
    pub const FAILED: u32 = 33;
    /// The deck's network took a new password; value 0, or C's failure code (-1 invalid,
    /// -2 NVS, -3 the access point).
    #[cfg(feature = "idf-web-remote")]
    pub const NETWORK: u32 = 36;
    /// A save waits for USB audio to stand still, as it would erase a sector.
    pub const WAITS: u32 = 34;
    /// The sector the saves move on to was erased ahead of time, while no USB audio
    /// flowed; value is the time it took in microseconds.
    pub const SPARE_ERASED: u32 = 35;
}

/// The deck's settings' turn, once a second on the app main task: its stack is internal
/// RAM, as flash operations need, and it runs whatever became of the card.
///
/// - A change is saved once it has been quiet and no deck plays, as Hot Cue saves wait.
///   A save appends a record and erases nothing.
/// - A save that would have to erase a sector (once 64 saves filled one since boot), and
///   erasing the next spare ahead, wait until USB audio has stood still since the last
///   turn (no controller yet, or it is unplugged). An erase stalls the USB audio fill
///   and the screen for tens of milliseconds, whether or not a deck plays.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_settings_service() {
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use settings_flash::Saved;
    /// Saving the settings failed; no more settings saves until the next boot.
    static FAILED: AtomicBool = AtomicBool::new(false);
    /// A save may have left the other sector to erase ahead.
    static SPARE: AtomicBool = AtomicBool::new(false);
    /// A save waits for USB audio to stand still (logged once).
    static WAITING: AtomicBool = AtomicBool::new(false);
    /// USB audio fills at the last turn.
    static FILLS: AtomicU32 = AtomicU32::new(u32::MAX);
    unsafe extern "C" {
        fn esp_timer_get_time() -> i64;
    }
    // SAFETY: IDF's monotonic, task-safe clock; diagnostic telemetry passes three u32.
    let now_us = || unsafe { esp_timer_get_time() } as u64;
    let report = |event, value| unsafe { ruzina_bridge_load_report(0, event, value) };
    let fills = crate::controller_audio::FILLS.load(Relaxed);
    let audio_still = FILLS.swap(fills, Relaxed) == fills;
    let started = now_us();
    // A new password for the deck's network (or the default), once no deck plays: NVS
    // writes flash, and this task's stack is internal RAM.
    #[cfg(feature = "idf-web-remote")]
    if !crate::media_signal::playing().into_iter().any(|p| p)
        && let Some(mut password) = crate::deck_network::take()
    {
        unsafe extern "C" {
            fn ruzina_wifi_change_password(password: *const u8) -> i32;
        }
        let pointer = if password[0] == 0 {
            core::ptr::null()
        } else {
            password.as_ptr()
        };
        // SAFETY: a NUL-terminated buffer that outlives the call, or null; C copies it.
        let result = unsafe { ruzina_wifi_change_password(pointer) };
        password.fill(0);
        report(settings_event::NETWORK, result as u32);
    }
    // A failed settings save stops the settings' saves, not the network password (NVS).
    if FAILED.load(Relaxed) {
        return;
    }
    if !crate::media_signal::playing().into_iter().any(|p| p)
        && let Some(settings) = crate::deck_settings::take_owed((started / 1_000) as u32)
    {
        match settings_flash::save(&settings, audio_still) {
            Saved::Yes => {
                WAITING.store(false, Relaxed);
                SPARE.store(true, Relaxed);
                report(
                    settings_event::SAVED,
                    now_us().saturating_sub(started) as u32,
                );
            }
            Saved::Waits => {
                crate::deck_settings::owe_again();
                if !WAITING.swap(true, Relaxed) {
                    report(settings_event::WAITS, 0);
                }
            }
            Saved::Failed => {
                FAILED.store(true, Relaxed);
                report(settings_event::FAILED, 0);
                return;
            }
        }
    }
    if audio_still && SPARE.load(Relaxed) {
        let started = now_us();
        match settings_flash::erase_spare() {
            Ok(true) => report(
                settings_event::SPARE_ERASED,
                now_us().saturating_sub(started) as u32,
            ),
            Ok(false) => SPARE.store(false, Relaxed),
            Err(()) => {
                FAILED.store(true, Relaxed);
                report(settings_event::FAILED, 1);
            }
        }
    }
}

/// How long USB audio fills must stand still before the journal may erase ahead.
#[cfg(feature = "idf-deck-engine")]
const AUDIO_IDLE_US: u64 = 200_000;

/// Load-path telemetry events; values are scalars only.
/// The Hot Cue journal on its flash partition, as the native firmware keeps it.
#[cfg(feature = "idf-deck-engine")]
mod hot_cue_flash {
    use ruzina_hot_cues::RecordBackedHotCueStore;
    use ruzina_hot_cues::journal::{HotCueJournalBackend, HotCueJournalFlash};

    unsafe extern "C" {
        fn ruzina_bridge_hotcue_read(offset: u32, out: *mut u8, len: u32) -> i32;
        fn ruzina_bridge_hotcue_write(offset: u32, data: *const u8, len: u32) -> i32;
        fn ruzina_bridge_hotcue_erase_sector(offset: u32) -> i32;
    }

    pub(super) struct Flash;

    impl HotCueJournalFlash for Flash {
        type Error = ();

        fn read(&mut self, offset: u32, output: &mut [u8]) -> Result<(), ()> {
            // SAFETY: C writes `len` bytes into `output` and keeps no pointer.
            let status = unsafe {
                ruzina_bridge_hotcue_read(offset, output.as_mut_ptr(), output.len() as u32)
            };
            if status == 0 { Ok(()) } else { Err(()) }
        }

        fn write_nor(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
            // SAFETY: C reads `len` bytes from `data` and keeps no pointer.
            let status =
                unsafe { ruzina_bridge_hotcue_write(offset, data.as_ptr(), data.len() as u32) };
            if status == 0 { Ok(()) } else { Err(()) }
        }

        fn erase_sector(&mut self, offset: u32) -> Result<(), ()> {
            // SAFETY: scalar argument; the partition bounds the erase.
            let status = unsafe { ruzina_bridge_hotcue_erase_sector(offset) };
            if status == 0 { Ok(()) } else { Err(()) }
        }
    }

    pub(super) type Store = RecordBackedHotCueStore<HotCueJournalBackend<Flash>>;

    pub(super) const fn store() -> Store {
        RecordBackedHotCueStore::new(HotCueJournalBackend::new(Flash))
    }
}

#[cfg(feature = "idf-media-load")]
mod load_event {
    /// Mounted; value is the partition's first LBA.
    pub const MOUNTED: u32 = 1;
    /// Catalog published; value is the track count.
    pub const CATALOG: u32 = 2;
    /// Playlist nodes published with that catalog.
    pub const PLAYLISTS: u32 = 3;
    /// One track's preflight; value is `index << 8 | outcome`.
    pub const TRACK: u32 = 4;
    /// Pass complete; value is the number of tracks loaded with analysis.
    pub const PASS: u32 = 5;
    /// Failure; value is the stage (1 mount, 2 allocation, 3 import, 4 stale).
    pub const FAILED: u32 = 6;
    /// A Hot Cue bank reached flash; value is the time it took in microseconds.
    #[cfg(feature = "idf-deck-engine")]
    pub const HOT_CUES_SAVED: u32 = 17;
    /// The Hot Cue journal failed and is off until the next boot; value is 1
    /// for a read, 2 for a write, 3 for erasing a spare sector ahead of time.
    #[cfg(feature = "idf-deck-engine")]
    pub const HOT_CUES_FAILED: u32 = 18;
    /// A spare journal sector was erased ahead of time, while no USB audio flowed;
    /// value is the time it took in microseconds.
    #[cfg(feature = "idf-deck-engine")]
    pub const HOT_CUES_SPARE_ERASED: u32 = 19;
}

/// Mount, import `export.pdb` and preflight every catalog track, repeatedly.
/// Track outcomes: 0 analysis loaded, 1 no analysis, 2 source error, 3 stale.
/// Read-only: the SD owner denies every write command.
#[cfg(feature = "idf-media-load")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_load_run() -> i32 {
    #[cfg(feature = "deck-play")]
    struct RevokeOnExit;
    #[cfg(feature = "deck-play")]
    impl Drop for RevokeOnExit {
        fn drop(&mut self) {
            crate::media_signal::revoke();
            #[cfg(feature = "idf-deck-engine")]
            crate::deck_resources::GATE.fail();
        }
    }
    #[cfg(feature = "deck-play")]
    let _revoke_on_exit = RevokeOnExit;
    use crate::media_load::{Error, import_catalog, preflight, volume_identity};
    use alloc::boxed::Box;
    use ruzina_media_catalog::{CatalogLoadCandidate, CatalogPublicationId};
    use ruzina_media_load::pdb::{PdbNameStage, VecCatalogStage};

    // SAFETY: diagnostic telemetry passes three u32 POD values only.
    let report = |pass, event, value| unsafe { ruzina_bridge_load_report(pass, event, value) };
    let Some(binding) = with_state(MEDIA, |state| state.as_ref().map(|s| s.binding)) else {
        return -1;
    };
    let current = || Port(MEDIA).is_current(binding);
    #[cfg(feature = "idf-deck-engine")]
    let prepared = {
        use crate::deck_resources::{GATE, prepare, prepare_again};
        report(0, 14, 0); // resource preparation starts, before mount/catalog/UAC
        // A later session (a stick put back) keeps the rings and takes new producers.
        let rings = &crate::deck_play::RINGS;
        let Some(producers) =
            prepare(&GATE, rings, current).or_else(|| prepare_again(&GATE, rings, current))
        else {
            report(0, load_event::FAILED, 2 << 8 | 1);
            return -7;
        };
        report(0, 15, 1); // both rings and permanent producer stores are ready
        producers
    };
    let Some(mut client) = filesystem_device(ReadClient::new(Port(MEDIA), binding)) else {
        report(0, load_event::FAILED, 2 << 8 | 2);
        return -7;
    };
    let mut volume = match block_on(crate::exfat_fixture::mount(
        &mut client,
        binding.lease,
        &current,
    )) {
        Ok(volume) => volume,
        Err(error) => {
            report(0, load_event::FAILED, 1 << 8 | error as u32);
            return -4;
        }
    };
    report(
        0,
        load_event::MOUNTED,
        volume.device().range().first_block() as u32,
    );
    let identity = volume_identity(&volume);
    // Capacity is reserved once, in PSRAM, before any page is read.
    let (Ok(mut names), Ok(mut stage)) = (PdbNameStage::try_new(), VecCatalogStage::try_new())
    else {
        report(0, load_event::FAILED, 2 << 8);
        return -7;
    };
    // With deck playback the first pass hands the task to `serve_decks`.
    #[cfg_attr(feature = "idf-deck-play", allow(clippy::never_loop))]
    for pass in 1..=u32::MAX {
        stage.prepare_generation(binding.lease);
        names.clear();
        // The import and preflight futures hold owned read buffers across
        // awaits (tens of KiB). They live in the PSRAM heap, as the native
        // tasks keep theirs in static memory, not on the 48 KiB task stack.
        let probe = match block_on(Box::pin(import_catalog(
            &mut volume,
            identity,
            &current,
            &mut names,
            &mut stage,
        ))) {
            Ok(probe) => probe,
            Err(_) => {
                stage.invalidate(binding.lease);
                report(pass, load_event::FAILED, 3 << 8);
                return -8;
            }
        };
        let Some(snapshot) = stage.current() else {
            report(pass, load_event::FAILED, 3 << 8);
            return -8;
        };
        let (publication, tracks) = (
            CatalogPublicationId {
                lease: snapshot.lease(),
                revision: snapshot.revision(),
            },
            snapshot.len(),
        );
        report(pass, load_event::CATALOG, tracks as u32);
        if pass == 1 {
            for (index, track) in (0..tracks).filter_map(|i| snapshot.get(i).map(|t| (i, t))) {
                let (artist, title) = (track.artist.as_str(), track.title.as_str());
                // SAFETY: both slices outlive the call; C copies and keeps no pointer.
                unsafe {
                    ruzina_bridge_load_title(
                        index as u32,
                        artist.as_ptr(),
                        artist.len() as u32,
                        title.as_ptr(),
                        title.len() as u32,
                    )
                };
            }
            // The deck screen's Library, by catalog index.
            #[cfg(feature = "idf-slint-ui")]
            crate::deck_view::publish_library(
                (0..tracks)
                    .map(|i| {
                        snapshot.get(i).map_or_else(Default::default, |track| {
                            crate::deck_view::LibraryRow {
                                title: track.title.as_str().into(),
                                artist: track.artist.as_str().into(),
                                key: track.key.as_str().into(),
                                bpm_x100: track.bpm_x100,
                                duration_ms: track.duration_ms,
                            }
                        })
                    })
                    .collect(),
            );
        }
        if let Some(playlists) = probe.playlists {
            report(pass, load_event::PLAYLISTS, playlists.nodes);
        }
        // The deck screen's playlists, with the catalog they were built on.
        #[cfg(feature = "idf-slint-ui")]
        if pass == 1
            && let Some(index) = stage
                .playlists()
                .filter(|index| index.publication() == publication && !index.is_empty())
        {
            crate::deck_view::publish_shelf(crate::deck_view::Shelf::from_index(index));
        }
        // Each track's Rekordbox cues, kept from the pass below for its loads.
        // Without the memory a load just starts with no Rekordbox cues.
        #[cfg(feature = "idf-deck-engine")]
        let source_cues = {
            let mut banks = alloc::vec::Vec::new();
            if banks.try_reserve_exact(tracks).is_ok() {
                banks.resize(
                    tracks,
                    ruzina_hot_cues::HotCueBank::empty(ruzina_core::MediaTrackId([0; 16])),
                );
            }
            core::cell::RefCell::new(banks)
        };
        let published = |candidate: CatalogPublicationId| {
            candidate == publication
                && stage.current().is_some_and(|snapshot| {
                    snapshot.lease() == candidate.lease && snapshot.revision() == candidate.revision
                })
        };
        // One track's preflight; `detail` also reports the selected-track view.
        // Returns the outcome, or `None` when the catalog snapshot is gone.
        let run = |volume: &mut crate::exfat_fixture::Volume<_>,
                   index: usize,
                   detail: bool|
         -> Option<u32> {
            let track = stage
                .current()
                .and_then(|snapshot| snapshot.get(index).copied())?;
            let candidate = CatalogLoadCandidate {
                publication,
                index: index as u16,
                track,
            };
            let prepared = block_on(Box::pin(preflight(
                volume, candidate, pass, &current, &published,
            )));
            if detail && prepared.is_ok() {
                let view = prepared
                    .as_ref()
                    .ok()
                    .and_then(|p| p.publication.as_ref())
                    .map(|publication| publication.view());
                let mut peaks = [0u8; DETAIL_PEAKS];
                let (mut beats, mut cues, mut memory, mut columns) = (0, 0, 0, 0);
                if let Some(view) = &view {
                    beats = view.beat_grid().map_or(0, |grid| grid.beats().len());
                    (cues, memory) = (view.cues().len(), view.memory_cues().len());
                    for (peak, column) in peaks.iter_mut().zip(view.preview()) {
                        *peak = (column.peak >> 8) as u8;
                        columns += 1;
                    }
                }
                let key = track.key.as_str();
                // SAFETY: `key` and `peaks` outlive the call; C copies and
                // keeps no pointer. All other arguments are scalars.
                unsafe {
                    ruzina_bridge_load_detail(
                        index as u32,
                        track.bpm_x100,
                        track.duration_ms,
                        key.as_ptr(),
                        key.len() as u32,
                        beats as u32,
                        cues as u32,
                        memory as u32,
                        peaks.as_ptr(),
                        columns,
                    )
                };
            }
            #[cfg(feature = "idf-deck-engine")]
            if let Ok(prepared) = &prepared
                && let Some(bank) = source_cues.borrow_mut().get_mut(index)
            {
                *bank = prepared.source;
            }
            Some(match prepared {
                Ok(prepared) if prepared.publication.is_some() => 0,
                Ok(_) => 1,
                Err(Error::Source) => 2,
                Err(Error::Stale) => 3,
            })
        };
        let mut loaded = 0u32;
        for index in 0..tracks {
            use core::sync::atomic::Ordering;
            // A selection is served out of turn, before the next track.
            if LOAD_DETAIL_OWED.swap(false, Ordering::Acquire) {
                let selected = LOAD_SELECTED.load(Ordering::Relaxed) as usize;
                if selected < tracks && run(&mut volume, selected, true) == Some(3) {
                    report(pass, load_event::TRACK, (selected as u32) << 8 | 3);
                    report(pass, load_event::FAILED, 4 << 8);
                    return -6;
                }
            }
            let Some(outcome) = run(&mut volume, index, false) else {
                report(pass, load_event::FAILED, 4 << 8);
                return -6;
            };
            loaded += u32::from(outcome == 0);
            if pass == 1 || outcome == 3 {
                report(pass, load_event::TRACK, (index as u32) << 8 | outcome);
            }
            if outcome == 3 {
                report(pass, load_event::FAILED, 4 << 8);
                return -6;
            }
            // SAFETY: dedicated task only; yield one tick between tracks.
            unsafe { ruzina_bridge_fixture_yield() };
        }
        report(pass, load_event::PASS, loaded);
        if !current() {
            return -6;
        }
        #[cfg(feature = "soak-autoplay")]
        crate::soak_autoplay::publish_catalog(tracks as u32);
        // With deck playback the first pass is the only one: the task then
        // serves selections and decodes deck 1 instead of re-reading the card.
        #[cfg(feature = "idf-deck-play")]
        return serve_decks(
            |index| {
                stage.current().and_then(|snapshot| {
                    snapshot
                        .get(index as usize)
                        .map(|t| (t.track_id.0, t.bpm_x100))
                })
            },
            (pass, tracks),
            &mut volume,
            &current,
            |volume, index| run(volume, index, true),
            |index| {
                stage
                    .current()
                    .and_then(|snapshot| snapshot.get(index as usize).map(|t| t.audio_path))
                    .map(CatalogPath)
            },
            #[cfg(feature = "idf-deck-engine")]
            (
                prepared,
                |index| source_cues.borrow().get(index as usize).copied(),
                // The screen's view of a track a deck loaded: its catalog texts and its
                // analysis, read again because the startup pass keeps none of it.
                |volume: &mut crate::exfat_fixture::Volume<_>, index: u32| {
                    use crate::deck_view::LoadedTrack;
                    let Some(track) = stage
                        .current()
                        .and_then(|snapshot| snapshot.get(index as usize).copied())
                    else {
                        return LoadedTrack::none();
                    };
                    let candidate = CatalogLoadCandidate {
                        publication,
                        index: index as u16,
                        track,
                    };
                    let analysis = block_on(Box::pin(preflight(
                        volume, candidate, pass, &current, &published,
                    )))
                    .ok()
                    .and_then(|prepared| prepared.publication);
                    LoadedTrack {
                        index,
                        title: track.title.as_str().into(),
                        artist: track.artist.as_str().into(),
                        key: track.key.as_str().into(),
                        duration_ms: track.duration_ms,
                        analysis,
                        #[cfg(feature = "idf-slint-ui")]
                        cover: read_cover(volume, track.artwork_path.as_str(), &current),
                        #[cfg(not(feature = "idf-slint-ui"))]
                        cover: None,
                    }
                },
            ),
        );
        // SAFETY: task-only cooperative delay between passes.
        #[cfg(not(feature = "idf-deck-play"))]
        unsafe {
            ruzina_bridge_delay()
        };
    }
    0
}

/// A track's cover for the deck screen: Rekordbox's larger copy (`a1_m.jpg`) when the
/// export has one, else the 80-pixel `a1.jpg`, decoded to `COVER_EDGE` square. `None`
/// when the track has no cover, the file is missing, too large or not a baseline JPEG,
/// or the lease ended.
#[cfg(feature = "idf-slint-ui")]
fn read_cover<D: OwnedBlockDevice<Buffer = Sector>>(
    volume: &mut crate::exfat_fixture::Volume<D>,
    path: &str,
    current: &impl Fn() -> bool,
) -> Option<alloc::vec::Vec<u16>> {
    use crate::deck_view::COVER_EDGE;
    use ruzina_media_catalog::artwork::{ARTWORK_MAX_FILE_BYTES, decode_thumbnail};
    use ruzina_media_catalog::jpeg::BaselineJpegDecoder;
    use ruzina_media_fs::{AsyncFileSystem, FileHandle};
    let stem = path.strip_suffix(".jpg")?;
    let medium = alloc::format!("{stem}_m.jpg");
    for path in [medium.as_str(), path] {
        if !current() {
            return None;
        }
        let Ok(mut file) = block_on(volume.open_read(path)) else {
            continue;
        };
        let len = FileHandle::len(&file);
        let mut jpeg = alloc::vec::Vec::new();
        let fits = len != 0
            && len <= ARTWORK_MAX_FILE_BYTES
            && jpeg.try_reserve_exact(len as usize).is_ok();
        if fits {
            jpeg.resize(len as usize, 0);
            let mut filled = 0;
            while filled < jpeg.len() {
                match block_on(volume.read(&mut file, &mut jpeg[filled..])) {
                    Ok(0) | Err(_) => break,
                    Ok(bytes) => filled += bytes,
                }
            }
            jpeg.truncate(filled);
        }
        let _ = block_on(volume.close_file(file));
        if !fits || jpeg.len() as u64 != len || !current() {
            continue;
        }
        let mut cover = alloc::vec![0u16; usize::from(COVER_EDGE) * usize::from(COVER_EDGE)];
        // The decoder's accumulators are tens of KiB: PSRAM, not the task's stack.
        let mut decoder = alloc::boxed::Box::new(BaselineJpegDecoder::new());
        if decode_thumbnail(&jpeg, COVER_EDGE, &mut cover, &mut *decoder).is_ok() {
            return Some(cover);
        }
    }
    None
}

#[cfg(feature = "idf-deck-play")]
struct CatalogPath(ruzina_media_catalog::CatalogText<{ ruzina_media_catalog::CATALOG_PATH_MAX }>);

#[cfg(feature = "idf-deck-play")]
impl AsRef<str> for CatalogPath {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

/// Deck audio files on the exFAT volume, each operation under the live lease.
#[cfg(feature = "idf-deck-play")]
struct VolumeFiles<'a, D: OwnedBlockDevice<Buffer = Sector>, C: Fn() -> bool> {
    volume: &'a mut crate::exfat_fixture::Volume<D>,
    current: &'a C,
}

#[cfg(feature = "idf-deck-play")]
impl<D: OwnedBlockDevice<Buffer = Sector>, C: Fn() -> bool> crate::deck_play::SourceFiles
    for VolumeFiles<'_, D, C>
{
    type File = <crate::exfat_fixture::Volume<D> as ruzina_media_fs::AsyncFileSystem>::File;

    fn open(&mut self, path: &str) -> Option<Self::File> {
        use ruzina_media_fs::AsyncFileSystem;
        if !(self.current)() {
            return None;
        }
        block_on(self.volume.open_read(path)).ok()
    }

    fn now_us(&self) -> u64 {
        unsafe extern "C" {
            fn esp_timer_get_time() -> i64;
        }
        // SAFETY: IDF monotonic task-safe clock, no retained pointer.
        unsafe { esp_timer_get_time() as u64 }
    }
    fn len(&self, file: &Self::File) -> u64 {
        ruzina_media_fs::FileHandle::len(file)
    }

    fn read_at(&mut self, file: &mut Self::File, offset: u64, out: &mut [u8]) -> Option<usize> {
        use ruzina_media_fs::AsyncFileSystem;
        if !(self.current)() {
            return None;
        }
        let volume = &mut *self.volume;
        block_on(async {
            volume.seek_absolute(file, offset).await.ok()?;
            let bytes = volume.read(file, out).await.ok()?;
            (self.current)().then_some(bytes)
        })
    }

    fn close(&mut self, file: Self::File) {
        use ruzina_media_fs::AsyncFileSystem;
        let _ = block_on(self.volume.close_file(file));
    }
}

/// Deck playback telemetry, through the load report. Values carry the deck
/// (0 deck 1, 1 deck 2) in bits 24 and up.
#[cfg(feature = "idf-deck-play")]
mod play_event {
    /// A deck decodes a track; value is `deck << 24 | index << 8 | codec`
    /// (1 WAV, 2 MP3, 3 FLAC).
    pub const READY: u32 = 7;
    /// The track's source rate in Hz, `deck << 24 | rate`.
    pub const RATE: u32 = 8;
    /// The track failed to load; value is `deck << 24 | index << 8 | stage`
    /// (1 path, 2 open, 3 format, 4 decode).
    pub const FAILED: u32 = 9;
    /// The track ended; value is `deck << 24 | index << 8 | faulted`.
    pub const ENDED: u32 = 10;
    /// A seek reopened the track; value is `deck << 24 | failed << 23 | ms`
    /// (ms capped at 23 bits).
    pub const SEEKED: u32 = 11;
    /// The MP3 frame walk finished; value is `deck << 24 | ms since load`.
    pub const INDEXED: u32 = 16;
}

/// After the first pass: serve detail selections and the deck producers
/// until the lease ends. Deck 1's producer exists from the start; deck 2's
/// (with `deck-mix`) is allocated at its first Load. Returns only on a lost
/// lease or allocation failure.
#[cfg(feature = "idf-deck-play")]
#[cfg_attr(not(feature = "idf-deck-engine"), allow(unused_variables))]
fn serve_decks<D: OwnedBlockDevice<Buffer = Sector>, C: Fn() -> bool, P: AsRef<str>>(
    track: impl Fn(u32) -> Option<([u8; 16], u32)>,
    (pass, tracks): (u32, usize),
    volume: &mut crate::exfat_fixture::Volume<D>,
    current: &C,
    detail: impl Fn(&mut crate::exfat_fixture::Volume<D>, usize) -> Option<u32>,
    path: impl Fn(u32) -> Option<P>,
    #[cfg(feature = "idf-deck-engine")] (prepared, source_cues, analyse): (
        [crate::deck_play::Producer<
            <crate::exfat_fixture::Volume<D> as ruzina_media_fs::AsyncFileSystem>::File,
        >; 2],
        impl Fn(u32) -> Option<ruzina_hot_cues::HotCueBank>,
        impl Fn(&mut crate::exfat_fixture::Volume<D>, u32) -> crate::deck_view::LoadedTrack,
    ),
) -> i32 {
    use crate::deck_play::{COMMANDS, DECKS, Event, RINGS, SourceFiles};
    #[cfg(not(feature = "idf-deck-engine"))]
    use crate::deck_play::{Producer, attach_ring};
    use core::sync::atomic::Ordering;
    // SAFETY: diagnostic telemetry passes three u32 POD values only.
    let report = |event, value| unsafe { ruzina_bridge_load_report(pass, event, value) };
    #[cfg(not(feature = "idf-deck-engine"))]
    if !attach_ring(0) {
        report(load_event::FAILED, 2 << 8 | 1);
        return -7;
    }
    #[cfg(not(feature = "idf-deck-engine"))]
    let mut producers: [Option<Producer<_>>; 2] = [Some(Producer::new()), None];
    #[cfg(feature = "idf-deck-engine")]
    let mut producers = prepared.map(Some);
    #[cfg(feature = "idf-deck-engine")]
    let mut pending_results = [None; 2];
    #[cfg(feature = "idf-deck-engine")]
    let mut pending_seeks = [None; 2];
    #[cfg(feature = "idf-deck-engine")]
    let mut sources = [None; 2];
    #[cfg(feature = "idf-deck-engine")]
    let mut active_loads = [None; 2];
    #[cfg(feature = "idf-deck-engine")]
    let mut active_seeks = [None; 2];
    // Tracks a deck loaded, for the screen: catalog index and whether it is ready.
    #[cfg(feature = "idf-deck-engine")]
    let mut screen_tracks: [Option<(u32, bool)>; 2] = [None; 2];
    #[cfg(feature = "idf-deck-engine")]
    let lease = with_state(MEDIA, |s| s.as_ref().unwrap().binding.lease);
    // A lease the deck engine never took, from a session before, gives way to this one.
    #[cfg(feature = "idf-deck-engine")]
    {
        let _ = crate::deck_transport::MEDIA[MEDIA].take();
        let _ = crate::deck_transport::MEDIA[MEDIA].put(lease);
    }
    // The journal takes banks again in each media session, even after one failed.
    #[cfg(feature = "idf-deck-engine")]
    let mut hot_cues = Some(hot_cue_flash::store());
    #[cfg(feature = "idf-deck-engine")]
    crate::deck_transport::HOT_CUE_STORE_UP.store(true, Ordering::Release);
    // USB audio fills as last seen, and when they last moved; whether spare journal
    // sectors may still hold data.
    #[cfg(feature = "idf-deck-engine")]
    let (mut audio_fills, mut audio_seen_us, mut spares_left) = (u32::MAX, 0u64, true);
    // USB 2's catalog, read between decode turns; its reader outlives this session.
    #[cfg(feature = "idf-deck-engine")]
    // SAFETY: `serve_decks` runs only on the client task, one session at a time.
    let usb_2 = unsafe { second_source::client_usb_2() };
    let mut deck_two_first = false;
    let mut detail_deferred = false;
    let mut last_turn_us = 0u64;
    let mut maximum_gap_us = 0u64;
    let mut turns = 0u32;
    #[cfg(feature = "producer-profile")]
    let mut last_profile_publish = 0u64;
    #[cfg(feature = "producer-profile")]
    let (mut owner_profile, mut owner_end) = (crate::producer_profile::Stats::default(), 0u64);
    loop {
        let now = VolumeFiles {
            volume: &mut *volume,
            current,
        }
        .now_us();
        if last_turn_us != 0 {
            maximum_gap_us = maximum_gap_us.max(now.saturating_sub(last_turn_us));
        }
        last_turn_us = now;
        turns = turns.wrapping_add(1);
        #[cfg(feature = "producer-profile")]
        let mut poll_wall = 0u64;
        let playing = crate::media_signal::playing();
        if playing.into_iter().any(|p| p) && LOAD_DETAIL_OWED.load(Ordering::Acquire) {
            if !detail_deferred {
                report(12, 0);
                detail_deferred = true;
            }
        } else if LOAD_DETAIL_OWED.swap(false, Ordering::Acquire) {
            detail_deferred = false;
            let selected = LOAD_SELECTED.load(Ordering::Relaxed) as usize;
            if selected < tracks && detail(volume, selected) == Some(3) {
                report(load_event::FAILED, 4 << 8);
                return -6;
            }
        }
        // Flash stalls everything running from it, the USB audio task included,
        // so a bank waits until no deck plays.
        #[cfg(feature = "idf-deck-engine")]
        if !playing.into_iter().any(|p| p)
            && let Some(bank) = crate::deck_transport::HOT_CUE_SAVES.take()
        {
            use ruzina_hot_cues::HotCueStore;
            let saved = hot_cues.as_mut().map(|store| store.save(&bank).is_ok());
            let took = VolumeFiles {
                volume: &mut *volume,
                current,
            }
            .now_us()
            .saturating_sub(now);
            // A rotation may have left a spare with data.
            spares_left = true;
            match saved {
                Some(true) => report(load_event::HOT_CUES_SAVED, took as u32),
                Some(false) => {
                    hot_cues = None;
                    crate::deck_transport::HOT_CUE_STORE_UP.store(false, Ordering::Release);
                    report(load_event::HOT_CUES_FAILED, 2);
                }
                None => {}
            }
            // The engine keeps a bank flash did not take, for the next session.
            crate::deck_transport::hot_cue_save_done(saved == Some(true));
        }
        // Erasing a flash sector stalls everything running from flash and PSRAM for
        // tens of milliseconds, the USB audio fill included. With no audio flowing
        // (no controller yet, or it is unplugged), the journal erases one spare sector
        // ahead of time per turn, so that later saves need no erase.
        #[cfg(feature = "idf-deck-engine")]
        {
            let fills = crate::controller_audio::FILLS.load(Ordering::Relaxed);
            if fills != audio_fills {
                audio_fills = fills;
                audio_seen_us = now;
            } else if spares_left && now.saturating_sub(audio_seen_us) >= AUDIO_IDLE_US {
                use ruzina_hot_cues::journal::HotCueJournalError;
                let clock = |volume: &mut _| VolumeFiles { volume, current }.now_us();
                let started = clock(&mut *volume);
                let erased = hot_cues
                    .as_mut()
                    .map(|store| store.backend_mut().erase_spare());
                let took = clock(&mut *volume).saturating_sub(started);
                match erased {
                    Some(Ok(Some(_))) => report(load_event::HOT_CUES_SPARE_ERASED, took as u32),
                    Some(Ok(None)) | None => spares_left = false,
                    Some(Err(HotCueJournalError::Flash(()) | HotCueJournalError::OutOfBounds)) => {
                        hot_cues = None;
                        crate::deck_transport::HOT_CUE_STORE_UP.store(false, Ordering::Release);
                        report(load_event::HOT_CUES_FAILED, 3);
                    }
                    Some(Err(_)) => spares_left = false,
                }
            }
        }
        let mut busy = false;
        // One poll per deck per turn, starting with the other deck each
        // turn, so neither ring waits behind the other's reads.
        let order = crate::producer_schedule::order(
            [&RINGS[0], &RINGS[1]],
            playing,
            crate::media_signal::pitch(),
            deck_two_first,
        );
        for deck in order.into_iter().filter(|&deck| deck < DECKS) {
            #[cfg(feature = "idf-deck-engine")]
            for (screen_deck, pending) in screen_tracks.iter_mut().enumerate() {
                if let Some((index, ready)) = pending.take() {
                    let loaded = if ready {
                        analyse(volume, index)
                    } else {
                        crate::deck_view::LoadedTrack::none()
                    };
                    crate::deck_view::publish_track(screen_deck, alloc::boxed::Box::new(loaded));
                }
            }
            #[cfg(feature = "idf-deck-engine")]
            if let Some(result) = pending_results[deck].take() {
                if let Err(result) = crate::deck_transport::LOAD_RESULTS[deck].put(result) {
                    pending_results[deck] = Some(result);
                }
                continue;
            }
            #[cfg(feature = "idf-deck-engine")]
            if let Some(result) = pending_seeks[deck].take() {
                if let Err(result) = crate::deck_transport::SEEK_RESULTS[deck].put(result) {
                    pending_seeks[deck] = Some(result);
                }
                continue;
            }
            #[cfg(feature = "idf-deck-engine")]
            let request = if active_loads[deck].is_none() && active_seeks[deck].is_none() {
                crate::deck_transport::LOAD_REQUESTS[deck].take()
            } else {
                None
            };
            #[cfg(feature = "idf-deck-engine")]
            let needs_producer = request.is_some();
            #[cfg(not(feature = "idf-deck-engine"))]
            let needs_producer = COMMANDS[deck].pending_load();
            if producers[deck].is_none() && needs_producer {
                #[cfg(feature = "idf-deck-engine")]
                {
                    report(load_event::FAILED, 2 << 8 | 1);
                    return -7;
                }
                #[cfg(not(feature = "idf-deck-engine"))]
                {
                    if !attach_ring(deck) {
                        report(load_event::FAILED, 2 << 8 | 1);
                        return -7;
                    }
                    producers[deck] = Some(Producer::new());
                }
            }
            let Some(producer) = producers[deck].as_mut() else {
                continue;
            };
            // A decode turn keeps out of a USB audio fill, as the screen does.
            #[cfg(feature = "idf-deck-mix")]
            decoder_gap::wait(&RINGS[deck]);
            let mut files = VolumeFiles {
                volume: &mut *volume,
                current,
            };
            #[cfg(feature = "producer-profile")]
            let (poll_start, poll_head) = (files.now_us(), RINGS[deck].profile_head());
            #[cfg(not(feature = "idf-deck-engine"))]
            let (worked, event) = producer.poll(&mut files, &RINGS[deck], &COMMANDS[deck], &path);
            #[cfg(feature = "idf-deck-engine")]
            let (worked, event) = if let Some(request) = request {
                let selected_path = path(request.index);
                if !current() {
                    return -6;
                }
                match crate::deck_transport::begin_load(
                    deck,
                    request,
                    lease,
                    producer,
                    &mut files,
                    selected_path.as_ref().map(AsRef::as_ref),
                ) {
                    Ok(event) => {
                        active_loads[deck] = Some(request);
                        (true, event)
                    }
                    Err(()) => (false, None),
                }
            } else if active_loads[deck].is_none() && active_seeks[deck].is_none() {
                if let Some(request) = crate::deck_transport::SEEK_REQUESTS[deck].take() {
                    if sources[deck] != Some(request.source) {
                        pending_seeks[deck] = Some(crate::deck_transport::SeekResult {
                            request,
                            outcome: crate::deck_transport::SeekOutcome::Cancelled,
                            epoch: RINGS[deck].epoch(),
                            position_ms: 0,
                        });
                        (true, None)
                    } else {
                        active_seeks[deck] = Some(request);
                        (
                            true,
                            producer.begin_seek(&mut files, &RINGS[deck], request.target_ms),
                        )
                    }
                } else {
                    producer.poll(&mut files, &RINGS[deck], &COMMANDS[deck], &path)
                }
            } else {
                producer.poll(&mut files, &RINGS[deck], &COMMANDS[deck], &path)
            };
            #[cfg(feature = "idf-deck-engine")]
            if let Some(Event::Ready { .. } | Event::Failed { .. }) = event
                && let Some(request) = active_loads[deck].take()
            {
                let ready = matches!(event, Some(Event::Ready { .. }));
                sources[deck] = ready.then_some(request);
                let (track_id, bpm_x100) = track(request.index).unwrap_or(([0; 16], 0));
                let id = ruzina_core::MediaTrackId(track_id);
                let persisted_cues = if ready {
                    use ruzina_hot_cues::HotCueStore;
                    match hot_cues.as_mut().map(|store| store.load(id)) {
                        Some(Ok(bank)) => bank,
                        Some(Err(_)) => {
                            hot_cues = None;
                            crate::deck_transport::HOT_CUE_STORE_UP.store(false, Ordering::Release);
                            report(load_event::HOT_CUES_FAILED, 1);
                            None
                        }
                        None => None,
                    }
                } else {
                    None
                };
                pending_results[deck] = Some(crate::deck_transport::LoadResult {
                    request,
                    ready,
                    track_id,
                    bpm_x100,
                    source_cues: source_cues(request.index)
                        .unwrap_or(ruzina_hot_cues::HotCueBank::empty(id)),
                    persisted_cues,
                });
                // Read once the deck's file handles are done with the volume.
                screen_tracks[deck] = Some((request.index, ready));
            }
            #[cfg(feature = "idf-deck-engine")]
            if let Some(Event::Seeked { ok, .. }) = event
                && let Some(request) = active_seeks[deck].take()
            {
                pending_seeks[deck] = Some(crate::deck_transport::seek_result(deck, request, ok));
            }
            #[cfg(feature = "producer-profile")]
            {
                let poll_end = files.now_us();
                producer.profile_poll(&RINGS[deck], poll_start, poll_end, worked, poll_head);
                poll_wall = poll_wall.saturating_add(poll_end.saturating_sub(poll_start));
            }
            busy |= worked;
            let tag = (deck as u32) << 24;
            match event {
                Some(Event::Ready { index, codec, rate }) => {
                    report(play_event::READY, tag | index << 8 | codec);
                    report(play_event::RATE, tag | rate);
                }
                Some(Event::Failed { index, stage }) => {
                    report(play_event::FAILED, tag | index << 8 | stage)
                }
                Some(Event::Seeked {
                    position_ms, ok, ..
                }) => report(
                    play_event::SEEKED,
                    tag | u32::from(!ok) << 23 | position_ms.min(0x7f_ffff),
                ),
                Some(Event::Ended { index, faulted }) => {
                    report(play_event::ENDED, tag | index << 8 | u32::from(faulted))
                }
                Some(Event::Indexed { elapsed_ms, .. }) => {
                    report(play_event::INDEXED, tag | elapsed_ms.min(0xff_ffff))
                }
                None => {}
            }
        }
        deck_two_first = !deck_two_first;
        #[cfg(feature = "idf-deck-engine")]
        usb_2.turn(&report);
        #[cfg(feature = "producer-profile")]
        if now.saturating_sub(last_profile_publish) >= 1_000_000 {
            let published_at = VolumeFiles {
                volume: &mut *volume,
                current,
            }
            .now_us();
            for (deck, producer) in producers.iter().enumerate() {
                if let Some(producer) = producer {
                    producer.profile_publish(
                        deck,
                        &RINGS[deck],
                        published_at,
                        playing[deck],
                        crate::media_signal::pitch()[deck],
                    );
                }
            }
            let mut owner_words = owner_profile.words();
            owner_words[2] = owner_end as u32;
            owner_words[3] = (owner_end >> 32) as u32;
            crate::producer_profile::publish(2, owner_words);
            last_profile_publish = now;
        }
        if turns.is_multiple_of(1024) {
            report(13, maximum_gap_us.min(u64::from(u32::MAX)) as u32);
        }
        if !current() {
            report(load_event::FAILED, 4 << 8);
            return -6;
        }
        if !busy {
            // SAFETY: dedicated task only; one tick while the rings are full.
            unsafe { ruzina_bridge_fixture_yield() };
        }
        #[cfg(feature = "producer-profile")]
        {
            owner_end = VolumeFiles {
                volume: &mut *volume,
                current,
            }
            .now_us();
            owner_profile.owner_turn(now, owner_end, poll_wall);
        }
    }
}

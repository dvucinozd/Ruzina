//! The client task with the deck engine: both sticks and both decks on one task.
//!
//! Each stick (0 USB 1, 1 USB 2) has its own mount and Rekordbox catalog, read as one
//! future polled once per decode turn, so a stick put in while a deck plays never stops
//! the decks: each poll runs only until the import waits for a read, which the stick's
//! own owner task does. A stick is offered to the decks once its catalog is in, and each
//! deck then decodes from the stick its track is on. A stick pulled out stops only the
//! decks reading it; the task runs while any stick is in, and waits for one while none is.

use super::{
    Binding, CatalogPath, DETAIL_PEAKS, LOAD_DETAIL_OWED, LOAD_SELECTED, Port, ReadClient,
    ReadPort, VolumeFiles, block_on, filesystem_device, hot_cue_flash, load_event, play_event,
    raw_waker, with_state,
};
use crate::deck_play::{COMMANDS, DECKS, Event, Producer, RINGS};
use crate::deck_transport::{LoadRequest, LoadResult, SeekOutcome, SeekResult};
use crate::deck_view::LoadedTrack;
use crate::media_signal::StickState;
use alloc::boxed::Box;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::Ordering;
use core::task::{Context, Poll, Waker};
use ruzina_hot_cues::HotCueBank;
use ruzina_media_catalog::{CatalogLoadCandidate, CatalogPublicationId};
use ruzina_media_load::pdb::{PdbNameStage, VecCatalogStage};

type Device = Sliced<ruzina_media_io::read_ahead::ReadAhead<ReadClient<Port>>>;

/// A catalog import's share of one decode turn, in microseconds: a poll that has run
/// this long gives the turn back at its next read, even one the read-ahead already holds.
/// Reads it held let one poll run 95 ms (USB 2's 189 tracks at boot, s275).
const IMPORT_SLICE_US: u32 = 4_000;

/// Whether an import poll is under way and has its slice still, and when it began
/// (`esp_timer`, low 32 bits). Only the client task touches them.
static SLICE_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static SLICE_START: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// An import poll begins at `now`, with its slice; or ends (`None`).
fn slice(now: Option<u32>) {
    if let Some(now) = now {
        SLICE_START.store(now, Ordering::Relaxed);
    }
    SLICE_ON.store(now.is_some(), Ordering::Relaxed);
}

/// The stick's read path for its volume: the read-ahead, giving the turn back once a
/// catalog import's poll has had its slice (`IMPORT_SLICE_US`). The decks' own reads,
/// outside an import's poll, never wait here.
pub(super) struct Sliced<D>(D);

/// Whether the import poll under way has had its slice; the first caller to see it
/// spent ends the slice, so a poll gives the turn back once.
fn slice_spent(now: u32) -> bool {
    let spent = SLICE_ON.load(Ordering::Relaxed)
        && now.wrapping_sub(SLICE_START.load(Ordering::Relaxed)) >= IMPORT_SLICE_US;
    if spent {
        slice(None);
    }
    spent
}

/// Pending once, then ready: the poll under way returns to its turn.
struct GiveBack(bool);

impl Future for GiveBack {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

impl<D: ruzina_media_io::OwnedBlockDevice<Buffer = [u8; 512]>> ruzina_media_io::OwnedBlockDevice
    for Sliced<D>
{
    type Error = D::Error;
    type Buffer = [u8; 512];

    fn geometry(&self) -> ruzina_media_block::BlockGeometry {
        self.0.geometry()
    }

    async fn read_blocks_owned(
        &mut self,
        first_block: u64,
        block_count: u32,
        buffer: Self::Buffer,
    ) -> Result<Self::Buffer, (Self::Error, Self::Buffer)> {
        if slice_spent(now_us() as u32) {
            GiveBack(false).await;
        }
        self.0
            .read_blocks_owned(first_block, block_count, buffer)
            .await
    }
}
type Volume = crate::stick_volume::Volume<Device>;
type File = <Volume as ruzina_media_fs::AsyncFileSystem>::File;

/// Load events for each stick, with the stick (0 USB 1, 1 USB 2) in bits 24 and up: its
/// catalog's track count; a failure, `stage << 8 | code` (1 mount, 2 allocation,
/// 3 import); its import's longest poll in microseconds; the stick gone; the import's
/// time in milliseconds.
pub(super) const CATALOG: u32 = 60;
pub(super) const FAILED: u32 = 61;
pub(super) const POLL_MAX_US: u32 = 62;
pub(super) const GONE: u32 = 63;
pub(super) const TOOK_MS: u32 = 64;
/// A load's reads, in microseconds (capped at 24 bits), with the stick in bits 24 and
/// up: the track's preflight (cues and analysis), before its file opens; its cover file,
/// read in a later turn and decoded on the cover task.
const PREFLIGHT_US: u32 = 65;
#[cfg(feature = "idf-slint-ui")]
const COVER_US: u32 = 66;
/// USB 1's catalog handed to the screen, in microseconds.
const PUBLISH_US: u32 = 67;

/// `tag` with microseconds since `start`, capped at 24 bits.
fn took(tag: u32, start: u64) -> u32 {
    tag | now_us().saturating_sub(start).min(0xff_ffff) as u32
}

/// The C clock: IDF's monotonic timer.
pub(super) fn now_us() -> u64 {
    unsafe extern "C" {
        fn esp_timer_get_time() -> i64;
    }
    // SAFETY: IDF monotonic task-safe clock, no retained pointer.
    unsafe { esp_timer_get_time() as u64 }
}

/// Whether stick `source`'s session `binding` is still the live one.
fn live(source: usize, binding: Binding) -> impl Fn() -> bool + Copy {
    move || Port(source).is_current(binding)
}

pub(super) fn publish_state(source: usize, binding: Binding, state: StickState) -> bool {
    with_state(source, |slot| {
        let current = slot.as_ref().is_some_and(|s| s.queue.is_current(binding));
        if current {
            crate::media_signal::set_stick(source, state);
        }
        current
    })
}

/// A stick whose catalog is in: its volume, which owns its client, and the catalog.
pub(super) struct Ready {
    source: usize,
    binding: Binding,
    volume: Volume,
    stage: VecCatalogStage,
    publication: CatalogPublicationId,
    tracks: usize,
    playlists: Option<u32>,
}

impl Ready {
    /// Makes this stick's session live for the engine. Its owner may have ended it since
    /// the turn began, and that revoke ran before this activation: then the activation
    /// is taken back at once, so a stick that is gone never reads as present.
    pub(super) fn go_live(&self) -> bool {
        let lease = self.binding.lease;
        crate::media_signal::activate_source(self.source, lease);
        if !publish_state(self.source, self.binding, StickState::Ready) {
            crate::media_signal::revoke_source(self.source);
            return false;
        }
        let _ = crate::deck_transport::MEDIA[self.source].take();
        let _ = crate::deck_transport::MEDIA[self.source].put(lease);
        true
    }

    #[cfg(test)]
    pub(super) fn lease(&self) -> ruzina_media_session::MediaLease {
        self.binding.lease
    }

    /// Track `index`'s id and BPM, for the engine.
    fn track(&self, index: u32) -> Option<([u8; 16], u32)> {
        let snapshot = self.stage.current()?;
        let track = snapshot.get(index as usize)?;
        Some((track.track_id.0, track.bpm_x100))
    }

    fn path(&self, index: u32) -> Option<CatalogPath> {
        let snapshot = self.stage.current()?;
        snapshot
            .get(index as usize)
            .map(|track| CatalogPath(track.audio_path))
    }

    /// Track `index`'s Rekordbox cues and its screen view (texts, analysis), read before
    /// the deck opens it. Its cover comes later (`cover`).
    fn prepare(
        &mut self,
        index: u32,
        report: &impl Fn(u32, u32),
    ) -> (Option<HotCueBank>, LoadedTrack) {
        let Self {
            source,
            binding,
            volume,
            stage,
            publication,
            ..
        } = self;
        let Some(track) = stage
            .current()
            .and_then(|snapshot| snapshot.get(index as usize).copied())
        else {
            return (None, LoadedTrack::none());
        };
        let current = live(*source, *binding);
        let publication = *publication;
        let published = |candidate: CatalogPublicationId| {
            candidate == publication
                && stage.current().is_some_and(|snapshot| {
                    snapshot.lease() == candidate.lease && snapshot.revision() == candidate.revision
                })
        };
        let candidate = CatalogLoadCandidate {
            publication,
            index: index as u16,
            track,
        };
        let tag = (*source as u32) << 24;
        let start = now_us();
        let prepared = block_on(Box::pin(crate::media_load::preflight(
            volume, candidate, 1, &current, &published,
        )))
        .ok();
        report(PREFLIGHT_US, took(tag, start));
        let cues = prepared.as_ref().map(|prepared| prepared.source);
        let view = LoadedTrack {
            index,
            stick: *source as u8,
            title: track.title.as_str().into(),
            artist: track.artist.as_str().into(),
            key: track.key.as_str().into(),
            duration_ms: track.duration_ms,
            analysis: prepared.and_then(|prepared| prepared.publication),
            cover: None,
            serial: 0,
        };
        (cues, view)
    }

    /// Reuse the validated partition and geometry, but give the artwork a
    /// separate filesystem cursor. No borrow of the decoder volume spans a turn.
    #[cfg(feature = "idf-slint-ui")]
    fn cover(&self, deck: usize, index: u32, serial: u32) -> Option<CoverRead> {
        let path = self.stage.current()?.get(index as usize)?.artwork_path;
        if !path.as_str().ends_with(".jpg") {
            return None;
        }
        let (source, binding) = (self.source, self.binding);
        let range = self.volume.device().range();
        let boot = self.volume.boot_info();
        let future = Box::pin(async move {
            use ruzina_media_io::{AsyncPartitionDevice, OwnedBlockDevice, read_ahead::ReadAhead};
            let port = super::CoverPort(Port(source), deck, serial);
            let client = ReadClient::new(port, binding);
            let device = Sliced(ReadAhead::try_new(client).ok()?);
            let mut partition = AsyncPartitionDevice::new(device, range);
            // ExFatAsyncVolume::new treats its scratch as the cached boot sector.
            let scratch = partition.read_blocks_owned(0, 1, [0; 512]).await.ok()?;
            let mut volume =
                ruzina_media_exfat::ExFatAsyncVolume::new(partition, scratch, boot, binding.lease)
                    .ok()?;
            let current =
                || live(source, binding)() && crate::deck_view::track_current(deck, serial);
            let files = super::read_cover(&mut volume, path.as_str(), &current).await;
            (!files.is_empty() && current()).then_some(files)
        });
        Some(CoverRead {
            deck,
            source,
            binding,
            serial,
            started: now_us(),
            future,
        })
    }

    /// The selected track's detail for the C display, as the startup pass reported it.
    fn detail(&mut self, index: u32) {
        let Self {
            source,
            binding,
            volume,
            stage,
            publication,
            ..
        } = self;
        let Some(track) = stage
            .current()
            .and_then(|snapshot| snapshot.get(index as usize).copied())
        else {
            return;
        };
        let current = live(*source, *binding);
        let publication = *publication;
        let published = |candidate: CatalogPublicationId| {
            candidate == publication
                && stage.current().is_some_and(|snapshot| {
                    snapshot.lease() == candidate.lease && snapshot.revision() == candidate.revision
                })
        };
        let candidate = CatalogLoadCandidate {
            publication,
            index: index as u16,
            track,
        };
        let Ok(prepared) = block_on(Box::pin(crate::media_load::preflight(
            volume, candidate, 1, &current, &published,
        ))) else {
            return;
        };
        let view = prepared
            .publication
            .as_ref()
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
        // SAFETY: `key` and `peaks` outlive the call; C copies and keeps no pointer.
        unsafe {
            super::ruzina_bridge_load_detail(
                index,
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

    /// The stick's catalog for the screen's Library and the soak DJ; USB 1's also for
    /// the C load screen, which builds without the Slint UI have.
    pub(super) fn publish(&self) {
        let Some(snapshot) = self.stage.current() else {
            return;
        };
        // The C load screen lists USB 1's titles. With the Slint UI it is never shown,
        // and the controller browses the Slint Library.
        let titles = if self.source == 0 && !cfg!(feature = "idf-slint-ui") {
            self.tracks
        } else {
            0
        };
        for (index, track) in (0..titles).filter_map(|i| snapshot.get(i).map(|t| (i, t))) {
            let (artist, title) = (track.artist.as_str(), track.title.as_str());
            // SAFETY: both slices outlive the call; C copies and keeps no pointer.
            unsafe {
                super::ruzina_bridge_load_title(
                    index as u32,
                    artist.as_ptr(),
                    artist.len() as u32,
                    title.as_ptr(),
                    title.len() as u32,
                )
            };
        }
        #[cfg(feature = "idf-slint-ui")]
        {
            crate::deck_view::publish_library(
                self.source,
                (0..self.tracks)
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
            // A catalog with no playlists takes the last stick's tree down: its rows would
            // name tracks of the old catalog.
            let shelf = self
                .stage
                .playlists()
                .filter(|index| index.publication() == self.publication && !index.is_empty())
                .map(crate::deck_view::Shelf::from_index);
            crate::deck_view::publish_shelf(self.source, shelf);
        }
        #[cfg(feature = "soak-autoplay")]
        crate::soak_autoplay::publish_catalog(self.source, self.tracks as u32);
    }

    fn files<'a>(
        &'a mut self,
        current: &'a impl Fn() -> bool,
    ) -> VolumeFiles<'a, Device, impl Fn() -> bool> {
        VolumeFiles {
            volume: &mut self.volume,
            current,
        }
    }
}

#[cfg(feature = "idf-slint-ui")]
pub(super) async fn yield_cover() {
    GiveBack(false).await;
}

#[cfg(feature = "idf-slint-ui")]
type CoverFiles = alloc::vec::Vec<alloc::vec::Vec<u8>>;

#[cfg(feature = "idf-slint-ui")]
struct CoverRead {
    source: usize,
    binding: Binding,
    deck: usize,
    serial: u32,
    started: u64,
    future: Pin<Box<dyn Future<Output = Option<CoverFiles>>>>,
}

#[cfg(feature = "idf-slint-ui")]
impl CoverRead {
    fn cancel(&self) -> bool {
        let returned = with_state(self.source, |slot| {
            slot.as_mut()
                .map_or(Ok(None), |s| s.queue.cancel_cover(self.binding))
        });
        returned.is_ok()
    }

    fn poll(&mut self) -> Poll<Option<CoverFiles>> {
        // SAFETY: the same permanent client task and notifier as catalog imports.
        let waker = unsafe { Waker::from_raw(raw_waker()) };
        slice(Some(now_us() as u32));
        let result = self.future.as_mut().poll(&mut Context::from_waker(&waker));
        slice(None);
        result
    }
}

/// Reserve a quarter second at the actual sample rate and pitch of each
/// playing deck. A paused or empty deck cannot starve the artwork.
#[cfg(feature = "idf-slint-ui")]
fn cover_budget(playing: [bool; 2], supply: [u64; 2]) -> bool {
    (0..2).all(|i| !playing[i] || supply[i] >= 250_000)
}

/// One outstanding JPEG across both decks. The artwork cache is independent
/// of the decoder cache and is released on completion or cancellation.
#[cfg(feature = "idf-slint-ui")]
#[derive(Default)]
struct Covers {
    waiting: [Option<(LoadRequest, u32)>; DECKS],
    active: Option<CoverRead>,
}

#[cfg(feature = "idf-slint-ui")]
impl Covers {
    fn turn(
        &mut self,
        sticks: &mut [Stick; 2],
        loading: &[Option<Loading>; DECKS],
        pending: &[Option<LoadResult>; DECKS],
        order: [usize; 2],
        report: &impl Fn(u32, u32),
    ) {
        if let Some(job) = &self.active {
            if loading[job.deck].is_some()
                || !crate::deck_view::track_current(job.deck, job.serial)
                || !Port(job.source).is_current(job.binding)
            {
                if job.cancel() {
                    self.active = None;
                }
                // A worker still copying a cancelled transfer keeps its buffer
                // until the next turn. Never resume that cursor or wait for it.
                return;
            }
        } else if self.waiting.iter().all(Option::is_none) {
            return;
        }
        let pitch = crate::media_signal::pitch();
        let supply = core::array::from_fn(|i| RINGS[i].supply_us(pitch[i]));
        if !cover_budget(crate::media_signal::playing(), supply) {
            return;
        }
        if self.active.is_none() {
            for deck in order {
                if pending[deck].is_none()
                    && let Some((request, serial)) = self.waiting[deck].take()
                    && crate::deck_view::track_current(deck, serial)
                    && let Some(ready) = sticks[request.source].ready()
                    && ready.binding.lease == request.lease
                {
                    self.active = ready.cover(deck, request.index, serial);
                    if self.active.is_some() {
                        break;
                    }
                }
            }
        }
        if let Some(job) = &mut self.active
            && let Poll::Ready(files) = job.poll()
        {
            report(COVER_US, took((job.source as u32) << 24, job.started));
            if let Some(files) = files {
                super::cover::request(job.deck, job.serial, files);
            }
            self.active = None;
        }
    }
}

type Import = Pin<Box<dyn Future<Output = Result<Box<Ready>, u32>>>>;

/// The stick's mount and catalog, owning its client (the volume keeps it).
fn import(source: usize, binding: Binding) -> Import {
    Box::pin(async move {
        let current = live(source, binding);
        let client = filesystem_device(ReadClient::new(Port(source), binding))
            .map(Sliced)
            .ok_or(2u32 << 8 | 2)?;
        let mut volume = crate::stick_volume::mount_owned(client, binding.lease, &current)
            .await
            .map_err(|error| 1u32 << 8 | error as u32)?;
        let identity = crate::media_load::volume_identity(&volume);
        let (Ok(mut names), Ok(mut stage)) = (PdbNameStage::try_new(), VecCatalogStage::try_new())
        else {
            return Err(2u32 << 8);
        };
        stage.prepare_generation(binding.lease);
        // Boxed: its owned read buffers stay in the PSRAM heap.
        let probe = Box::pin(crate::media_load::import_catalog(
            &mut volume,
            identity,
            &current,
            &mut names,
            &mut stage,
        ))
        .await
        .map_err(|_| 3u32 << 8)?;
        drop(names);
        let (publication, tracks) = {
            let snapshot = stage.current().ok_or(3u32 << 8)?;
            (
                CatalogPublicationId {
                    lease: snapshot.lease(),
                    revision: snapshot.revision(),
                },
                snapshot.len(),
            )
        };
        Ok(Box::new(Ready {
            source,
            binding,
            volume,
            stage,
            publication,
            tracks,
            playlists: probe.playlists.map(|playlists| playlists.nodes),
        }))
    })
}

#[derive(Default)]
enum Media {
    /// No stick.
    #[default]
    Idle,
    Importing(Import),
    Ready(Box<Ready>),
    /// The mount or import failed: nothing more until the stick changes.
    Failed,
}

/// What a stick's turn changed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Change {
    /// The stick the decks could read went: forget the files they had on it.
    pub(super) gone: bool,
    /// A catalog came in: the decks may read the stick.
    pub(super) ready: bool,
}

/// One stick, as the client task follows it.
pub(super) struct Stick {
    source: usize,
    binding: Option<Binding>,
    media: Media,
    poll_max_us: u32,
    started_us: u64,
}

impl Stick {
    pub(super) fn new(source: usize) -> Self {
        Self {
            source,
            binding: None,
            media: Media::Idle,
            poll_max_us: 0,
            started_us: 0,
        }
    }

    pub(super) fn ready(&mut self) -> Option<&mut Ready> {
        match &mut self.media {
            Media::Ready(ready) => Some(ready),
            _ => None,
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        matches!(self.media, Media::Ready(_))
    }

    /// One decode turn's share: follows the stick (a new one starts its import, one gone
    /// drops what it had) and polls its import once.
    pub(super) fn turn(&mut self, report: &impl Fn(u32, u32)) -> Change {
        let source = self.source;
        let tag = (source as u32) << 24;
        let mut change = Change::default();
        let binding = with_state(source, |state| state.as_ref().map(|s| s.binding))
            .filter(|&binding| Port(source).is_current(binding));
        if binding != self.binding {
            if self.binding.is_some() {
                report(GONE, tag);
                change.gone = self.is_ready();
            }
            self.binding = binding;
            self.media = binding.map_or(Media::Idle, |binding| {
                Media::Importing(import(source, binding))
            });
            self.poll_max_us = 0;
            self.started_us = now_us();
        }
        let Media::Importing(future) = &mut self.media else {
            return change;
        };
        // SAFETY: the static vtable only notifies the client task this runs on.
        let waker = unsafe { Waker::from_raw(raw_waker()) };
        let start = now_us();
        slice(Some(start as u32));
        let polled = future.as_mut().poll(&mut Context::from_waker(&waker));
        slice(None);
        let end = now_us();
        self.poll_max_us = self
            .poll_max_us
            .max(end.saturating_sub(start).min(0xff_ffff) as u32);
        let Poll::Ready(result) = polled else {
            return change;
        };
        report(POLL_MAX_US, tag | self.poll_max_us);
        report(
            TOOK_MS,
            tag | (end.saturating_sub(self.started_us) / 1000).min(0xff_ffff) as u32,
        );
        self.media = match result {
            Ok(ready) => {
                report(CATALOG, tag | (ready.tracks as u32).min(0xff_ffff));
                change.ready = true;
                Media::Ready(ready)
            }
            Err(code) => {
                let state = match code >> 8 {
                    1 if code & 255 != crate::stick_volume::Error::Read as u32 => {
                        StickState::Unsupported
                    }
                    3 => StickState::CatalogError,
                    _ => StickState::ReadError,
                };
                if let Some(binding) = self.binding {
                    publish_state(source, binding, state);
                }
                report(FAILED, tag | code);
                Media::Failed
            }
        };
        change
    }
}

/// Hot Cue journal sectors the client task looks at for a spare to erase in one turn,
/// each about 1 ms of flash reads (the boot's look over all 256 took 270 ms).
const SPARE_SECTORS_PER_TURN: u32 = 4;

/// When the Hot Cue journal is opened again after a fault: a few times, each wait twice
/// the last, and only while no deck plays, as its first use reads flash. A fault that
/// stays leaves the banks in RAM, where a reload in this session still finds them.
#[derive(Debug, Default)]
struct JournalRetry {
    /// Openings since the journal last saved a bank.
    tries: u32,
    /// When the next opening may come, by the client task's clock.
    due_us: u64,
}

impl JournalRetry {
    const TRIES: u32 = 5;
    const FIRST_WAIT_US: u64 = 30_000_000;

    /// The journal failed at `now`.
    fn failed(&mut self, now: u64) {
        self.due_us = now.saturating_add(Self::FIRST_WAIT_US << self.tries.min(Self::TRIES));
    }

    /// The journal saved a bank: a later fault gets every opening again.
    fn worked(&mut self) {
        self.tries = 0;
    }

    /// Whether to open the journal again now.
    fn reopen(&mut self, now: u64, playing: bool) -> bool {
        if playing || self.tries >= Self::TRIES || now < self.due_us {
            return false;
        }
        self.tries += 1;
        true
    }
}

/// What a Hot Cue journal error says about the journal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum JournalFault {
    /// The flash failed, or an offset fell outside the partition: the journal closes and
    /// opens again later ([`JournalRetry`]).
    Flash,
    /// Only this track's record: its bucket is full or unreadable, or another track
    /// holds its key. Opening the journal again would change nothing, and every other
    /// bucket still works, so it stays open.
    Record,
}

fn journal_fault<E>(
    error: &ruzina_hot_cues::RecordBackedHotCueStoreError<
        ruzina_hot_cues::journal::HotCueJournalError<E>,
    >,
) -> JournalFault {
    use ruzina_hot_cues::RecordBackedHotCueStoreError::{Backend, Record};
    use ruzina_hot_cues::journal::HotCueJournalError::{BucketFull, Corrupt, Flash, OutOfBounds};
    match error {
        Backend(Flash(_) | OutOfBounds) => JournalFault::Flash,
        Backend(BucketFull | Corrupt) | Record(_) => JournalFault::Record,
    }
}

/// Saves one bank: what became of it, and how long the journal took.
fn save_cues<B>(
    store: &mut ruzina_hot_cues::RecordBackedHotCueStore<B>,
    bank: &crate::deck_transport::CueSave,
    clock: impl Fn() -> u64,
) -> (crate::deck_transport::SaveOutcome, u64)
where
    B: ruzina_hot_cues::HotCueRecordBackend<
            Error = ruzina_hot_cues::journal::HotCueJournalError<()>,
        >,
{
    use crate::deck_transport::{CueSave, SaveOutcome};
    use ruzina_hot_cues::HotCueStore;
    use ruzina_hot_cues::memory::MemoryCueStore;
    let start = clock();
    let result = match bank {
        CueSave::Hot(bank) => store.save(bank),
        CueSave::Memory(bank) => store.save_memory(bank),
        CueSave::MemoryReset(id) => store.clear_memory(*id),
    };
    let took = clock().saturating_sub(start);
    let outcome = match result.as_ref().map_err(journal_fault) {
        Ok(()) => SaveOutcome::Saved,
        Err(JournalFault::Record) => SaveOutcome::Refused,
        Err(JournalFault::Flash) => SaveOutcome::Failed,
    };
    (outcome, took)
}

/// A record read from the journal: `None` too when only its bucket or key is at fault
/// (`unreadable` then set), `Err` when the flash failed.
fn readable<T, E>(
    read: Result<
        Option<T>,
        ruzina_hot_cues::RecordBackedHotCueStoreError<
            ruzina_hot_cues::journal::HotCueJournalError<E>,
        >,
    >,
    unreadable: &mut bool,
) -> Result<Option<T>, ()> {
    match read {
        Ok(record) => Ok(record),
        Err(error) if journal_fault(&error) == JournalFault::Record => {
            *unreadable = true;
            Ok(None)
        }
        Err(_) => Err(()),
    }
}

/// A track's persisted cues, as a load reads them.
#[derive(Debug, Eq, PartialEq)]
struct PersistedCues {
    cues: Option<HotCueBank>,
    memory: Option<ruzina_hot_cues::memory::MemoryCueBank>,
    /// The kinds the flash failed on (`deck_transport::UNREAD_HOT`, `UNREAD_MEMORY`):
    /// unknown, which is not none.
    unread: u8,
    /// A record that could not be read for its bucket or key: none, and flash will
    /// refuse a save of it too.
    unreadable: bool,
}

/// A track's Hot Cues and its own memory cues, read apart: one that cannot be read does
/// not cost the other.
fn load_cues<B>(
    store: &mut ruzina_hot_cues::RecordBackedHotCueStore<B>,
    id: ruzina_core::MediaTrackId,
) -> PersistedCues
where
    B: ruzina_hot_cues::HotCueRecordBackend<
            Error = ruzina_hot_cues::journal::HotCueJournalError<()>,
        >,
{
    use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
    use ruzina_hot_cues::HotCueStore;
    use ruzina_hot_cues::memory::MemoryCueStore;
    let mut unreadable = false;
    let cues = readable(store.load(id), &mut unreadable);
    let memory = readable(store.load_memory(id), &mut unreadable);
    let unread = if cues.is_err() { UNREAD_HOT } else { 0 }
        | if memory.is_err() { UNREAD_MEMORY } else { 0 };
    PersistedCues {
        cues: cues.unwrap_or(None),
        memory: memory.unwrap_or(None),
        unread,
        unreadable,
    }
}

/// A finished load the engine has not taken yet, and the screen's view of it.
struct Loading {
    request: LoadRequest,
    cues: Option<HotCueBank>,
    view: LoadedTrack,
}

/// The slowest eleven turn gaps suffice for the nearest-rank p99 in a window
/// of 1023 (first window) or 1024 turns. Avoid sorting or allocating on the client.
#[cfg(feature = "uac-profile")]
#[derive(Default)]
struct Gaps([u32; 11]);

#[cfg(feature = "uac-profile")]
impl Gaps {
    fn record(&mut self, us: u64) {
        let us = us.min(u64::from(u32::MAX)) as u32;
        if us > self.0[0] {
            self.0[0] = us;
            for i in 1..self.0.len() {
                if self.0[i - 1] <= self.0[i] {
                    break;
                }
                self.0.swap(i - 1, i);
            }
        }
    }

    fn take_p99(&mut self) -> u32 {
        core::mem::take(self).0[0]
    }
}

/// The client task's run: never returns, but for an allocation failure (-7).
pub(super) fn run() -> i32 {
    use crate::deck_resources::{GATE, prepare, prepare_again};
    // SAFETY: diagnostic telemetry passes three u32 POD values only.
    let report = |event, value| unsafe { super::ruzina_bridge_load_report(1, event, value) };
    // The rings and producers, once for the life of the task: a stick pulled out keeps them.
    report(14, 0);
    let rings = &RINGS;
    let Some(producers) =
        prepare(&GATE, rings, || true).or_else(|| prepare_again(&GATE, rings, || true))
    else {
        report(load_event::FAILED, 2 << 8 | 1);
        return -7;
    };
    report(15, 1);
    let mut producers: [Producer<File>; 2] = producers;
    let mut sticks = [Stick::new(0), Stick::new(1)];
    // The stick each deck's producer reads, while it has a file there.
    let mut deck_stick: [Option<usize>; 2] = [None; 2];
    let mut loading: [Option<Loading>; 2] = [None, None];
    let mut pending_results: [Option<LoadResult>; 2] = [None; 2];
    let mut pending_seeks: [Option<SeekResult>; 2] = [None; 2];
    let mut sources: [Option<LoadRequest>; 2] = [None; 2];
    let mut active_seeks = [None; 2];
    // Each deck's track whose cover is still to be read, with its serial (`deck_view`).
    #[cfg(feature = "idf-slint-ui")]
    let mut covers = Covers::default();
    let mut hot_cues = Some(hot_cue_flash::store());
    let mut journal_retry = JournalRetry::default();
    crate::deck_transport::HOT_CUE_STORE_UP.store(true, Ordering::Release);
    // USB audio fills as last seen, and when they last moved; whether spare journal
    // sectors may still hold data.
    let (mut audio_fills, mut audio_seen_us, mut spares_left) = (u32::MAX, 0u64, true);
    let mut deck_two_first = false;
    let mut detail_deferred = false;
    let mut last_turn_us = 0u64;
    let mut maximum_gap_us = 0u64;
    #[cfg(feature = "uac-profile")]
    let mut gaps = Gaps::default();
    #[cfg(feature = "uac-profile")]
    let mut load_started = [None; DECKS];
    let mut turns = 0u32;
    #[cfg(feature = "producer-profile")]
    let mut last_profile_publish = 0u64;
    #[cfg(feature = "producer-profile")]
    let (mut owner_profile, mut owner_end) = (crate::producer_profile::Stats::default(), 0u64);
    loop {
        let now = now_us();
        if last_turn_us != 0 {
            let gap = now.saturating_sub(last_turn_us);
            maximum_gap_us = maximum_gap_us.max(gap);
            #[cfg(feature = "uac-profile")]
            gaps.record(gap);
        }
        last_turn_us = now;
        turns = turns.wrapping_add(1);
        #[cfg(feature = "producer-profile")]
        let mut poll_wall = 0u64;

        // Playlist trees taken down are freed here, away from the engine and the screen.
        #[cfg(feature = "idf-slint-ui")]
        crate::deck_view::reclaim_shelves();
        // The sticks: one gone stops its decks; one whose catalog came in is offered.
        for (source, stick) in sticks.iter_mut().enumerate() {
            let change = stick.turn(&report);
            if change.gone {
                for deck in 0..DECKS {
                    if deck_stick[deck] != Some(source) {
                        continue;
                    }
                    producers[deck].forget();
                    deck_stick[deck] = None;
                    sources[deck] = None;
                    #[cfg(feature = "idf-slint-ui")]
                    {
                        covers.waiting[deck] = None;
                    }
                    if let Some(load) = loading[deck].take() {
                        pending_results[deck] = Some(failed_load(load.request));
                    }
                    if let Some(request) = active_seeks[deck].take() {
                        pending_seeks[deck] = Some(SeekResult {
                            request,
                            outcome: SeekOutcome::Cancelled,
                            epoch: RINGS[deck].epoch(),
                            position_ms: 0,
                        });
                    }
                    crate::deck_view::publish_track(deck, Box::new(LoadedTrack::none()));
                }
                // The screen empties its list; the Web Remote already shows the stick gone.
                #[cfg(feature = "idf-slint-ui")]
                crate::deck_view::withdraw_library(source);
                #[cfg(feature = "soak-autoplay")]
                crate::soak_autoplay::publish_catalog(source, 0);
            }
            if change.ready
                && let Some(ready) = stick.ready()
            {
                if source == 0 {
                    report(load_event::CATALOG, ready.tracks as u32);
                    if let Some(nodes) = ready.playlists {
                        report(load_event::PLAYLISTS, nodes);
                    }
                }
                let start = now_us();
                ready.publish();
                report(PUBLISH_US, took((source as u32) << 24, start));
                ready.go_live();
            }
        }

        let playing = crate::media_signal::playing();
        // The C display's selected track, from USB 1's catalog.
        if playing.into_iter().any(|p| p) && LOAD_DETAIL_OWED.load(Ordering::Acquire) {
            if !detail_deferred {
                report(12, 0);
                detail_deferred = true;
            }
        } else if LOAD_DETAIL_OWED.swap(false, Ordering::Acquire) {
            detail_deferred = false;
            let selected = LOAD_SELECTED.load(Ordering::Relaxed);
            if let Some(ready) = sticks[0].ready()
                && (selected as usize) < ready.tracks
            {
                ready.detail(selected);
            }
        }
        // A journal that failed opens again, while no deck plays. The engine then offers
        // the banks it kept.
        if hot_cues.is_none() && journal_retry.reopen(now, playing.into_iter().any(|p| p)) {
            hot_cues = Some(hot_cue_flash::store());
            spares_left = true;
            crate::deck_transport::HOT_CUE_STORE_UP.store(true, Ordering::Release);
            report(load_event::HOT_CUES_REOPENED, journal_retry.tries);
        }
        // Flash stalls everything running from it, the USB audio task included,
        // so a bank waits until no deck plays.
        if !playing.into_iter().any(|p| p)
            && let Some(bank) = crate::deck_transport::HOT_CUE_SAVES.take()
        {
            use crate::deck_transport::SaveOutcome;
            // Timed around the journal alone: the turn's earlier work is not the flash's.
            let outcome = match hot_cues.as_mut() {
                Some(store) => {
                    let (outcome, took) = save_cues(store, &bank, now_us);
                    if outcome == SaveOutcome::Saved {
                        report(load_event::HOT_CUES_SAVED, took as u32);
                    }
                    outcome
                }
                None => SaveOutcome::Failed,
            };
            // A rotation may have left a spare with data.
            spares_left = true;
            match outcome {
                SaveOutcome::Saved => journal_retry.worked(),
                // One bucket's trouble: the journal stays open for every other track.
                SaveOutcome::Refused => report(load_event::HOT_CUES_FAILED, 4),
                SaveOutcome::Failed if hot_cues.is_some() => {
                    hot_cues = None;
                    journal_retry.failed(now);
                    crate::deck_transport::HOT_CUE_STORE_UP.store(false, Ordering::Release);
                    report(load_event::HOT_CUES_FAILED, 2);
                }
                SaveOutcome::Failed => {}
            }
            // The engine keeps a bank flash did not take, for later.
            crate::deck_transport::hot_cue_save_done(outcome);
        }
        // Erasing a flash sector stalls everything running from flash and PSRAM for
        // tens of milliseconds, the USB audio fill included. With no audio flowing
        // (no controller yet, or it is unplugged), the journal erases spare sectors
        // ahead of time, so that later saves need no erase. It looks at a few sectors a
        // turn: looking over all of them in one turn stopped the decoders for 590 to
        // 690 ms after each boot (s270 to s274).
        {
            let fills = crate::controller_audio::FILLS.load(Ordering::Relaxed);
            if fills != audio_fills {
                audio_fills = fills;
                audio_seen_us = now;
            } else if spares_left && now.saturating_sub(audio_seen_us) >= super::AUDIO_IDLE_US {
                use ruzina_hot_cues::journal::{HotCueJournalError, SpareStep};
                let started = now_us();
                let looked = hot_cues.as_mut().map(|store| {
                    store
                        .backend_mut()
                        .erase_spare_within(SPARE_SECTORS_PER_TURN)
                });
                let took = now_us().saturating_sub(started);
                match looked {
                    Some(Ok(SpareStep::Erased(_))) => {
                        report(load_event::HOT_CUES_SPARE_ERASED, took as u32)
                    }
                    Some(Ok(SpareStep::Unfinished)) => {}
                    Some(Ok(SpareStep::Clean)) | None => spares_left = false,
                    Some(Err(HotCueJournalError::Flash(()) | HotCueJournalError::OutOfBounds)) => {
                        hot_cues = None;
                        journal_retry.failed(now);
                        crate::deck_transport::HOT_CUE_STORE_UP.store(false, Ordering::Release);
                        report(load_event::HOT_CUES_FAILED, 3);
                    }
                    Some(Err(_)) => spares_left = false,
                }
            }
        }

        // Finished loads and seeks go to the engine first: a cover read can take tens
        // of milliseconds, and the deck would wait for it. A deck handed one is not
        // polled this turn, as before.
        let mut handed = [false; DECKS];
        for deck in 0..DECKS {
            if let Some(result) = pending_results[deck].take() {
                let delivered = crate::deck_transport::LOAD_RESULTS[deck].put(result);
                #[cfg(feature = "uac-profile")]
                if delivered.is_ok()
                    && let Some(start) = load_started[deck].take()
                {
                    report(71, took((deck as u32) << 24, start));
                }
                if let Err(result) = delivered {
                    pending_results[deck] = Some(result);
                }
                handed[deck] = true;
            } else if let Some(result) = pending_seeks[deck].take() {
                if let Err(result) = crate::deck_transport::SEEK_RESULTS[deck].put(result) {
                    pending_seeks[deck] = Some(result);
                }
                handed[deck] = true;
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
            if handed[deck] {
                continue;
            }
            let idle = loading[deck].is_none() && active_seeks[deck].is_none();
            let request = if idle {
                crate::deck_transport::LOAD_REQUESTS[deck].take()
            } else {
                None
            };
            let producer = &mut producers[deck];
            let (worked, event) = if let Some(request) = request {
                // A PLAY or a touch that took the deck while the load waited here leaves
                // it nothing to do: its cues and view are not read for a load that is gone.
                if !crate::deck_transport::GATES[deck].is_reserved(request.permit) {
                    continue;
                }
                #[cfg(feature = "uac-profile")]
                {
                    load_started[deck] = Some(now_us());
                }
                // The stick the track is on, and the other one.
                let [usb_1, usb_2] = &mut sticks;
                let (target, other) = match request.source {
                    0 => (usb_1, usb_2),
                    1 => (usb_2, usb_1),
                    _ => {
                        pending_results[deck] = Some(failed_load(request));
                        continue;
                    }
                };
                let Some(ready) = target
                    .ready()
                    .filter(|ready| ready.binding.lease == request.lease)
                else {
                    pending_results[deck] = Some(failed_load(request));
                    continue;
                };
                #[cfg(feature = "idf-deck-mix")]
                super::decoder_gap::wait(&RINGS[deck]);
                // Its cues and screen view, read before the deck opens its file.
                let (cues, view) = ready.prepare(request.index, &report);
                let path = ready.path(request.index);
                let (lease, current) = (ready.binding.lease, live(request.source, ready.binding));
                // The deck's track plays on until the load takes its place (a PLAY or a
                // touch may have cancelled it meanwhile).
                if crate::deck_transport::claim_load(deck, request, lease).is_err() {
                    #[cfg(feature = "uac-profile")]
                    {
                        load_started[deck] = None;
                    }
                    (false, None)
                } else {
                    #[cfg(feature = "idf-slint-ui")]
                    {
                        covers.waiting[deck] = None;
                    }
                    // A track on the other stick closes there, on its own volume.
                    if deck_stick[deck] == Some(other.source) {
                        match other.ready() {
                            Some(old) => {
                                let current = live(old.source, old.binding);
                                producer.release(&mut old.files(&current));
                            }
                            None => producer.forget(),
                        }
                        sources[deck] = None;
                    }
                    deck_stick[deck] = Some(request.source);
                    loading[deck] = Some(Loading {
                        request,
                        cues,
                        view,
                    });
                    (
                        true,
                        producer.begin_load(
                            &mut ready.files(&current),
                            &RINGS[deck],
                            request.index,
                            path.as_ref().map(AsRef::as_ref),
                        ),
                    )
                }
            } else {
                let Some(ready) = deck_stick[deck].and_then(|source| sticks[source].ready()) else {
                    continue;
                };
                let source = ready.source;
                #[cfg(feature = "idf-deck-mix")]
                super::decoder_gap::wait(&RINGS[deck]);
                let current = live(source, ready.binding);
                let Ready { volume, stage, .. } = ready;
                let mut files = VolumeFiles {
                    volume,
                    current: &current,
                };
                #[cfg(feature = "producer-profile")]
                let (poll_start, poll_head) = (now_us(), RINGS[deck].profile_head());
                // A CUE command reopens the deck's track by its path.
                let path = |index: u32| {
                    stage
                        .current()
                        .and_then(|snapshot| snapshot.get(index as usize))
                        .map(|track| CatalogPath(track.audio_path))
                };
                let polled = if idle
                    && let Some(request) = crate::deck_transport::SEEK_REQUESTS[deck].take()
                {
                    if sources[deck] != Some(request.source) {
                        pending_seeks[deck] = Some(SeekResult {
                            request,
                            outcome: SeekOutcome::Cancelled,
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
                };
                #[cfg(feature = "producer-profile")]
                {
                    let poll_end = now_us();
                    producer.profile_poll(&RINGS[deck], poll_start, poll_end, polled.0, poll_head);
                    poll_wall = poll_wall.saturating_add(poll_end.saturating_sub(poll_start));
                }
                polled
            };
            if let Some(Event::Ready { .. } | Event::Failed { .. }) = event
                && let Some(load) = loading[deck].take()
            {
                let ready = matches!(event, Some(Event::Ready { .. }));
                let request = load.request;
                sources[deck] = ready.then_some(request);
                if !ready {
                    deck_stick[deck] = None;
                }
                let (track_id, bpm_x100) = sticks[request.source]
                    .ready()
                    .and_then(|stick| stick.track(request.index))
                    .unwrap_or(([0; 16], 0));
                let id = ruzina_core::MediaTrackId(track_id);
                use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
                // With the journal down, what flash holds is unknown: the engine then
                // keeps the track's edits off flash, which still holds the older ones.
                let unknown = PersistedCues {
                    cues: None,
                    memory: None,
                    unread: UNREAD_HOT | UNREAD_MEMORY,
                    unreadable: false,
                };
                let persisted = if ready {
                    // The track's Hot Cues and its own memory cues, one journal read each.
                    match hot_cues.as_mut().map(|store| load_cues(store, id)) {
                        Some(persisted) => {
                            if persisted.unreadable {
                                report(load_event::HOT_CUES_FAILED, 5);
                            }
                            if persisted.unread != 0 {
                                hot_cues = None;
                                journal_retry.failed(now);
                                crate::deck_transport::HOT_CUE_STORE_UP
                                    .store(false, Ordering::Release);
                                report(load_event::HOT_CUES_FAILED, 1);
                            }
                            persisted
                        }
                        None => unknown,
                    }
                } else {
                    PersistedCues {
                        unread: 0,
                        ..unknown
                    }
                };
                let source_cues = load.cues.unwrap_or(HotCueBank::empty(id));
                let serial = crate::deck_view::publish_track(
                    deck,
                    Box::new(if ready {
                        load.view
                    } else {
                        LoadedTrack::none()
                    }),
                );
                pending_results[deck] = Some(LoadResult {
                    request,
                    ready,
                    track_id,
                    bpm_x100,
                    source_cues,
                    persisted_cues: persisted.cues,
                    persisted_memory: persisted.memory,
                    unread: persisted.unread,
                    serial,
                });
                #[cfg(feature = "idf-slint-ui")]
                {
                    covers.waiting[deck] = ready.then_some((request, serial));
                }
                #[cfg(not(feature = "idf-slint-ui"))]
                let _ = serial;
            }
            if let Some(Event::Seeked { ok, .. }) = event
                && let Some(request) = active_seeks[deck].take()
            {
                pending_seeks[deck] = Some(crate::deck_transport::seek_result(deck, request, ok));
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
        #[cfg(feature = "idf-slint-ui")]
        covers.turn(&mut sticks, &loading, &pending_results, order, &report);
        deck_two_first = !deck_two_first;
        #[cfg(feature = "producer-profile")]
        if now.saturating_sub(last_profile_publish) >= 1_000_000 {
            let published_at = now_us();
            for (deck, producer) in producers.iter().enumerate() {
                producer.profile_publish(
                    deck,
                    &RINGS[deck],
                    published_at,
                    playing[deck],
                    crate::media_signal::pitch()[deck],
                );
            }
            let mut owner_words = owner_profile.words();
            owner_words[2] = owner_end as u32;
            owner_words[3] = (owner_end >> 32) as u32;
            crate::producer_profile::publish(2, owner_words);
            last_profile_publish = now;
        }
        if turns.is_multiple_of(1024) {
            // The longest stop of these 1,024 turns: one at boot does not hide the rest.
            report(13, maximum_gap_us.min(u64::from(u32::MAX)) as u32);
            #[cfg(feature = "uac-profile")]
            report(70, gaps.take_p99());
            maximum_gap_us = 0;
        }
        if !busy {
            // SAFETY: dedicated task only; one tick while the rings are full or no
            // stick is in.
            unsafe { super::ruzina_bridge_fixture_yield() };
        }
        #[cfg(feature = "producer-profile")]
        {
            owner_end = now_us();
            owner_profile.owner_turn(now, owner_end, poll_wall);
        }
    }
}

/// The engine's answer to a load that did not start: the deck stays empty.
fn failed_load(request: LoadRequest) -> LoadResult {
    LoadResult {
        request,
        ready: false,
        track_id: [0; 16],
        bpm_x100: 0,
        source_cues: HotCueBank::empty(ruzina_core::MediaTrackId([0; 16])),
        persisted_cues: None,
        persisted_memory: None,
        unread: 0,
        serial: 0,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The journal's partition in RAM, as NOR flash behaves; `broken` fails every read,
    /// and reads past `reads_left` fail too.
    struct Flash {
        bytes: std::vec::Vec<u8>,
        broken: bool,
        reads_left: u32,
        reads: u32,
    }

    impl ruzina_hot_cues::journal::HotCueJournalFlash for Flash {
        type Error = ();

        fn read(&mut self, offset: u32, output: &mut [u8]) -> Result<(), ()> {
            self.reads += 1;
            if self.broken || self.reads > self.reads_left {
                return Err(());
            }
            let start = offset as usize;
            output.copy_from_slice(&self.bytes[start..start + output.len()]);
            Ok(())
        }

        fn write_nor(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
            let start = offset as usize;
            for (old, new) in self.bytes[start..start + data.len()].iter_mut().zip(data) {
                *old &= *new;
            }
            Ok(())
        }

        fn erase_sector(&mut self, offset: u32) -> Result<(), ()> {
            let start = offset as usize;
            self.bytes[start..start + 4096].fill(0xff);
            Ok(())
        }
    }

    type TestStore = ruzina_hot_cues::RecordBackedHotCueStore<
        ruzina_hot_cues::journal::HotCueJournalBackend<Flash>,
    >;

    fn journal() -> TestStore {
        let size = ruzina_hot_cues::journal::HOT_CUE_JOURNAL_PARTITION_SIZE as usize;
        ruzina_hot_cues::RecordBackedHotCueStore::new(
            ruzina_hot_cues::journal::HotCueJournalBackend::new(Flash {
                bytes: std::vec![0xff; size],
                broken: false,
                reads_left: u32::MAX,
                reads: 0,
            }),
        )
    }

    /// Replay the engine's actual writes and recover from the flash bytes alone.
    pub(crate) fn check_journal_reopen(writes: &[crate::deck_transport::CueSave]) {
        use crate::deck_transport::{CueSave, SaveOutcome};
        use ruzina_hot_cues::HotCueStore;
        use ruzina_hot_cues::journal::HotCueJournalBackend;
        use ruzina_hot_cues::memory::MemoryCueStore;
        let mut store = journal();
        for write in writes {
            assert_eq!(save_cues(&mut store, write, || 0).0, SaveOutcome::Saved);
            let flash = store.into_backend().into_flash();
            store = ruzina_hot_cues::RecordBackedHotCueStore::new(HotCueJournalBackend::new(flash));
            match write {
                CueSave::Hot(bank) => assert_eq!(store.load(bank.track_id()), Ok(Some(*bank))),
                CueSave::Memory(bank) => {
                    assert_eq!(store.load_memory(bank.track_id()), Ok(Some(*bank)))
                }
                CueSave::MemoryReset(id) => assert_eq!(store.load_memory(*id), Ok(None)),
            }
        }
    }

    /// Track `n`'s Hot Cues: its key differs from every other `n`'s.
    fn cues(n: u32) -> crate::deck_transport::CueSave {
        let mut id = [0x55; 16];
        id[..4].copy_from_slice(&n.to_le_bytes());
        let mut bank = HotCueBank::empty(ruzina_core::MediaTrackId(id));
        assert!(bank.set_single(0, 1_000 + n));
        crate::deck_transport::CueSave::Hot(bank)
    }

    #[test]
    fn a_full_bucket_refuses_its_bank_and_the_journal_keeps_saving_the_others() {
        use crate::deck_transport::SaveOutcome;
        use ruzina_hot_cues::HotCueStore;
        let mut store = journal();
        let clock = || 0;
        // Tracks until one lands in a bucket that holds 24 others already.
        let full = (0..4_000)
            .find(|&n| save_cues(&mut store, &cues(n), clock).0 != SaveOutcome::Saved)
            .expect("some bucket fills");
        assert_eq!(
            save_cues(&mut store, &cues(full), clock).0,
            SaveOutcome::Refused,
            "a full bucket, not a flash fault"
        );
        // The next tracks in other buckets go on, and read back.
        let next = (full + 1..full + 100)
            .find(|&n| save_cues(&mut store, &cues(n), clock).0 == SaveOutcome::Saved)
            .expect("another bucket has room");
        let crate::deck_transport::CueSave::Hot(bank) = cues(next) else {
            unreachable!()
        };
        assert_eq!(store.load(bank.track_id()), Ok(Some(bank)));
        // A flash that fails is a fault, which closes the journal.
        store.backend_mut().flash_mut().broken = true;
        assert_eq!(
            save_cues(&mut store, &cues(full + 200), clock).0,
            SaveOutcome::Failed
        );
    }

    #[test]
    fn a_tracks_hot_cues_and_memory_cues_are_read_apart() {
        use ruzina_hot_cues::HotCueStore;
        use ruzina_hot_cues::memory::{MemoryCue, MemoryCueBank, MemoryCueStore};
        let mut store = journal();
        let a = ruzina_core::MediaTrackId([1; 16]);
        let mut memory = MemoryCueBank::empty(a);
        assert_eq!(
            memory.put(MemoryCue {
                start_ms: 2_000,
                end_ms: None
            }),
            Ok(())
        );
        assert_eq!(store.save_memory(&memory), Ok(()));
        // Another track whose id starts as `a`'s holds the Hot Cue key `a` would have.
        let mut b = [1; 16];
        b[15] = 2;
        let mut hot = HotCueBank::empty(ruzina_core::MediaTrackId(b));
        assert!(hot.set_single(0, 500));
        assert_eq!(store.save(&hot), Ok(()));
        // `a`'s Hot Cues cannot be read, and its memory cues still come; the other way
        // round for `b`.
        let read = |cues, memory, unread, unreadable| PersistedCues {
            cues,
            memory,
            unread,
            unreadable,
        };
        assert_eq!(load_cues(&mut store, a), read(None, Some(memory), 0, true));
        assert_eq!(
            load_cues(&mut store, ruzina_core::MediaTrackId(b)),
            read(Some(hot), None, 0, true)
        );
        // A broken flash leaves both unknown, which is not none.
        store.backend_mut().flash_mut().broken = true;
        use crate::deck_transport::{UNREAD_HOT, UNREAD_MEMORY};
        assert_eq!(
            load_cues(&mut store, a),
            read(None, None, UNREAD_HOT | UNREAD_MEMORY, false)
        );
    }

    #[test]
    fn a_flash_fault_on_the_second_read_keeps_the_first() {
        use crate::deck_transport::UNREAD_MEMORY;
        use ruzina_hot_cues::HotCueStore;
        let mut store = journal();
        let id = ruzina_core::MediaTrackId([7; 16]);
        let mut hot = HotCueBank::empty(id);
        assert!(hot.set_single(1, 750));
        assert_eq!(store.save(&hot), Ok(()));
        // As many reads as the Hot Cues take, and the memory cues' read fails.
        let flash = store.backend_mut().flash_mut();
        flash.reads = 0;
        assert_eq!(store.load(id), Ok(Some(hot)));
        let flash = store.backend_mut().flash_mut();
        flash.reads_left = flash.reads;
        flash.reads = 0;
        assert_eq!(
            load_cues(&mut store, id),
            PersistedCues {
                cues: Some(hot),
                memory: None,
                unread: UNREAD_MEMORY,
                unreadable: false,
            }
        );
    }

    #[test]
    fn a_failed_journal_opens_again_a_few_times_further_apart_while_no_deck_plays() {
        const S: u64 = 1_000_000;
        let mut retry = JournalRetry::default();
        retry.failed(100 * S);
        assert!(!retry.reopen(129 * S, false), "30 s after the fault");
        assert!(!retry.reopen(130 * S, true), "a deck plays");
        assert!(retry.reopen(130 * S, false));
        // Each fault after an opening waits twice as long: 60, 120, 240, 480 s.
        let mut at = 130 * S;
        for wait in [60, 120, 240, 480] {
            retry.failed(at);
            assert!(!retry.reopen(at + (wait - 1) * S, false), "{wait} s");
            at += wait * S;
            assert!(retry.reopen(at, false), "{wait} s");
        }
        // Five openings and the fault stays: no more.
        retry.failed(at);
        assert!(!retry.reopen(at + 10_000 * S, false));
        // A bank saved since gives a later fault every opening again.
        retry.worked();
        retry.failed(at);
        assert!(retry.reopen(at + 30 * S, false));
    }

    #[cfg(feature = "idf-slint-ui")]
    #[test]
    fn artwork_waits_for_each_playing_deck_to_have_headroom() {
        assert!(cover_budget([false, false], [0, 0]));
        assert!(cover_budget([true, false], [250_000, 0]));
        assert!(!cover_budget([true, true], [249_999, 500_000]));
        assert!(!cover_budget([true, true], [500_000, 249_999]));
    }

    #[cfg(feature = "uac-profile")]
    #[test]
    fn turn_gap_p99_matches_sorted_nearest_rank_and_resets() {
        let mut gaps = Gaps::default();
        for n in [1023, 1024] {
            let mut reference: std::vec::Vec<_> =
                (0..n).map(|i| ((i * 333) % 521) as u64).collect();
            for &us in &reference {
                gaps.record(us);
            }
            reference.sort_unstable();
            assert_eq!(
                u64::from(gaps.take_p99()),
                reference[(n * 99usize).div_ceil(100) - 1]
            );
            assert_eq!(gaps.take_p99(), 0);
        }
    }

    #[test]
    fn an_import_poll_gives_its_turn_back_once_after_its_slice() {
        // No import poll under way: the decks' reads never wait.
        slice(None);
        assert!(!slice_spent(1_000_000));
        // A poll that began at 1 000 us has its slice until 5 000 us, then gives the
        // turn back once.
        slice(Some(1_000));
        assert!(!slice_spent(4_999));
        assert!(slice_spent(5_000));
        assert!(!slice_spent(9_000));
        // From the clock's start, and across its 32-bit wrap.
        slice(Some(0));
        assert!(!slice_spent(0));
        assert!(slice_spent(4_000));
        slice(Some(u32::MAX - 1_000));
        assert!(!slice_spent(2_000));
        assert!(slice_spent(3_000));

        // Giving the turn back: pending once, with the task woken, then ready.
        use core::sync::atomic::AtomicUsize;
        use std::sync::Arc;
        use std::task::Wake;
        struct Count(AtomicUsize);
        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let woken = Arc::new(Count(AtomicUsize::new(0)));
        let waker = Waker::from(woken.clone());
        let mut back = core::pin::pin!(GiveBack(false));
        let mut cx = Context::from_waker(&waker);
        assert_eq!(back.as_mut().poll(&mut cx), Poll::Pending);
        assert_eq!(woken.0.load(Ordering::Relaxed), 1);
        assert_eq!(back.as_mut().poll(&mut cx), Poll::Ready(()));
    }
}

use super::*;
use ruzina_media_fs::{AsyncFileSystem, FileHandle};
use sha2::{Digest, Sha256};

/// The fixture file: known bytes (`matches`) of a known length and SHA-256, at a path with
/// UTF-8 in it, read through the volume as the bring-up's `sd-rust-exfat` image read it.
pub(crate) const PATH: &str = "/RUZINA_TEST/Čitanje i seek 64GB.bin";
pub(crate) const SIZE: u32 = 8 * 1024 * 1024 + 513;
pub(crate) const SHA: [u8; 32] = [
    0x1c, 0xb1, 0x88, 0x15, 0x70, 0x2b, 0x14, 0xff, 0x92, 0xad, 0x02, 0xf4, 0x97, 0x6a, 0x16, 0x24,
    0x81, 0xd8, 0xd9, 0x1b, 0xeb, 0x42, 0x9b, 0xa5, 0x60, 0x7b, 0x13, 0x1d, 0x4a, 0xb2, 0x81, 0xde,
];

/// What the fixture check finds: the volume's own errors, then the file's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Check {
    Volume(Error),
    Open,
    Size,
    Read,
    Content,
    Eof,
    Seek,
    Close,
}

pub(crate) fn matches(bytes: &[u8], offset: u32) -> bool {
    bytes.iter().enumerate().all(|(i, &byte)| {
        let p = offset.wrapping_add(i as u32);
        byte == p
            .wrapping_mul(73)
            .wrapping_add((p >> 8) * 19)
            .wrapping_add((p >> 17) * 131)
            .wrapping_add(0x5a) as u8
    })
}

/// Check the lease on both sides of filesystem operations, including cache hits,
/// EOF, seek and close. Only a final current lease can publish a successful pass.
/// On cancellation, discard file/volume; an interrupted cursor is never resumed.
pub(crate) async fn verify<D: OwnedBlockDevice<Buffer = [u8; 512]>>(
    volume: &mut Volume<D>,
    is_current: &impl Fn() -> bool,
    mut yield_read: impl FnMut(),
) -> Result<(), Check> {
    current(is_current).map_err(Check::Volume)?;
    let mut file = volume.open_read(PATH).await.map_err(|_| Check::Open)?;
    current(is_current).map_err(Check::Volume)?;
    if file.len() != u64::from(SIZE) {
        return Err(Check::Size);
    }
    let mut output = [0u8; 513];
    let mut offset = 0;
    let mut sha = Sha256::new();
    while offset < SIZE {
        let wanted = usize::min(512, (SIZE - offset) as usize);
        current(is_current).map_err(Check::Volume)?;
        let got = volume
            .read(&mut file, &mut output[..wanted])
            .await
            .map_err(|_| Check::Read)?;
        current(is_current).map_err(Check::Volume)?;
        if got != wanted || !matches(&output[..got], offset) {
            return Err(Check::Content);
        }
        sha.update(&output[..got]);
        offset += got as u32;
        if offset.is_multiple_of(16384) {
            yield_read();
        }
    }
    let digest: [u8; 32] = sha.finalize().into();
    if digest != SHA {
        return Err(Check::Content);
    }
    current(is_current).map_err(Check::Volume)?;
    if volume
        .read(&mut file, &mut output)
        .await
        .map_err(|_| Check::Read)?
        != 0
    {
        return Err(Check::Eof);
    }
    current(is_current).map_err(Check::Volume)?;
    for position in [
        SIZE - 513,
        0,
        131071,
        511,
        131072,
        4095,
        512,
        SIZE - 1,
        4096,
        SIZE,
    ] {
        current(is_current).map_err(Check::Volume)?;
        volume
            .seek_absolute(&mut file, position.into())
            .await
            .map_err(|_| Check::Seek)?;
        current(is_current).map_err(Check::Volume)?;
        if file.position() != u64::from(position) {
            return Err(Check::Seek);
        }
        let wanted = usize::min(513, (SIZE - position) as usize);
        let got = volume
            .read(&mut file, &mut output[..wanted])
            .await
            .map_err(|_| Check::Read)?;
        current(is_current).map_err(Check::Volume)?;
        if got != wanted || !matches(&output[..got], position) {
            return Err(Check::Seek);
        }
    }
    volume.close_file(file).await.map_err(|_| Check::Close)?;
    current(is_current).map_err(Check::Volume)
}

use crate::media_bridge::{
    Binding, ReadClient, ReadPort, ReadQueue, ReadRequest, ReadResult, Ticket,
};
use core::future::Future;
use core::task::{Context, Poll, Waker};
use ruzina_media_block::BlockGeometry;
use ruzina_media_session::{MediaHandle, MediaSourceId};
use std::{boxed::Box, cell::RefCell, rc::Rc, vec, vec::Vec};

const CLUSTERS: u32 = SIZE.div_ceil(512) + 10;
const FAT_SECTORS: u32 = ((CLUSTERS + 2) * 4).div_ceil(512);
const HEAP: u32 = 24 + FAT_SECTORS;
const VOLUME: u32 = HEAP + CLUSTERS;
const FILE_LBA: u64 = (1 + HEAP + 2) as u64;

pub(crate) fn entries(name: &str, cluster: u32, len: u64, dir: bool) -> Vec<[u8; 32]> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut out = vec![[0u8; 32]; 2 + units.len().div_ceil(15)];
    out[0][0] = 0x85;
    out[0][1] = (out.len() - 1) as u8;
    out[0][4] = if dir { 0x10 } else { 0x20 };
    out[1][0] = 0xc0;
    out[1][1] = 3;
    out[1][3] = units.len() as u8;
    out[1][8..16].copy_from_slice(&len.to_le_bytes());
    out[1][20..24].copy_from_slice(&cluster.to_le_bytes());
    out[1][24..32].copy_from_slice(&len.to_le_bytes());
    for (index, unit) in units.into_iter().enumerate() {
        let entry = 2 + index / 15;
        out[entry][0] = 0xc1;
        let offset = 2 + (index % 15) * 2;
        out[entry][offset..offset + 2].copy_from_slice(&unit.to_le_bytes());
    }
    let mut checksum = 0u16;
    for (index, entry) in out.iter().enumerate() {
        for (offset, &byte) in entry.iter().enumerate() {
            if index == 0 && (offset == 2 || offset == 3) {
                continue;
            }
            checksum = checksum.rotate_right(1).wrapping_add(byte.into());
        }
    }
    out[0][2..4].copy_from_slice(&checksum.to_le_bytes());
    out
}

pub(crate) fn image() -> Vec<u8> {
    let (mut bytes, heap) = formatted(CLUSTERS);
    assert_eq!((heap, bytes.len()), (HEAP, (VOLUME as usize + 1) * 512));
    for (lba, set) in [
        ((1 + HEAP) as usize, entries("RUZINA_TEST", 3, 512, true)),
        (
            (2 + HEAP) as usize,
            entries("Čitanje i seek 64GB.bin", 4, SIZE.into(), false),
        ),
    ] {
        for (i, entry) in set.iter().enumerate() {
            bytes[lba * 512 + i * 32..lba * 512 + (i + 1) * 32].copy_from_slice(entry);
        }
    }
    for p in 0..SIZE {
        bytes[FILE_LBA as usize * 512 + p as usize] =
            (p * 73 + (p >> 8) * 19 + (p >> 17) * 131 + 0x5a) as u8;
    }
    bytes
}

/// MBR partition at LBA 1 holding an exFAT boot region for `clusters` 512-byte
/// clusters; returns the image and its partition-relative cluster heap offset.
/// The root directory is cluster 2 at absolute LBA `1 + heap`.
pub(crate) fn formatted(clusters: u32) -> (Vec<u8>, u32) {
    let fat_sectors = ((clusters + 2) * 4).div_ceil(512);
    let heap = 24 + fat_sectors;
    let volume = heap + clusters;
    let mut bytes = vec![0u8; (volume as usize + 1) * 512];
    bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
    bytes[450] = 0x07;
    bytes[454..458].copy_from_slice(&1u32.to_le_bytes());
    bytes[458..462].copy_from_slice(&volume.to_le_bytes());
    let boot = &mut bytes[512..1024];
    boot[0..3].copy_from_slice(&[0xeb, 0x76, 0x90]);
    boot[3..11].copy_from_slice(b"EXFAT   ");
    boot[64..72].copy_from_slice(&1u64.to_le_bytes());
    boot[72..80].copy_from_slice(&(volume as u64).to_le_bytes());
    boot[80..84].copy_from_slice(&24u32.to_le_bytes());
    boot[84..88].copy_from_slice(&fat_sectors.to_le_bytes());
    boot[88..92].copy_from_slice(&heap.to_le_bytes());
    boot[92..96].copy_from_slice(&clusters.to_le_bytes());
    boot[96..100].copy_from_slice(&2u32.to_le_bytes());
    boot[104..106].copy_from_slice(&0x100u16.to_le_bytes());
    boot[108] = 9;
    boot[109] = 0;
    boot[110] = 1;
    boot[510..512].copy_from_slice(&[0x55, 0xaa]);
    let mut checksum = 0u32;
    for sector in 0..11 {
        for (i, &byte) in bytes[(sector + 1) * 512..(sector + 2) * 512]
            .iter()
            .enumerate()
        {
            if sector == 0 && matches!(i, 106 | 107 | 112) {
                continue;
            }
            checksum = checksum.rotate_right(1).wrapping_add(byte.into());
        }
    }
    for chunk in bytes[12 * 512..13 * 512].chunks_exact_mut(4) {
        chunk.copy_from_slice(&checksum.to_le_bytes());
    }
    (bytes, heap)
}

pub(crate) struct State {
    pub(crate) queue: ReadQueue<[u8; 512]>,
    pub(crate) bytes: Vec<u8>,
    pub(crate) paused: Option<u64>,
    active: Option<ReadRequest<[u8; 512]>>,
    pub(crate) reads: usize,
}
#[derive(Clone)]
pub(crate) struct Port(pub(crate) Rc<RefCell<State>>);
impl ReadPort for Port {
    type Buffer = [u8; 512];
    fn is_current(&self, binding: Binding) -> bool {
        self.0.borrow().queue.is_current(binding)
    }
    fn submit(
        &mut self,
        binding: Binding,
        lba: u64,
        count: u32,
        buffer: Self::Buffer,
    ) -> Result<Ticket, (crate::media_bridge::Error, Self::Buffer)> {
        let mut result = None;
        {
            let mut s = self.0.borrow_mut();
            result.replace(s.queue.submit(binding, lba, count, buffer));
        }
        result.unwrap()
    }
    fn poll_completion(
        &mut self,
        ticket: Ticket,
        _cx: &mut Context<'_>,
    ) -> Poll<ReadResult<Self::Buffer>> {
        let mut s = self.0.borrow_mut();
        if s.active.is_none() {
            s.active = s.queue.take_request();
        }
        if s.active
            .as_ref()
            .is_some_and(|r| Some(r.first_block()) != s.paused)
        {
            let mut request = s.active.take().unwrap();
            let start = request.first_block() as usize * 512;
            request
                .buffer_mut()
                .copy_from_slice(&s.bytes[start..start + 512]);
            s.reads += 1;
            assert!(s.queue.complete(request, Ok(512)).is_ok());
        }
        match s.queue.take_completion(ticket) {
            Some(result) => Poll::Ready(result),
            None => Poll::Pending,
        }
    }
}
fn setup() -> (Port, Binding, ReadClient<Port>) {
    setup_with(image())
}
/// One card owner over a whole-card image whose MBR partition starts at LBA 1.
pub(crate) fn setup_with(bytes: Vec<u8>) -> (Port, Binding, ReadClient<Port>) {
    let mut queue = ReadQueue::new();
    let binding = queue
        .activate(
            MediaSourceId::new(1).unwrap(),
            MediaHandle::new(1).unwrap(),
            BlockGeometry {
                block_size: 512,
                block_count: (bytes.len() / 512) as u64,
            },
        )
        .unwrap();
    let port = Port(Rc::new(RefCell::new(State {
        queue,
        bytes,
        paused: None,
        active: None,
        reads: 0,
    })));
    (port.clone(), binding, ReadClient::new(port, binding))
}
pub(crate) fn ready<F: Future>(future: F) -> F::Output {
    match Box::pin(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending"),
    }
}

fn partition_offset(port: &Port, value: u64) {
    let mut state = port.0.borrow_mut();
    state.bytes[512 + 64..512 + 72].copy_from_slice(&value.to_le_bytes());
    let mut checksum = 0u32;
    for sector in 0..11 {
        for (index, &byte) in state.bytes[(sector + 1) * 512..(sector + 2) * 512]
            .iter()
            .enumerate()
        {
            if sector == 0 && matches!(index, 106 | 107 | 112) {
                continue;
            }
            checksum = checksum.rotate_right(1).wrapping_add(byte.into());
        }
    }
    for chunk in state.bytes[12 * 512..13 * 512].chunks_exact_mut(4) {
        chunk.copy_from_slice(&checksum.to_le_bytes());
    }
}

#[test]
fn exfat_partition_offset_zero_uses_bounded_partition_extent() {
    let (port, binding, mut client) = setup();
    partition_offset(&port, 0);
    let current = || port.is_current(binding);
    let mut volume = match ready(mount(&mut client, binding.lease, &current)) {
        Ok(volume) => volume,
        Err(error) => panic!("valid zero PartitionOffset was rejected: {error:?}"),
    };
    assert_eq!(volume.device().range().first_block(), 1);
    assert_eq!(ready(verify(&mut volume, &current, || {})), Ok(()));
}

#[test]
fn exfat_partition_offset_nonzero_mismatch_stays_rejected() {
    let (port, binding, mut client) = setup();
    partition_offset(&port, 2); // actual MBR partition starts at1
    let current = || port.is_current(binding);
    assert_eq!(
        ready(mount(&mut client, binding.lease, &current)).err(),
        Some(Error::Boot)
    );
}

#[test]
fn shared_partition_exfat_full_utf8_fixture_sha_eof_and_seeks() {
    let (port, binding, mut client) = setup();
    let current = || port.is_current(binding);
    let mut volume = ready(mount(&mut client, binding.lease, &current))
        .ok()
        .unwrap();
    assert_eq!(volume.device().range().first_block(), 1);
    assert_eq!(volume.boot_info().root_directory_cluster, 2);
    assert_eq!(ready(verify(&mut volume, &current, || {})), Ok(()));
    assert!(port.0.borrow().reads > SIZE as usize / 512);
}

#[test]
fn corrupt_fixture_is_rejected() {
    let (port, binding, mut client) = setup();
    port.0.borrow_mut().bytes[FILE_LBA as usize * 512 + 77] ^= 1;
    let current = || port.is_current(binding);
    let mut volume = ready(mount(&mut client, binding.lease, &current))
        .ok()
        .unwrap();
    assert_eq!(
        ready(verify(&mut volume, &current, || {})),
        Err(Check::Content)
    );
}

#[test]
fn corrupt_boot_checksum_is_rejected_before_open() {
    let (port, binding, mut client) = setup();
    port.0.borrow_mut().bytes[12 * 512] ^= 1;
    let current = || port.is_current(binding);
    assert_eq!(
        ready(mount(&mut client, binding.lease, &current)).err(),
        Some(Error::Checksum)
    );
}

#[test]
fn canceled_mount_keeps_outer_client_ticket_for_drain() {
    let (port, binding, mut client) = setup();
    port.0.borrow_mut().paused = Some(0);
    let current = || port.is_current(binding);
    let mut mounting = Box::pin(mount(&mut client, binding.lease, &current));
    assert!(
        mounting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    drop(mounting);
    assert!(client.has_pending());
    port.0.borrow_mut().paused = None;
    assert!(ready(client.recover_pending()).unwrap().is_ok());
    assert!(ready(mount(&mut client, binding.lease, &current)).is_ok());
}

#[test]
fn canceled_filesystem_read_drains_then_remounts_with_new_lease() {
    let (port, binding, mut client) = setup();
    let current = || port.is_current(binding);
    {
        let mut volume = ready(mount(&mut client, binding.lease, &current))
            .ok()
            .unwrap();
        let mut file = ready(volume.open_read(PATH)).unwrap();
        let mut output = [0u8; 512];
        port.0.borrow_mut().paused = Some(FILE_LBA);
        let mut reading = Box::pin(volume.read(&mut file, &mut output));
        assert!(
            reading
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        drop(reading);
        let (_partition, scratch) = volume.into_parts();
        assert!(scratch.is_none());
    }
    assert!(client.has_pending());
    port.0.borrow_mut().paused = None;
    assert!(ready(client.recover_pending()).unwrap().is_ok());
    let fresh = {
        let mut s = port.0.borrow_mut();
        s.queue.invalidate();
        s.queue
            .activate(
                MediaSourceId::new(1).unwrap(),
                MediaHandle::new(1).unwrap(),
                client.geometry(),
            )
            .unwrap()
    };
    assert_ne!(fresh.lease, binding.lease);
    let mut fresh_client = ReadClient::new(port.clone(), fresh);
    let current = || port.is_current(fresh);
    let mut volume = ready(mount(&mut fresh_client, fresh.lease, &current))
        .ok()
        .unwrap();
    assert_eq!(ready(verify(&mut volume, &current, || {})), Ok(()));
}

#[test]
fn cached_file_bytes_cannot_bypass_fixture_lease_gate() {
    let (port, binding, mut client) = setup();
    let current = || port.is_current(binding);
    let mut volume = ready(mount(&mut client, binding.lease, &current))
        .ok()
        .unwrap();
    let mut file = ready(volume.open_read(PATH)).unwrap();
    let mut output = [0u8; 1];
    assert_eq!(ready(volume.read(&mut file, &mut output)).unwrap(), 1);
    port.0.borrow_mut().queue.invalidate();
    // Demonstrates why the existing shared FS alone is not an external lease gate.
    assert_eq!(ready(volume.read(&mut file, &mut output)).unwrap(), 1);
    assert_eq!(
        ready(verify(&mut volume, &current, || {})),
        Err(Check::Volume(Error::Stale))
    );
}

#[test]
fn invalidation_during_long_verify_never_returns_success() {
    let (port, binding, mut client) = setup();
    let current = || port.is_current(binding);
    let mut volume = ready(mount(&mut client, binding.lease, &current))
        .ok()
        .unwrap();
    assert_eq!(
        ready(verify(&mut volume, &current, || {
            port.0.borrow_mut().queue.invalidate();
        })),
        Err(Check::Volume(Error::Stale))
    );
}

/// A whole card in memory, handing out read-ahead lines, that records every
/// request it serves.
#[cfg(feature = "media-load")]
struct LineCard {
    bytes: Vec<u8>,
    requests: Vec<(u64, u32)>,
}

#[cfg(feature = "media-load")]
impl ruzina_media_io::OwnedBlockDevice for LineCard {
    type Error = i32;
    type Buffer = ruzina_media_io::read_ahead::Line;
    fn geometry(&self) -> BlockGeometry {
        BlockGeometry {
            block_size: 512,
            block_count: (self.bytes.len() / 512) as u64,
        }
    }
    async fn read_blocks_owned(
        &mut self,
        first: u64,
        count: u32,
        mut line: Self::Buffer,
    ) -> Result<Self::Buffer, (i32, Self::Buffer)> {
        self.requests.push((first, count));
        let start = first as usize * 512;
        let out = line.as_mut();
        let len = out.len();
        out.copy_from_slice(&self.bytes[start..start + len]);
        Ok(line)
    }
}

#[cfg(feature = "media-load")]
#[test]
fn the_fixture_verifies_through_the_read_ahead_with_far_fewer_requests() {
    use ruzina_media_io::read_ahead::{LINE_SECTORS, ReadAhead};
    use ruzina_media_session::{ConnectResult, MediaSession};

    let card = LineCard {
        bytes: image(),
        requests: Vec::new(),
    };
    let sectors = (SIZE as usize).div_ceil(512);
    let mut cache = ReadAhead::try_new(card).ok().unwrap();
    let ConnectResult::Accepted(lease) =
        MediaSession::new().on_connect(MediaSourceId::new(1).unwrap())
    else {
        panic!("a fresh session accepts its first source");
    };
    {
        let mut volume = ready(mount(&mut cache, lease, &|| true)).ok().unwrap();
        ready(verify(&mut volume, &|| true, || {})).unwrap();
    }
    // Every file sector is read once at least; lines bring that down 16-fold.
    let requests = &cache.device_mut().requests;
    assert!(
        requests.len() * 15 < sectors,
        "{} requests for {sectors} sectors",
        requests.len()
    );
    assert!(requests.iter().all(|&(_, count)| count <= LINE_SECTORS));
    let fetched: u64 = requests.iter().map(|&(_, count)| u64::from(count)).sum();
    assert!(
        fetched < 2 * sectors as u64 + 64,
        "{fetched} sectors fetched"
    );
}

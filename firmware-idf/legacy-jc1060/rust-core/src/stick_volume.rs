//! A stick's volume: the partition table (MBR, superfloppy or GPT) and the exFAT read
//! path. `mount_owned` mounts every stick the product reads. No FatFs, writes or heap.
#![forbid(unsafe_code)]
use ruzina_media_block::BlockRange;
use ruzina_media_exfat::{ExFatAsyncVolume, parse_exfat_boot_sector};
use ruzina_media_io::{AsyncPartitionDevice, OwnedBlockDevice};
use ruzina_media_partition::{
    GptEntryStream, PartitionLayout, PartitionScanResult, parse_gpt_header, scan_mbr_or_superfloppy,
};
use ruzina_media_session::MediaLease;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    Read,
    Partition,
    Boot,
    Mount,
    Checksum,
}
pub type Volume<D> = ExFatAsyncVolume<AsyncPartitionDevice<D>>;

/// Retain the client outside a mount future so cancellation never loses its
/// pending ticket. Drop the borrowed volume before calling client recovery.
pub struct ReadBorrow<'a, D>(&'a mut D);
impl<D: OwnedBlockDevice> OwnedBlockDevice for ReadBorrow<'_, D> {
    type Error = D::Error;
    type Buffer = D::Buffer;
    fn geometry(&self) -> ruzina_media_block::BlockGeometry {
        self.0.geometry()
    }
    async fn read_blocks_owned(
        &mut self,
        first: u64,
        count: u32,
        buffer: Self::Buffer,
    ) -> Result<Self::Buffer, (Self::Error, Self::Buffer)> {
        self.0.read_blocks_owned(first, count, buffer).await
    }
}

fn current(is_current: &impl Fn() -> bool) -> Result<(), Error> {
    if is_current() {
        Ok(())
    } else {
        Err(Error::Stale)
    }
}

async fn sector<D: OwnedBlockDevice<Buffer = [u8; 512]>>(
    device: &mut D,
    lba: u64,
    buffer: [u8; 512],
    is_current: &impl Fn() -> bool,
) -> Result<[u8; 512], Error> {
    current(is_current)?;
    let buffer = device
        .read_blocks_owned(lba, 1, buffer)
        .await
        .map_err(|_| Error::Read)?;
    current(is_current)?;
    Ok(buffer)
}

/// Caller owns the device/lease. A canceled mount/read must be discarded and its
/// transport ticket drained before another mount. No C/FatFs handle is reused.
pub async fn mount<'a, D: OwnedBlockDevice<Buffer = [u8; 512]>>(
    device: &'a mut D,
    lease: MediaLease,
    is_current: &impl Fn() -> bool,
) -> Result<Volume<ReadBorrow<'a, D>>, Error> {
    mount_owned(ReadBorrow(device), lease, is_current).await
}

/// [`mount`] of a device the volume keeps: a volume that outlives the borrow, one per
/// stick. A pending ticket goes with the volume, so its queue is drained before the
/// stick's next session (the bridge forgets stale completions when it opens one).
pub async fn mount_owned<D: OwnedBlockDevice<Buffer = [u8; 512]>>(
    mut device: D,
    lease: MediaLease,
    is_current: &impl Fn() -> bool,
) -> Result<Volume<D>, Error> {
    let mut buffer = sector(&mut device, 0, [0; 512], is_current).await?;
    let mut layout = PartitionLayout::new();
    match scan_mbr_or_superfloppy(&buffer, &mut layout) {
        PartitionScanResult::Ok => {}
        PartitionScanResult::NeedsGpt => {
            buffer = sector(&mut device, 1, buffer, is_current).await?;
            let info = parse_gpt_header(&buffer).ok_or(Error::Partition)?;
            let mut stream = GptEntryStream::new(info).ok_or(Error::Partition)?;
            let mut lba = info.entries_lba;
            layout.clear();
            while !stream.is_complete() {
                buffer = sector(&mut device, lba, buffer, is_current).await?;
                if stream.push(&buffer, &mut layout) == 0 {
                    return Err(Error::Partition);
                }
                lba = lba.checked_add(1).ok_or(Error::Partition)?;
            }
            if !stream.is_valid_complete() {
                return Err(Error::Partition);
            }
        }
        _ => return Err(Error::Partition),
    }
    for candidate in layout.candidates() {
        let geometry = device.geometry();
        let range = match candidate.sector_count {
            Some(count) => BlockRange::new(candidate.first_lba, count, geometry),
            None => BlockRange::from_start(candidate.first_lba, geometry),
        }
        .ok_or(Error::Partition)?;
        buffer = sector(&mut device, candidate.first_lba, buffer, is_current).await?;
        let Ok(boot) = parse_exfat_boot_sector(&buffer, range.geometry(512)) else {
            continue;
        };
        // exFAT 3.1.4 defines zero as "ignore this field". A nonzero mismatch
        // still rejects; all IO remains bounded by the actual partition extent.
        if boot.partition_offset != 0 && boot.partition_offset != candidate.first_lba {
            return Err(Error::Boot);
        }
        let mut volume = ExFatAsyncVolume::new(
            AsyncPartitionDevice::new(device, range),
            buffer,
            boot,
            lease,
        )
        .map_err(|_| Error::Mount)?;
        volume
            .validate_main_boot_region()
            .await
            .map_err(|_| Error::Checksum)?;
        current(is_current)?;
        return Ok(volume);
    }
    Err(Error::Boot)
}

#[cfg(test)]
pub(crate) mod tests;

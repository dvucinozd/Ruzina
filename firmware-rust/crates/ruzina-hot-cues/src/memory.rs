//! A track's own memory cues, kept in the Hot Cue journal next to its Hot Cues.
//!
//! Rekordbox's export brings a track's memory cues. Once the DJ stores or deletes one
//! on the deck, the track's list is the DJ's own: a [`MemoryCueBank`] that replaces the
//! export's whole list, until a reset removes it and the export's list shows again.
//! The bank is sorted by start, one cue per start, and holds at most
//! [`MEMORY_CUE_CAPACITY`] cues.

use ruzina_core::MediaTrackId;

use crate::{
    HOT_CUE_RECORD_V4_SIZE, HotCueRecordBackend, HotCueRecordError, HotCueStorageKey,
    RecordBackedHotCueStore, RecordBackedHotCueStoreError, crc32_iso, get_u16, get_u32, put_u16,
    put_u32,
};

/// The most memory cues a track keeps, as many as the SAMPLER pads call (8, and 8 more
/// with Shift).
pub const MEMORY_CUE_CAPACITY: usize = 16;

/// The latest time a memory cue may start or end: times are kept in 24 bits of
/// milliseconds, about 4 h 39 min.
pub const MEMORY_CUE_MAX_MS: u32 = 0x00ff_ffff;

const RECORD_MAGIC: u32 = 0x3142_434d; // "MCB1"
const RECORD_VERSION: u16 = 1;
const RECORD_TRACK: usize = 8;
const RECORD_CUES: usize = 24;
const CUE_SIZE: usize = 6;
const RECORD_CUES_END: usize = RECORD_CUES + MEMORY_CUE_CAPACITY * CUE_SIZE;
const RECORD_CRC: usize = HOT_CUE_RECORD_V4_SIZE - 4;

/// One memory cue: where it starts, and where a memory loop ends.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MemoryCue {
    pub start_ms: u32,
    pub end_ms: Option<u32>,
}

impl MemoryCue {
    /// Whether the bank can keep it: within [`MEMORY_CUE_MAX_MS`], a loop's end after
    /// its start.
    pub const fn is_valid(&self) -> bool {
        self.start_ms <= MEMORY_CUE_MAX_MS
            && match self.end_ms {
                Some(end) => end > self.start_ms && end <= MEMORY_CUE_MAX_MS,
                None => true,
            }
    }
}

/// Why a bank refused a cue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryCueError {
    /// [`MEMORY_CUE_CAPACITY`] cues already, none at this start.
    Full,
    /// Past [`MEMORY_CUE_MAX_MS`], or a loop that ends where it starts or earlier.
    Invalid,
}

/// A track's own memory cues, sorted by start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryCueBank {
    track_id: MediaTrackId,
    cues: [MemoryCue; MEMORY_CUE_CAPACITY],
    count: u8,
}

impl MemoryCueBank {
    pub const fn empty(track_id: MediaTrackId) -> Self {
        Self {
            track_id,
            cues: [MemoryCue {
                start_ms: 0,
                end_ms: None,
            }; MEMORY_CUE_CAPACITY],
            count: 0,
        }
    }

    /// The bank an edit starts from: the export's list, sorted, a later cue at the
    /// same start replacing an earlier one. `None` when one is invalid or there are
    /// more than the bank keeps.
    pub fn from_source(
        track_id: MediaTrackId,
        cues: impl IntoIterator<Item = MemoryCue>,
    ) -> Option<Self> {
        let mut bank = Self::empty(track_id);
        for cue in cues {
            bank.put(cue).ok()?;
        }
        Some(bank)
    }

    pub const fn track_id(&self) -> MediaTrackId {
        self.track_id
    }

    pub fn cues(&self) -> &[MemoryCue] {
        &self.cues[..usize::from(self.count)]
    }

    /// Keeps `cue` in start order; a cue already at its start is replaced.
    pub fn put(&mut self, cue: MemoryCue) -> Result<(), MemoryCueError> {
        if !cue.is_valid() {
            return Err(MemoryCueError::Invalid);
        }
        let count = usize::from(self.count);
        let at = self.cues[..count]
            .iter()
            .position(|held| held.start_ms >= cue.start_ms)
            .unwrap_or(count);
        if at < count && self.cues[at].start_ms == cue.start_ms {
            self.cues[at] = cue;
            return Ok(());
        }
        if count == MEMORY_CUE_CAPACITY {
            return Err(MemoryCueError::Full);
        }
        self.cues.copy_within(at..count, at + 1);
        self.cues[at] = cue;
        self.count += 1;
        Ok(())
    }

    /// Removes the cue that starts at `start_ms`; false when there is none.
    pub fn delete(&mut self, start_ms: u32) -> bool {
        let count = usize::from(self.count);
        let Some(at) = self.cues[..count]
            .iter()
            .position(|held| held.start_ms == start_ms)
        else {
            return false;
        };
        self.cues.copy_within(at + 1..count, at);
        self.cues[count - 1] = MemoryCue::default();
        self.count -= 1;
        true
    }
}

/// The journal key of a track's memory cues: its Hot Cue key with `m` for `h`, as the
/// donor firmware keys them.
pub fn memory_cue_key(track_id: MediaTrackId) -> HotCueStorageKey {
    HotCueStorageKey::with_prefix(b'm', track_id)
}

/// The bank as one journal record. Times take 24 bits each; a single cue's end is 0.
pub fn encode_memory_record(bank: &MemoryCueBank) -> [u8; HOT_CUE_RECORD_V4_SIZE] {
    let mut record = [0u8; HOT_CUE_RECORD_V4_SIZE];
    put_u32(&mut record[0..4], RECORD_MAGIC);
    put_u16(&mut record[4..6], RECORD_VERSION);
    put_u16(&mut record[6..8], u16::from(bank.count));
    record[RECORD_TRACK..RECORD_CUES].copy_from_slice(&bank.track_id.0);
    for (cue, out) in bank
        .cues()
        .iter()
        .zip(record[RECORD_CUES..RECORD_CUES_END].chunks_exact_mut(CUE_SIZE))
    {
        out[..3].copy_from_slice(&cue.start_ms.to_le_bytes()[..3]);
        out[3..].copy_from_slice(&cue.end_ms.unwrap_or(0).to_le_bytes()[..3]);
    }
    let crc = crc32_iso(&record[..RECORD_CRC]);
    put_u32(&mut record[RECORD_CRC..], crc);
    record
}

/// The bank a record holds, for `track_id`.
pub fn decode_memory_record(
    track_id: MediaTrackId,
    record: &[u8; HOT_CUE_RECORD_V4_SIZE],
) -> Result<MemoryCueBank, HotCueRecordError> {
    if get_u32(&record[0..4]) != RECORD_MAGIC {
        return Err(HotCueRecordError::InvalidMagic);
    }
    if get_u16(&record[4..6]) != RECORD_VERSION {
        return Err(HotCueRecordError::UnsupportedVersion);
    }
    if get_u32(&record[RECORD_CRC..]) != crc32_iso(&record[..RECORD_CRC]) {
        return Err(HotCueRecordError::InvalidCrc);
    }
    if record[RECORD_TRACK..RECORD_CUES] != track_id.0 {
        return Err(HotCueRecordError::TrackMismatch);
    }
    let count = usize::from(get_u16(&record[6..8]));
    if count > MEMORY_CUE_CAPACITY {
        return Err(HotCueRecordError::InvalidPayloadLength);
    }
    let mut bank = MemoryCueBank::empty(track_id);
    for (n, raw) in record[RECORD_CUES..RECORD_CUES_END]
        .chunks_exact(CUE_SIZE)
        .enumerate()
    {
        let start_ms = u32::from_le_bytes([raw[0], raw[1], raw[2], 0]);
        let end_ms = u32::from_le_bytes([raw[3], raw[4], raw[5], 0]);
        if n >= count {
            if raw.iter().any(|&byte| byte != 0) {
                return Err(HotCueRecordError::InvalidSlot);
            }
            continue;
        }
        let cue = MemoryCue {
            start_ms,
            end_ms: (end_ms != 0).then_some(end_ms),
        };
        // Sorted, one per start: each cue lands at the end.
        if n > 0 && bank.cues[n - 1].start_ms >= start_ms {
            return Err(HotCueRecordError::InvalidSlot);
        }
        bank.put(cue).map_err(|_| HotCueRecordError::InvalidSlot)?;
    }
    if record[RECORD_CUES_END..RECORD_CRC]
        .iter()
        .any(|&byte| byte != 0)
    {
        return Err(HotCueRecordError::InvalidSlot);
    }
    Ok(bank)
}

/// Where a track's own memory cues are kept.
pub trait MemoryCueStore {
    type Error;

    /// The track's own list; `None` when it has none and the export's list stands.
    fn load_memory(&mut self, track_id: MediaTrackId)
    -> Result<Option<MemoryCueBank>, Self::Error>;
    fn save_memory(&mut self, bank: &MemoryCueBank) -> Result<(), Self::Error>;
    /// Removes the track's own list: the export's list shows again.
    fn clear_memory(&mut self, track_id: MediaTrackId) -> Result<(), Self::Error>;
}

impl<B> MemoryCueStore for RecordBackedHotCueStore<B>
where
    B: HotCueRecordBackend,
{
    type Error = RecordBackedHotCueStoreError<B::Error>;

    fn load_memory(
        &mut self,
        track_id: MediaTrackId,
    ) -> Result<Option<MemoryCueBank>, Self::Error> {
        let mut record = [0u8; HOT_CUE_RECORD_V4_SIZE];
        if !self
            .backend_mut()
            .read_record(memory_cue_key(track_id), &mut record)
            .map_err(RecordBackedHotCueStoreError::Backend)?
        {
            return Ok(None);
        }
        decode_memory_record(track_id, &record)
            .map(Some)
            .map_err(RecordBackedHotCueStoreError::Record)
    }

    fn save_memory(&mut self, bank: &MemoryCueBank) -> Result<(), Self::Error> {
        // The key holds 7 of the id's 16 bytes: another track's record there stays.
        self.load_memory(bank.track_id())?;
        self.backend_mut()
            .write_record_atomic(memory_cue_key(bank.track_id()), &encode_memory_record(bank))
            .map_err(RecordBackedHotCueStoreError::Backend)
    }

    fn clear_memory(&mut self, track_id: MediaTrackId) -> Result<(), Self::Error> {
        self.load_memory(track_id)?;
        self.backend_mut()
            .remove_record(memory_cue_key(track_id))
            .map_err(RecordBackedHotCueStoreError::Backend)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use crate::journal::{
        HOT_CUE_JOURNAL_PARTITION_SIZE, HotCueJournalBackend, HotCueJournalFlash,
    };
    use crate::{HotCueBank, HotCueStore};

    fn id(seed: u8) -> MediaTrackId {
        MediaTrackId([seed; 16])
    }

    const fn single(start_ms: u32) -> MemoryCue {
        MemoryCue {
            start_ms,
            end_ms: None,
        }
    }

    const fn looped(start_ms: u32, end_ms: u32) -> MemoryCue {
        MemoryCue {
            start_ms,
            end_ms: Some(end_ms),
        }
    }

    struct Flash(std::vec::Vec<u8>);

    impl HotCueJournalFlash for Flash {
        type Error = ();

        fn read(&mut self, offset: u32, output: &mut [u8]) -> Result<(), ()> {
            let start = offset as usize;
            output.copy_from_slice(&self.0[start..start + output.len()]);
            Ok(())
        }

        fn write_nor(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
            let start = offset as usize;
            for (old, new) in self.0[start..start + data.len()].iter_mut().zip(data) {
                *old &= *new;
            }
            Ok(())
        }

        fn erase_sector(&mut self, offset: u32) -> Result<(), ()> {
            let start = offset as usize;
            self.0[start..start + 4096].fill(0xff);
            Ok(())
        }
    }

    fn store() -> RecordBackedHotCueStore<HotCueJournalBackend<Flash>> {
        RecordBackedHotCueStore::new(HotCueJournalBackend::new(Flash(std::vec![
            0xff;
            HOT_CUE_JOURNAL_PARTITION_SIZE
                as usize
        ])))
    }

    #[test]
    fn a_bank_keeps_its_cues_sorted_one_per_start_and_at_most_sixteen() {
        let mut bank = MemoryCueBank::empty(id(1));
        assert_eq!(bank.put(single(5_000)), Ok(()));
        assert_eq!(bank.put(looped(1_000, 3_000)), Ok(()));
        assert_eq!(bank.put(single(9_000)), Ok(()));
        assert_eq!(bank.put(single(1_000)), Ok(()), "replaces the loop");
        assert_eq!(
            bank.cues(),
            &[single(1_000), single(5_000), single(9_000)][..]
        );
        assert!(bank.delete(5_000));
        assert!(!bank.delete(5_000));
        assert_eq!(bank.cues(), &[single(1_000), single(9_000)][..]);
        assert_eq!(bank.put(looped(2_000, 2_000)), Err(MemoryCueError::Invalid));
        assert_eq!(
            bank.put(single(MEMORY_CUE_MAX_MS + 1)),
            Err(MemoryCueError::Invalid)
        );
        for n in 0..14 {
            assert_eq!(bank.put(single(20_000 + n * 1_000)), Ok(()));
        }
        assert_eq!(bank.cues().len(), MEMORY_CUE_CAPACITY);
        assert_eq!(bank.put(single(100)), Err(MemoryCueError::Full));
        assert_eq!(bank.put(looped(9_000, 9_500)), Ok(()), "a replacement fits");
        assert!(MemoryCueBank::from_source(id(1), (0..17).map(single)).is_none());
        let source = MemoryCueBank::from_source(id(1), [single(800), single(200)]).unwrap();
        assert_eq!(source.cues(), &[single(200), single(800)][..]);
    }

    #[test]
    fn a_record_round_trips_and_refuses_another_track_or_damage() {
        let mut bank = MemoryCueBank::empty(id(2));
        bank.put(looped(0, 1_500)).unwrap();
        bank.put(single(MEMORY_CUE_MAX_MS)).unwrap();
        let record = encode_memory_record(&bank);
        assert_eq!(decode_memory_record(id(2), &record), Ok(bank));
        let empty = MemoryCueBank::empty(id(2));
        assert_eq!(
            decode_memory_record(id(2), &encode_memory_record(&empty)),
            Ok(empty)
        );
        assert_eq!(
            decode_memory_record(id(3), &record),
            Err(HotCueRecordError::TrackMismatch)
        );
        let mut damaged = record;
        damaged[RECORD_CUES] ^= 1;
        assert_eq!(
            decode_memory_record(id(2), &damaged),
            Err(HotCueRecordError::InvalidCrc)
        );
        let hot = crate::encode_record_v4(&HotCueBank::empty(id(2)));
        assert_eq!(
            decode_memory_record(id(2), &hot),
            Err(HotCueRecordError::InvalidMagic)
        );
    }

    #[test]
    fn the_journal_keeps_memory_cues_beside_hot_cues_and_a_reset_removes_only_them() {
        let mut store = store();
        let track = id(4);
        let mut hot = HotCueBank::empty(track);
        assert!(hot.set_single(0, 7_000));
        store.save(&hot).unwrap();
        assert_eq!(store.load_memory(track), Ok(None));

        let mut memory = MemoryCueBank::empty(track);
        memory.put(single(12_000)).unwrap();
        store.save_memory(&memory).unwrap();
        assert_eq!(store.load_memory(track), Ok(Some(memory)));
        assert_eq!(store.load(track), Ok(Some(hot)));

        // All deleted is a list of its own, unlike none.
        assert!(memory.delete(12_000));
        store.save_memory(&memory).unwrap();
        assert_eq!(store.load_memory(track), Ok(Some(memory)));

        store.clear_memory(track).unwrap();
        assert_eq!(store.load_memory(track), Ok(None));
        assert_eq!(store.load(track), Ok(Some(hot)));
        assert_eq!(store.load_memory(id(5)), Ok(None));
    }
}

//! Bounded WAV producer shared by the filesystem owner and host fault tests.
//! Reads may overshoot a loop end; only its exact PCM prefix is published.
use crate::{
    pcm_stream::{PCM_STREAM_BLOCK_FRAMES, PcmStreamBlock, frame_from_ms},
    timeline::{FrameLoop, PcmTimeline},
    wav::{WavPcm16Decoder, WavPcm16SourceDescriptor},
};
use ruzina_audio_dsp::PcmFrame;

// Compatibility name for existing WAV callers; controls are codec-neutral.
pub use crate::decode::StreamChange as WavStreamChange;

pub struct WavStreamDecoder {
    descriptor: WavPcm16SourceDescriptor,
    decoder: WavPcm16Decoder,
    generation: u32,
    timeline: PcmTimeline,
    next_frame: u64,
    media_frame: u64,
    bytes_to_boundary: u64,
    short_loop: [PcmFrame; PCM_STREAM_BLOCK_FRAMES],
    /// One bit per `short_loop` frame already decoded.
    short_valid: [u32; PCM_STREAM_BLOCK_FRAMES / 32],
    short_filled: usize,
    /// Frames decoded one after another inside the loop: a halved source's
    /// filter has settled on the loop once this reaches `settle_frames`.
    loop_run: u32,
}

impl WavStreamDecoder {
    pub fn new(
        descriptor: WavPcm16SourceDescriptor,
        generation: u32,
        frame: u64,
        region: Option<FrameLoop>,
    ) -> Option<Self> {
        let _ = WavPcm16Decoder::new(descriptor.format, descriptor.data_bytes).ok()?;
        descriptor.data_offset.checked_add(descriptor.data_bytes)?;
        if generation == 0
            || frame > descriptor.frame_count()
            || region.is_some_and(|r| r.end() > descriptor.frame_count())
        {
            return None;
        }
        let timeline = PcmTimeline::at(frame, region);
        let media_frame = timeline.origin();
        let remaining = descriptor
            .data_bytes
            .checked_sub(media_frame.checked_mul(descriptor.format.frame_bytes() as u64)?)?;
        Some(Self {
            decoder: WavPcm16Decoder::new(descriptor.format, remaining).ok()?,
            descriptor,
            generation,
            timeline,
            next_frame: media_frame,
            media_frame,
            bytes_to_boundary: (region.map_or(descriptor.frame_count(), FrameLoop::end)
                - media_frame)
                * descriptor.format.frame_bytes() as u64,
            short_loop: [PcmFrame::default(); PCM_STREAM_BLOCK_FRAMES],
            short_valid: [0; PCM_STREAM_BLOCK_FRAMES / 32],
            short_filled: 0,
            loop_run: 0,
        })
    }

    pub fn changed(&self, generation: u32, change: WavStreamChange) -> Option<Self> {
        let (frame, region) = match change {
            WavStreamChange::SeekMilliseconds(ms) => (
                frame_from_ms(
                    ms,
                    self.descriptor.format.rate_hz(),
                    self.descriptor.frame_count(),
                ),
                self.timeline.loop_region(),
            ),
            WavStreamChange::Loop {
                position_frame,
                region_ms,
            } => (
                position_frame.min(self.descriptor.frame_count()),
                match region_ms {
                    Some((start, end)) => Some(FrameLoop::from_ms(
                        start,
                        end,
                        self.descriptor.format.rate_hz(),
                        self.descriptor.frame_count(),
                    )?),
                    None => None,
                },
            ),
        };
        Self::new(self.descriptor, generation, frame, region)
    }

    pub const fn generation(&self) -> u32 {
        self.generation
    }
    pub const fn media_frame(&self) -> u64 {
        self.media_frame
    }
    pub const fn timeline(&self) -> PcmTimeline {
        self.timeline
    }

    /// A complete loop of at most one PCM block is retained in a fixed cache.
    /// This prevents one-frame loops from filling every queue slot with a
    /// one-frame block or requiring a filesystem seek for every output sample.
    pub fn cached_block(&mut self) -> Option<PcmStreamBlock> {
        let region = self.timeline.loop_region()?;
        let length = region.end() - region.start();
        if length > PCM_STREAM_BLOCK_FRAMES as u64 || self.short_filled != length as usize {
            return None;
        }
        let mut block = self.empty_block();
        let Some(end) = self.next_frame.checked_add(PCM_STREAM_BLOCK_FRAMES as u64) else {
            return Some(self.fault_block());
        };
        for (offset, sample) in block.frames_mut().iter_mut().enumerate() {
            let frame = self.timeline.media_frame(self.next_frame + offset as u64)?;
            *sample = self.short_loop[(frame - region.start()) as usize];
        }
        block.set_len(PCM_STREAM_BLOCK_FRAMES);
        self.next_frame = end;
        self.media_frame = self.timeline.media_frame(end)?;
        Some(block)
    }

    /// Seek the existing file to this frame before the next read. No generation
    /// changes at a steady wrap, and no decoder read crosses the loop boundary.
    pub fn rewind_frame(&self) -> Option<u64> {
        self.timeline
            .loop_region()
            .filter(|region| self.media_frame == region.end())
            .map(FrameLoop::start)
    }

    /// Called only after a successful filesystem seek to rewind_frame().
    pub fn complete_rewind(&mut self) -> bool {
        let Some(frame) = self.rewind_frame() else {
            return false;
        };
        let remaining =
            self.descriptor.data_bytes - frame * self.descriptor.format.frame_bytes() as u64;
        // The decimation filter carries on across the wrap.
        if self.decoder.restart(remaining).is_err() {
            return false;
        }
        self.media_frame = frame;
        self.bytes_to_boundary = (self.timeline.loop_region().expect("rewind region").end()
            - frame)
            * self.descriptor.format.frame_bytes() as u64;
        true
    }

    pub fn fault_block(&self) -> PcmStreamBlock {
        let mut block = self.empty_block();
        block.mark_faulted();
        block
    }

    fn empty_block(&self) -> PcmStreamBlock {
        let mut block = PcmStreamBlock::empty(
            self.generation,
            self.next_frame,
            self.descriptor.format.rate_hz(),
        );
        block.timeline = self.timeline;
        block
    }

    pub fn decode(&mut self, input: &[u8]) -> Option<PcmStreamBlock> {
        if self.rewind_frame().is_some() {
            return Some(self.fault_block());
        }
        let mut block = self.empty_block();
        if self.decoder.is_finished() {
            block.mark_eof();
            return Some(block);
        }
        let bytes = input
            .len()
            .min(usize::try_from(self.bytes_to_boundary).unwrap_or(usize::MAX));
        if bytes == 0 {
            return Some(self.fault_block());
        }
        let progress = self.decoder.decode(&input[..bytes], block.frames_mut());
        if !block.set_len(progress.produced_frames) || progress.consumed_bytes != bytes {
            return Some(self.fault_block());
        }
        self.bytes_to_boundary -= bytes as u64;
        let Some(next) = self.next_frame.checked_add(progress.produced_frames as u64) else {
            return Some(self.fault_block());
        };
        self.next_frame = next;
        if let Some(region) = self.timeline.loop_region()
            && region.end() - region.start() <= PCM_STREAM_BLOCK_FRAMES as u64
        {
            let settle = self.descriptor.format.settle_frames();
            for (offset, sample) in block.frames().iter().enumerate() {
                let frame = self.media_frame + offset as u64;
                if frame < region.start() || frame >= region.end() {
                    self.loop_run = 0;
                    continue;
                }
                self.loop_run = self.loop_run.saturating_add(1);
                // A halved source's first frames still carry the filter's
                // start or the audio before the loop; repeating them from the
                // cache would play that forever.
                if self.loop_run >= settle {
                    let index = (frame - region.start()) as usize;
                    self.short_loop[index] = *sample;
                    let (word, bit) = (index / 32, 1 << (index % 32));
                    if self.short_valid[word] & bit == 0 {
                        self.short_valid[word] |= bit;
                        self.short_filled += 1;
                    }
                }
            }
        }
        self.media_frame += progress.produced_frames as u64;
        if progress.finished && self.timeline.loop_region().is_none() {
            block.mark_eof();
        }
        if block.len != 0 || block.eof {
            Some(block)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{PcmSample, WavPcm16Format};

    /// Plays a loop from the file's start until it comes from the cache;
    /// returns the first cached block and how many file reads it took.
    fn first_cached_block(
        format: WavPcm16Format,
        data: &[u8],
        loop_frames: u64,
    ) -> (PcmStreamBlock, usize) {
        let descriptor = WavPcm16SourceDescriptor::new(format, 0, data.len() as u64).unwrap();
        let region = FrameLoop::new(0, loop_frames, descriptor.frame_count()).unwrap();
        let mut decoder = WavStreamDecoder::new(descriptor, 1, 0, Some(region)).unwrap();
        let frame_bytes = format.frame_bytes();
        let mut offset = 0;
        for reads in 0..1000 {
            if let Some(block) = decoder.cached_block() {
                return (block, reads);
            }
            if let Some(frame) = decoder.rewind_frame() {
                assert!(decoder.complete_rewind());
                offset = frame as usize * frame_bytes;
            }
            let end = (offset + 512).min(data.len());
            let block = decoder.decode(&data[offset..end]).unwrap();
            assert!(!block.faulted);
            offset = decoder.media_frame() as usize * frame_bytes;
        }
        panic!("the loop never came from the cache");
    }

    #[test]
    fn a_halved_short_loop_is_cached_only_once_the_filter_has_settled() {
        // A 1 ms loop of a constant at 96 kHz: 48 decoded frames. Its first
        // pass starts from the filter's silence and rings.
        let format = WavPcm16Format::new(1, 96_000, PcmSample::S16Le);
        let data = 10_000i16.to_le_bytes().repeat(96 * 4);
        let (block, _) = first_cached_block(format, &data, 48);
        assert_eq!(usize::from(block.len), PCM_STREAM_BLOCK_FRAMES);
        assert!(block.frames().iter().all(|frame| *frame
            == PcmFrame {
                left: 10_000,
                right: 10_000
            }));

        // Shorter than the filter: several passes before it settles.
        let (block, _) = first_cached_block(format, &data, 5);
        assert!(block.frames().iter().all(|frame| frame.left == 10_000));

        // 48 kHz needs no settling: the first pass is cached as it was.
        let plain = WavPcm16Format::pcm16(1, 48_000);
        let (block, reads) = first_cached_block(plain, &data, 48);
        assert!(block.frames().iter().all(|frame| frame.left == 10_000));
        assert_eq!(reads, 1);
    }
}

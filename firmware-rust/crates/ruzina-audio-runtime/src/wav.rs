//! PCM sources: RIFF/WAVE (16-, 24- and 32-bit integer, 32-bit float, also
//! WAVE_FORMAT_EXTENSIBLE) and AIFF/AIFC (16-, 24- and 32-bit, big-endian
//! `NONE`, `twos`, `in24` or `in32`, little-endian `sowt`, and 32-bit float
//! `fl32`). Every source decodes to 16-bit stereo.
//! A source above 64 kHz (up to 128 kHz) is halved by a half-band filter,
//! so the deck sees 44.1 or 48 kHz; one decoded frame is then two file
//! frames, and every frame number, byte offset and rate past this module
//! (`frame_bytes`, `rate_hz`) counts decoded frames.
//! The `Pcm16` names are kept from when only 16-bit WAV was read.
use ruzina_audio_dsp::PcmFrame;

pub const RIFF_HEADER_BYTES: usize = 12;
pub const CHUNK_HEADER_BYTES: usize = 8;
/// The shortest `fmt ` chunk; WAVE_FORMAT_EXTENSIBLE needs `WAVE_FORMAT_BYTES`.
pub const PCM_FORMAT_BYTES: usize = 16;
/// A whole WAVE_FORMAT_EXTENSIBLE `fmt ` chunk, its sub-format GUID included.
pub const WAVE_FORMAT_BYTES: usize = 40;
/// The sub-format GUIDs of WAVE_FORMAT_EXTENSIBLE after their first two bytes (the
/// format tag): the same for PCM and IEEE float.
const SUBFORMAT_GUID_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
];
/// AIFF `COMM`: 18 bytes, AIFC adds the 4-byte compression type.
pub const AIFF_COMM_BYTES: usize = 18;
pub const AIFC_COMM_BYTES: usize = 22;
/// `SSND` starts with a 4-byte offset and a 4-byte block size.
pub const AIFF_SSND_HEADER_BYTES: usize = 8;
/// The highest file rate read: 88.2 and 96 kHz are halved once. A second
/// stage for 176.4 and 192 kHz would not fit the decoder's size budget.
pub const MAX_SAMPLE_RATE_HZ: u32 = 128_000;
const MAX_DECIMATION: u32 = 1;
const MAX_FRAME_BYTES: usize = (2 * 4) << MAX_DECIMATION;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WavError {
    TruncatedRiffHeader,
    InvalidRiffMagic,
    InvalidWaveMagic,
    TruncatedChunkHeader,
    TruncatedFormat,
    UnsupportedAudioFormat(u16),
    UnsupportedChannels(u16),
    UnsupportedBitsPerSample(u16),
    UnsupportedCompression([u8; 4]),
    InvalidSampleRate,
    InvalidBlockAlign { expected: u16, actual: u16 },
    InvalidByteRate { expected: u32, actual: u32 },
    DataMisaligned { data_bytes: u64, block_align: u16 },
}

/// How one sample is stored in the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmSample {
    S16Le,
    S24Le,
    S32Le,
    F32Le,
    S16Be,
    S24Be,
    S32Be,
    F32Be,
}

impl PcmSample {
    pub const fn bytes(self) -> u16 {
        match self {
            Self::S16Le | Self::S16Be => 2,
            Self::S24Le | Self::S24Be => 3,
            Self::S32Le | Self::F32Le | Self::S32Be | Self::F32Be => 4,
        }
    }

    /// The sample in 16-bit units, keeping the bits below them as a fraction.
    fn read(self, b: &[u8]) -> f32 {
        match self {
            Self::S16Le => f32::from(i16::from_le_bytes([b[0], b[1]])),
            Self::S16Be => f32::from(i16::from_be_bytes([b[0], b[1]])),
            Self::S24Le => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 256.0,
            Self::S24Be => (i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8) as f32 / 256.0,
            Self::S32Le => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 65_536.0,
            Self::S32Be => i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32 / 65_536.0,
            Self::F32Le => float(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Self::F32Be => float(f32::from_be_bytes([b[0], b[1], b[2], b[3]])),
        }
    }
}

/// A float sample (full scale 1.0) in 16-bit units; a NaN or infinity is silence.
fn float(x: f32) -> f32 {
    if x.is_finite() { x * 32_768.0 } else { 0.0 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WavChunkHeader {
    pub id: [u8; 4],
    pub len: u32,
}

impl WavChunkHeader {
    pub const fn padded_len(self) -> u64 {
        let len = self.len as u64;
        len + (len & 1)
    }

    pub fn is_format(self) -> bool {
        self.id == *b"fmt "
    }

    pub fn is_data(self) -> bool {
        self.id == *b"data"
    }

    pub fn is_aiff_common(self) -> bool {
        self.id == *b"COMM"
    }

    pub fn is_aiff_sound(self) -> bool {
        self.id == *b"SSND"
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WavPcm16Format {
    pub channels: u16,
    /// The file's rate; `rate_hz` is the decoded one.
    pub sample_rate_hz: u32,
    pub byte_rate: u32,
    /// Bytes of one file frame; `frame_bytes` is one decoded frame.
    pub block_align: u16,
    pub sample: PcmSample,
}

impl WavPcm16Format {
    /// A 16-bit little-endian WAV format.
    pub const fn pcm16(channels: u16, sample_rate_hz: u32) -> Self {
        Self::new(channels, sample_rate_hz, PcmSample::S16Le)
    }

    pub const fn new(channels: u16, sample_rate_hz: u32, sample: PcmSample) -> Self {
        let block_align = channels.saturating_mul(sample.bytes());
        Self {
            channels,
            sample_rate_hz,
            byte_rate: sample_rate_hz.saturating_mul(block_align as u32),
            block_align,
            sample,
        }
    }

    /// How many times the file rate is halved: none up to 64 kHz.
    pub const fn decimation(self) -> u32 {
        if self.sample_rate_hz <= 64_000 { 0 } else { 1 }
    }

    /// Decoded frames after which every frame the filter gives comes only
    /// from frames it was given since: its 63 taps span 32 decoded frames.
    pub const fn settle_frames(self) -> u32 {
        if self.decimation() == 0 {
            0
        } else {
            HALF_BAND_ODD.len() as u32 * 2
        }
    }

    /// Bytes of one decoded frame.
    pub const fn frame_bytes(self) -> usize {
        (self.block_align as usize) << self.decimation()
    }

    /// The decoded rate.
    pub const fn rate_hz(self) -> u32 {
        self.sample_rate_hz >> self.decimation()
    }

    fn validate(self) -> Result<(), WavError> {
        if self.channels != 1 && self.channels != 2 {
            return Err(WavError::UnsupportedChannels(self.channels));
        }
        if self.sample_rate_hz == 0 || self.sample_rate_hz > MAX_SAMPLE_RATE_HZ {
            return Err(WavError::InvalidSampleRate);
        }
        let expected_block_align = self.channels * self.sample.bytes();
        if self.block_align != expected_block_align {
            return Err(WavError::InvalidBlockAlign {
                expected: expected_block_align,
                actual: self.block_align,
            });
        }
        let expected_byte_rate = self
            .sample_rate_hz
            .checked_mul(u32::from(self.block_align))
            .ok_or(WavError::InvalidByteRate {
                expected: u32::MAX,
                actual: self.byte_rate,
            })?;
        if self.byte_rate != expected_byte_rate {
            return Err(WavError::InvalidByteRate {
                expected: expected_byte_rate,
                actual: self.byte_rate,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WavPcm16SourceDescriptor {
    pub format: WavPcm16Format,
    pub data_offset: u64,
    /// Whole decoded frames only: a partial frame at the end is left out.
    pub data_bytes: u64,
}

impl WavPcm16SourceDescriptor {
    pub fn new(
        format: WavPcm16Format,
        data_offset: u64,
        data_bytes: u64,
    ) -> Result<Self, WavError> {
        format.validate()?;
        let data_bytes = data_bytes - data_bytes % format.frame_bytes() as u64;
        Ok(Self {
            format,
            data_offset,
            data_bytes,
        })
    }

    /// Decoded frames.
    pub const fn frame_count(self) -> u64 {
        self.data_bytes / self.format.frame_bytes() as u64
    }
}

pub fn parse_riff_header(input: &[u8]) -> Result<u32, WavError> {
    if input.len() < RIFF_HEADER_BYTES {
        return Err(WavError::TruncatedRiffHeader);
    }
    if &input[0..4] != b"RIFF" {
        return Err(WavError::InvalidRiffMagic);
    }
    if &input[8..12] != b"WAVE" {
        return Err(WavError::InvalidWaveMagic);
    }
    Ok(u32::from_le_bytes([input[4], input[5], input[6], input[7]]))
}

/// `FORM` header of an AIFF or AIFC file: its size and whether it is AIFC.
pub fn parse_aiff_header(input: &[u8]) -> Result<(u32, bool), WavError> {
    if input.len() < RIFF_HEADER_BYTES {
        return Err(WavError::TruncatedRiffHeader);
    }
    if &input[0..4] != b"FORM" {
        return Err(WavError::InvalidRiffMagic);
    }
    let aifc = match &input[8..12] {
        b"AIFF" => false,
        b"AIFC" => true,
        _ => return Err(WavError::InvalidWaveMagic),
    };
    Ok((
        u32::from_be_bytes([input[4], input[5], input[6], input[7]]),
        aifc,
    ))
}

pub fn parse_chunk_header(input: &[u8]) -> Result<WavChunkHeader, WavError> {
    if input.len() < CHUNK_HEADER_BYTES {
        return Err(WavError::TruncatedChunkHeader);
    }
    Ok(WavChunkHeader {
        id: [input[0], input[1], input[2], input[3]],
        len: u32::from_le_bytes([input[4], input[5], input[6], input[7]]),
    })
}

/// An AIFF chunk header: the same as RIFF, with a big-endian length.
pub fn parse_aiff_chunk_header(input: &[u8]) -> Result<WavChunkHeader, WavError> {
    if input.len() < CHUNK_HEADER_BYTES {
        return Err(WavError::TruncatedChunkHeader);
    }
    Ok(WavChunkHeader {
        id: [input[0], input[1], input[2], input[3]],
        len: u32::from_be_bytes([input[4], input[5], input[6], input[7]]),
    })
}

/// A WAVE `fmt ` chunk: `PCM_FORMAT_BYTES` at least, `WAVE_FORMAT_BYTES` for
/// WAVE_FORMAT_EXTENSIBLE, whose whole sub-format GUID must be PCM's or IEEE float's.
pub fn parse_pcm16_format(input: &[u8]) -> Result<WavPcm16Format, WavError> {
    if input.len() < PCM_FORMAT_BYTES {
        return Err(WavError::TruncatedFormat);
    }

    let mut audio_format = u16::from_le_bytes([input[0], input[1]]);
    if audio_format == 0xfffe {
        let extensible = input
            .get(..WAVE_FORMAT_BYTES)
            .ok_or(WavError::TruncatedFormat)?;
        // cbSize: the 22 bytes after it hold the valid bits, the channel mask and the GUID.
        if u16::from_le_bytes([extensible[16], extensible[17]]) < 22 {
            return Err(WavError::TruncatedFormat);
        }
        if extensible[26..] != SUBFORMAT_GUID_TAIL {
            return Err(WavError::UnsupportedAudioFormat(0xfffe));
        }
        audio_format = u16::from_le_bytes([extensible[24], extensible[25]]);
    }
    let bits_per_sample = u16::from_le_bytes([input[14], input[15]]);
    let sample = match (audio_format, bits_per_sample) {
        (1, 16) => PcmSample::S16Le,
        (1, 24) => PcmSample::S24Le,
        (1, 32) => PcmSample::S32Le,
        (3, 32) => PcmSample::F32Le,
        (1 | 3, bits) => return Err(WavError::UnsupportedBitsPerSample(bits)),
        (format, _) => return Err(WavError::UnsupportedAudioFormat(format)),
    };

    let channels = u16::from_le_bytes([input[2], input[3]]);
    if channels != 1 && channels != 2 {
        return Err(WavError::UnsupportedChannels(channels));
    }
    let format = WavPcm16Format {
        channels,
        sample_rate_hz: u32::from_le_bytes([input[4], input[5], input[6], input[7]]),
        byte_rate: u32::from_le_bytes([input[8], input[9], input[10], input[11]]),
        block_align: u16::from_le_bytes([input[12], input[13]]),
        sample,
    };
    format.validate()?;
    Ok(format)
}

/// An AIFF `COMM` chunk (`AIFC_COMM_BYTES` for AIFC). AIFF has no byte rate
/// or block align of its own; both follow from the sample size.
pub fn parse_aiff_common(input: &[u8], aifc: bool) -> Result<WavPcm16Format, WavError> {
    let needed = if aifc {
        AIFC_COMM_BYTES
    } else {
        AIFF_COMM_BYTES
    };
    if input.len() < needed {
        return Err(WavError::TruncatedFormat);
    }
    let channels = u16::from_be_bytes([input[0], input[1]]);
    if channels != 1 && channels != 2 {
        return Err(WavError::UnsupportedChannels(channels));
    }
    let bits = u16::from_be_bytes([input[6], input[7]]);
    /// How an AIFC's compression type stores its samples.
    enum Coding {
        Big,
        Little,
        Float,
    }
    // The coding, and the sample size a type names itself (0: the size field says).
    let (coding, named_bits) = if aifc {
        match &input[18..22] {
            // Big-endian two's complement: `twos` is QuickTime's name for it, and
            // `in24`/`in32` name the size as well.
            b"NONE" | b"twos" => (Coding::Big, 0),
            b"in24" => (Coding::Big, 24),
            b"in32" => (Coding::Big, 32),
            b"sowt" => (Coding::Little, 0),
            b"fl32" | b"FL32" => (Coding::Float, 32),
            other => {
                return Err(WavError::UnsupportedCompression([
                    other[0], other[1], other[2], other[3],
                ]));
            }
        }
    } else {
        (Coding::Big, 0)
    };
    // A type that names its size and a size field that says otherwise contradict each
    // other: which one the file's samples follow is not known, so it is refused.
    if named_bits != 0 && bits != named_bits {
        return Err(WavError::UnsupportedBitsPerSample(bits));
    }
    let sample = match (bits.div_ceil(8), coding) {
        (2, Coding::Big) => PcmSample::S16Be,
        (3, Coding::Big) => PcmSample::S24Be,
        (4, Coding::Big) => PcmSample::S32Be,
        (2, Coding::Little) => PcmSample::S16Le,
        (3, Coding::Little) => PcmSample::S24Le,
        (4, Coding::Little) => PcmSample::S32Le,
        (4, Coding::Float) => PcmSample::F32Be,
        _ => return Err(WavError::UnsupportedBitsPerSample(bits)),
    };
    let rate = extended_rate(&input[8..18]).ok_or(WavError::InvalidSampleRate)?;
    let format = WavPcm16Format::new(channels, rate, sample);
    format.validate()?;
    Ok(format)
}

/// The frames `COMM` declares (`numSampleFrames`): `SSND` may run past them, padded to
/// a block size, and that padding is not sound.
pub fn parse_aiff_frames(input: &[u8]) -> Result<u32, WavError> {
    let frames = input.get(2..6).ok_or(WavError::TruncatedFormat)?;
    Ok(u32::from_be_bytes([
        frames[0], frames[1], frames[2], frames[3],
    ]))
}

/// The 80-bit IEEE extended sample rate of `COMM`, whole hertz only: a rate with a
/// fraction is refused. The format keeps its integer bit: a mantissa without it is not
/// normalized, and its value is not what the exponent says.
fn extended_rate(b: &[u8]) -> Option<u32> {
    let exponent = i32::from(u16::from_be_bytes([b[0] & 0x7f, b[1]])) - 16_383;
    if b[0] & 0x80 != 0 || b[2] & 0x80 == 0 || !(0..=31).contains(&exponent) {
        return None;
    }
    let mantissa = u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]);
    let fraction_bits = 63 - exponent as u32;
    if mantissa & ((1u64 << fraction_bits) - 1) != 0 {
        return None;
    }
    u32::try_from(mantissa >> fraction_bits).ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WavDecodeProgress {
    pub consumed_bytes: usize,
    pub produced_frames: usize,
    pub finished: bool,
}

/// Half-band low-pass for 2:1 decimation: 63 taps, Kaiser beta 8.5, unity
/// DC gain (the donor's `tools/audio/gen_decim2_table.py`). Flat within
/// 0.0005 dB up to 0.205 of the file rate (19.7 kHz at 96 kHz) and at least
/// 85 dB down from 0.295 of it, so nothing aliases into the audio band.
/// Only the centre and the odd taps are non-zero: h[1], h[3], ... h[31].
const HALF_BAND_CENTRE: f32 = 5.000049e-01;
const HALF_BAND_ODD: [f32; 16] = [
    3.1707436e-01,
    -1.0243911e-01,
    5.771896e-02,
    -3.7485015e-02,
    2.5636517e-02,
    -1.78089e-02,
    1.2326608e-02,
    -8.394517e-03,
    5.5685835e-03,
    -3.5643273e-03,
    2.1784266e-03,
    -1.2545136e-03,
    6.6790654e-04,
    -3.1868755e-04,
    1.282521e-04,
    -3.6987953e-05,
];
const HALF_BAND_HISTORY: usize = 64;
/// The centre tap is this many frames behind the newest.
const HALF_BAND_MIDDLE: usize = 2 * HALF_BAND_ODD.len() - 1;
/// Decoded (halved) frames the filter's 63 taps span.
pub(crate) const HALF_BAND_SETTLE_FRAMES: u32 = HALF_BAND_ODD.len() as u32 * 2;

#[derive(Clone, Copy)]
pub(crate) struct HalfBand {
    history: [[f32; 2]; HALF_BAND_HISTORY],
    newest: usize,
    odd: bool,
}

impl HalfBand {
    pub(crate) const SILENT: Self = Self {
        history: [[0.0; 2]; HALF_BAND_HISTORY],
        newest: 0,
        odd: false,
    };

    /// The next frame pushed is the first of a pair, as at the start of a stream: after a
    /// seek the pairs line up with even file frames again. The history stays, so the
    /// join is filtered like any other frame.
    pub(crate) fn realign(&mut self) {
        self.odd = false;
    }

    /// Halved frames the filter gives for `frames` more file frames.
    pub(crate) const fn halved_from(&self, frames: usize) -> usize {
        (frames + self.odd as usize) / 2
    }

    /// Takes file frames of interleaved 16-bit `pcm` (1 or 2 `channels`) from
    /// `*position` until the filter gives a halved frame, or `pcm` runs out; a frame
    /// left then waits in the filter for its pair. Only frames that are played (or
    /// skipped past) go in, so at a loop's end the history is the loop's own tail.
    pub(crate) fn next(
        &mut self,
        pcm: &[i16],
        position: &mut usize,
        channels: usize,
    ) -> Option<PcmFrame> {
        while *position < pcm.len() {
            let left = f32::from(pcm[*position]);
            let right = f32::from(pcm[*position + channels - 1]);
            *position += channels;
            if let Some([left, right]) = self.push([left, right]) {
                return Some(PcmFrame {
                    left: to_i16(left),
                    right: to_i16(right),
                });
            }
        }
        None
    }

    /// Takes one frame; gives one back for every second.
    fn push(&mut self, frame: [f32; 2]) -> Option<[f32; 2]> {
        let mask = HALF_BAND_HISTORY - 1;
        self.newest = (self.newest + 1) & mask;
        self.history[self.newest] = frame;
        self.odd = !self.odd;
        if self.odd {
            return None;
        }
        let centre = self.newest.wrapping_sub(HALF_BAND_MIDDLE) & mask;
        let mut out = self.history[centre].map(|sample| sample * HALF_BAND_CENTRE);
        for (k, tap) in HALF_BAND_ODD.iter().enumerate() {
            let a = self.history[centre.wrapping_sub(2 * k + 1) & mask];
            let b = self.history[(centre + 2 * k + 1) & mask];
            out[0] += tap * (a[0] + b[0]);
            out[1] += tap * (a[1] + b[1]);
        }
        Some(out)
    }
}

pub struct WavPcm16Decoder {
    format: WavPcm16Format,
    remaining_data_bytes: u64,
    carry: [u8; MAX_FRAME_BYTES],
    carry_len: u8,
    decoded_frames: u64,
    stages: [HalfBand; MAX_DECIMATION as usize],
}

impl WavPcm16Decoder {
    pub fn new(format: WavPcm16Format, data_bytes: u64) -> Result<Self, WavError> {
        format.validate()?;
        let mut decoder = Self {
            format,
            remaining_data_bytes: 0,
            carry: [0; MAX_FRAME_BYTES],
            carry_len: 0,
            decoded_frames: 0,
            stages: [HalfBand::SILENT; MAX_DECIMATION as usize],
        };
        decoder.restart(data_bytes)?;
        Ok(decoder)
    }

    /// Reads `data_bytes` more from a new place, as after a loop's wrap. The
    /// filter keeps its history, so the wrap is joined like any other frame.
    pub fn restart(&mut self, data_bytes: u64) -> Result<(), WavError> {
        let frame_bytes = self.format.frame_bytes();
        if !data_bytes.is_multiple_of(frame_bytes as u64) {
            return Err(WavError::DataMisaligned {
                data_bytes,
                block_align: frame_bytes as u16,
            });
        }
        self.remaining_data_bytes = data_bytes;
        self.carry_len = 0;
        Ok(())
    }

    pub const fn format(&self) -> WavPcm16Format {
        self.format
    }

    pub const fn remaining_data_bytes(&self) -> u64 {
        self.remaining_data_bytes
    }

    pub const fn decoded_frames(&self) -> u64 {
        self.decoded_frames
    }

    pub const fn is_finished(&self) -> bool {
        self.remaining_data_bytes == 0 && self.carry_len == 0
    }

    pub fn decode(&mut self, input: &[u8], output: &mut [PcmFrame]) -> WavDecodeProgress {
        if input.is_empty() || self.remaining_data_bytes == 0 || output.is_empty() {
            return WavDecodeProgress {
                consumed_bytes: 0,
                produced_frames: 0,
                finished: self.is_finished(),
            };
        }

        let frame_bytes = self.format.frame_bytes();
        let allowed = core::cmp::min(input.len() as u64, self.remaining_data_bytes) as usize;
        let mut consumed = 0usize;
        let mut produced = 0usize;

        if self.carry_len != 0 {
            let carry_len = self.carry_len as usize;
            let needed = frame_bytes - carry_len;
            let take = core::cmp::min(needed, allowed);
            self.carry[carry_len..carry_len + take].copy_from_slice(&input[..take]);
            self.carry_len += take as u8;
            consumed += take;

            if self.carry_len as usize == frame_bytes {
                let carry = self.carry;
                output[produced] = self.decode_frame(&carry[..frame_bytes]);
                produced += 1;
                self.carry_len = 0;
            } else {
                self.remaining_data_bytes -= consumed as u64;
                return WavDecodeProgress {
                    consumed_bytes: consumed,
                    produced_frames: produced,
                    finished: self.is_finished(),
                };
            }
        }

        while produced < output.len() && consumed + frame_bytes <= allowed {
            output[produced] = self.decode_frame(&input[consumed..consumed + frame_bytes]);
            consumed += frame_bytes;
            produced += 1;
        }

        if consumed < allowed && allowed - consumed < frame_bytes {
            let tail = allowed - consumed;
            debug_assert!(tail < frame_bytes);
            self.carry[..tail].copy_from_slice(&input[consumed..allowed]);
            self.carry_len = tail as u8;
            consumed = allowed;
        }

        self.remaining_data_bytes -= consumed as u64;
        self.decoded_frames = self.decoded_frames.saturating_add(produced as u64);

        WavDecodeProgress {
            consumed_bytes: consumed,
            produced_frames: produced,
            finished: self.is_finished(),
        }
    }

    /// One decoded frame from `frame_bytes`: one file frame, or two through
    /// the half-band filter.
    fn decode_frame(&mut self, bytes: &[u8]) -> PcmFrame {
        let format = self.format;
        let size = usize::from(format.sample.bytes());
        let stages = &mut self.stages[..format.decimation() as usize];
        let mut out = [0.0; 2];
        for file_frame in bytes.chunks_exact(usize::from(format.block_align)) {
            let left = format.sample.read(file_frame);
            let right = if format.channels == 1 {
                left
            } else {
                format.sample.read(&file_frame[size..])
            };
            let mut frame = Some([left, right]);
            for stage in stages.iter_mut() {
                frame = frame.and_then(|frame| stage.push(frame));
            }
            if let Some(frame) = frame {
                out = frame;
            }
        }
        PcmFrame {
            left: to_i16(out[0]),
            right: to_i16(out[1]),
        }
    }
}

/// Rounds to the nearest 16-bit sample; the saturating cast clamps.
fn to_i16(sample: f32) -> i16 {
    let rounded = if sample >= 0.0 {
        sample + 0.5
    } else {
        sample - 0.5
    };
    rounded as i16
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    fn fmt(channels: u16) -> [u8; PCM_FORMAT_BYTES] {
        let sample_rate = 48_000u32;
        let block_align = channels * 2;
        let byte_rate = sample_rate * u32::from(block_align);
        let mut bytes = [0u8; PCM_FORMAT_BYTES];
        bytes[0..2].copy_from_slice(&1u16.to_le_bytes());
        bytes[2..4].copy_from_slice(&channels.to_le_bytes());
        bytes[4..8].copy_from_slice(&sample_rate.to_le_bytes());
        bytes[8..12].copy_from_slice(&byte_rate.to_le_bytes());
        bytes[12..14].copy_from_slice(&block_align.to_le_bytes());
        bytes[14..16].copy_from_slice(&16u16.to_le_bytes());
        bytes
    }

    #[test]
    fn parses_riff_and_chunk_padding_without_allocation() {
        let mut riff = [0u8; RIFF_HEADER_BYTES];
        riff[0..4].copy_from_slice(b"RIFF");
        riff[4..8].copy_from_slice(&100u32.to_le_bytes());
        riff[8..12].copy_from_slice(b"WAVE");
        assert_eq!(parse_riff_header(&riff), Ok(100));

        let mut chunk = [0u8; CHUNK_HEADER_BYTES];
        chunk[0..4].copy_from_slice(b"JUNK");
        chunk[4..8].copy_from_slice(&5u32.to_le_bytes());
        let parsed = parse_chunk_header(&chunk).unwrap();
        assert_eq!(parsed.id, *b"JUNK");
        assert_eq!(parsed.padded_len(), 6);
    }

    #[test]
    fn validates_pcm16_mono_and_stereo_format_contract() {
        let mono = parse_pcm16_format(&fmt(1)).unwrap();
        assert_eq!(mono.channels, 1);
        assert_eq!(mono.block_align, 2);
        assert_eq!(mono.byte_rate, 96_000);

        let stereo = parse_pcm16_format(&fmt(2)).unwrap();
        assert_eq!(stereo.channels, 2);
        assert_eq!(stereo.block_align, 4);
        assert_eq!(stereo.byte_rate, 192_000);
    }

    #[test]
    fn rejects_compressed_and_8_bit_sources() {
        let mut bytes = fmt(2);
        bytes[0..2].copy_from_slice(&2u16.to_le_bytes());
        assert_eq!(
            parse_pcm16_format(&bytes),
            Err(WavError::UnsupportedAudioFormat(2))
        );

        let mut bytes = fmt(2);
        bytes[14..16].copy_from_slice(&8u16.to_le_bytes());
        assert_eq!(
            parse_pcm16_format(&bytes),
            Err(WavError::UnsupportedBitsPerSample(8))
        );

        let mut bytes = fmt(2);
        bytes[0..2].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(
            parse_pcm16_format(&bytes),
            Err(WavError::UnsupportedBitsPerSample(16))
        );
    }

    fn wave_format(tag: u16, channels: u16, rate: u32, bits: u16) -> [u8; WAVE_FORMAT_BYTES] {
        let block_align = channels * bits / 8;
        let mut bytes = [0u8; WAVE_FORMAT_BYTES];
        bytes[0..2].copy_from_slice(&tag.to_le_bytes());
        bytes[2..4].copy_from_slice(&channels.to_le_bytes());
        bytes[4..8].copy_from_slice(&rate.to_le_bytes());
        bytes[8..12].copy_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
        bytes[12..14].copy_from_slice(&block_align.to_le_bytes());
        bytes[14..16].copy_from_slice(&bits.to_le_bytes());
        if tag == 0xfffe {
            bytes[16..18].copy_from_slice(&22u16.to_le_bytes());
            bytes[18..20].copy_from_slice(&bits.to_le_bytes());
            bytes[26..40].copy_from_slice(&SUBFORMAT_GUID_TAIL);
        }
        bytes
    }

    fn decode_all(format: WavPcm16Format, source: &[u8]) -> std::vec::Vec<PcmFrame> {
        let descriptor = WavPcm16SourceDescriptor::new(format, 0, source.len() as u64).unwrap();
        let mut decoder = WavPcm16Decoder::new(format, descriptor.data_bytes).unwrap();
        let mut output = std::vec![PcmFrame::default(); descriptor.frame_count() as usize];
        // Odd-sized reads cross frames, as the file reads do.
        let mut at = 0;
        let mut produced = 0;
        while at < descriptor.data_bytes as usize {
            let end = (at + 7).min(descriptor.data_bytes as usize);
            let progress = decoder.decode(&source[at..end], &mut output[produced..]);
            at += progress.consumed_bytes;
            produced += progress.produced_frames;
        }
        assert!(decoder.is_finished());
        assert_eq!(produced, output.len());
        output
    }

    #[test]
    fn reads_24_and_32_bit_and_float_wav_rounded_to_16_bits() {
        let s24 = parse_pcm16_format(&wave_format(1, 2, 44_100, 24)).unwrap();
        assert_eq!(
            (s24.sample, s24.block_align, s24.rate_hz()),
            (PcmSample::S24Le, 6, 44_100)
        );
        // 0x123480 rounds up, -0x123480 rounds away from zero; full scale stays.
        let source = [
            0x80, 0x34, 0x12, 0x80, 0xcb, 0xed, 0xff, 0xff, 0x7f, 0x00, 0x00, 0x80,
        ];
        assert_eq!(
            decode_all(s24, &source),
            [
                PcmFrame {
                    left: 0x1235,
                    right: -0x1235
                },
                PcmFrame {
                    left: i16::MAX,
                    right: i16::MIN
                },
            ]
        );

        let s32 = parse_pcm16_format(&wave_format(1, 1, 48_000, 32)).unwrap();
        let source = 0x1234_7000i32.to_le_bytes();
        assert_eq!(
            decode_all(s32, &source),
            [PcmFrame {
                left: 0x1234,
                right: 0x1234
            }]
        );

        let float = parse_pcm16_format(&wave_format(3, 2, 48_000, 32)).unwrap();
        assert_eq!(float.sample, PcmSample::F32Le);
        let mut source = [0u8; 16];
        source[0..4].copy_from_slice(&0.5f32.to_le_bytes());
        source[4..8].copy_from_slice(&(-2.0f32).to_le_bytes());
        source[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        source[12..16].copy_from_slice(&(-1.0f32).to_le_bytes());
        assert_eq!(
            decode_all(float, &source),
            [
                PcmFrame {
                    left: 16_384,
                    right: i16::MIN
                },
                PcmFrame {
                    left: 0,
                    right: i16::MIN
                },
            ]
        );
    }

    #[test]
    fn reads_the_sub_format_of_wave_format_extensible() {
        let mut bytes = wave_format(0xfffe, 2, 48_000, 24);
        bytes[24..26].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(parse_pcm16_format(&bytes).unwrap().sample, PcmSample::S24Le);
        let mut float = wave_format(0xfffe, 2, 48_000, 32);
        float[24..26].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(parse_pcm16_format(&float).unwrap().sample, PcmSample::F32Le);
        for short in [PCM_FORMAT_BYTES, 26, WAVE_FORMAT_BYTES - 1] {
            assert_eq!(
                parse_pcm16_format(&bytes[..short]),
                Err(WavError::TruncatedFormat),
                "{short} bytes"
            );
        }
        let mut small = bytes;
        small[16..18].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(parse_pcm16_format(&small), Err(WavError::TruncatedFormat));
    }

    #[test]
    fn extensible_requires_the_whole_pcm_or_float_guid() {
        // From the review of main 2993aac: a GUID that starts as PCM's and is not.
        let mut bytes = wave_format(0xfffe, 2, 48_000, 24);
        bytes[24..26].copy_from_slice(&1u16.to_le_bytes());
        bytes[26..40].fill(0x55);
        assert_eq!(
            parse_pcm16_format(&bytes),
            Err(WavError::UnsupportedAudioFormat(0xfffe))
        );
        // Ambisonic B-format's PCM GUID differs from PCM's past its first bytes.
        let mut ambisonic = wave_format(0xfffe, 2, 48_000, 24);
        ambisonic[24..40].copy_from_slice(&[
            0x01, 0x00, 0x00, 0x00, 0x21, 0x07, 0xd3, 0x11, 0x86, 0x44, 0xc8, 0xc1, 0xca, 0x00,
            0x00, 0x00,
        ]);
        assert_eq!(
            parse_pcm16_format(&ambisonic),
            Err(WavError::UnsupportedAudioFormat(0xfffe))
        );
    }

    fn comm(channels: u16, bits: u16, rate: [u8; 10], compression: &[u8; 4]) -> [u8; 22] {
        let mut bytes = [0u8; AIFC_COMM_BYTES];
        bytes[0..2].copy_from_slice(&channels.to_be_bytes());
        bytes[2..6].copy_from_slice(&1000u32.to_be_bytes());
        bytes[6..8].copy_from_slice(&bits.to_be_bytes());
        bytes[8..18].copy_from_slice(&rate);
        bytes[18..22].copy_from_slice(compression);
        bytes
    }

    const AIFF_44100: [u8; 10] = [0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0];
    const AIFF_96000: [u8; 10] = [0x40, 0x0f, 0xbb, 0x80, 0, 0, 0, 0, 0, 0];

    #[test]
    fn reads_aiff_and_aifc_big_and_little_endian() {
        let mut header = [0u8; RIFF_HEADER_BYTES];
        header[0..4].copy_from_slice(b"FORM");
        header[4..8].copy_from_slice(&100u32.to_be_bytes());
        header[8..12].copy_from_slice(b"AIFC");
        assert_eq!(parse_aiff_header(&header), Ok((100, true)));
        let mut chunk = [0u8; CHUNK_HEADER_BYTES];
        chunk[0..4].copy_from_slice(b"SSND");
        chunk[4..8].copy_from_slice(&5u32.to_be_bytes());
        let chunk = parse_aiff_chunk_header(&chunk).unwrap();
        assert!(chunk.is_aiff_sound());
        assert_eq!(chunk.padded_len(), 6);

        let aiff =
            parse_aiff_common(&comm(2, 24, AIFF_44100, b"????")[..AIFF_COMM_BYTES], false).unwrap();
        assert_eq!(
            (aiff.sample, aiff.sample_rate_hz),
            (PcmSample::S24Be, 44_100)
        );
        let source = [0x12, 0x34, 0x80, 0xed, 0xcb, 0x80];
        assert_eq!(
            decode_all(aiff, &source),
            [PcmFrame {
                left: 0x1235,
                right: -0x1235
            }]
        );

        assert_eq!(
            parse_aiff_frames(&comm(2, 24, AIFF_44100, b"????")),
            Ok(1000)
        );
        assert_eq!(parse_aiff_frames(&[0; 5]), Err(WavError::TruncatedFormat));
        let sowt = parse_aiff_common(&comm(1, 16, AIFF_96000, b"sowt"), true).unwrap();
        assert_eq!((sowt.sample, sowt.rate_hz()), (PcmSample::S16Le, 48_000));
        assert_eq!(
            parse_aiff_common(&comm(2, 16, AIFF_44100, b"ima4"), true),
            Err(WavError::UnsupportedCompression(*b"ima4"))
        );
        assert_eq!(
            parse_aiff_common(&comm(2, 8, AIFF_44100, b"NONE"), true),
            Err(WavError::UnsupportedBitsPerSample(8))
        );
    }

    /// The AIFC types QuickTime and rekordbox write for uncompressed sound.
    #[test]
    fn reads_aifc_twos_in24_in32_and_fl32() {
        for (kind, bits, sample) in [
            (b"twos", 16, PcmSample::S16Be),
            (b"in24", 24, PcmSample::S24Be),
            (b"in32", 32, PcmSample::S32Be),
            (b"fl32", 32, PcmSample::F32Be),
            (b"FL32", 32, PcmSample::F32Be),
        ] {
            let format = parse_aiff_common(&comm(2, bits, AIFF_44100, kind), true).unwrap();
            assert_eq!(
                (format.sample, format.frame_bytes()),
                (sample, usize::from(bits / 4))
            );
        }
        // A type that names its size refuses a size field that says otherwise.
        for (kind, bits) in [
            (b"fl32", 16),
            (b"fl32", 25),
            (b"in24", 16),
            (b"in24", 20),
            (b"in32", 24),
            (b"in32", 31),
        ] {
            assert_eq!(
                parse_aiff_common(&comm(2, bits, AIFF_44100, kind), true),
                Err(WavError::UnsupportedBitsPerSample(bits)),
                "{kind:?} {bits}"
            );
        }
        // Types that name no size take it from the field: 20 bits in three bytes.
        let twenty = parse_aiff_common(&comm(2, 20, AIFF_44100, b"twos"), true).unwrap();
        assert_eq!(twenty.sample, PcmSample::S24Be);
        let float = parse_aiff_common(&comm(2, 32, AIFF_44100, b"fl32"), true).unwrap();
        let mut source = [0u8; 8];
        source[..4].copy_from_slice(&0.5f32.to_be_bytes());
        source[4..].copy_from_slice(&f32::NAN.to_be_bytes());
        assert_eq!(
            decode_all(float, &source),
            [PcmFrame {
                left: 16_384,
                right: 0
            }]
        );
    }

    #[test]
    fn an_unnormalized_sample_rate_is_refused() {
        let mut rate = AIFF_44100;
        rate[2] &= 0x7f;
        assert_eq!(
            parse_aiff_common(&comm(2, 16, rate, b"NONE"), true),
            Err(WavError::InvalidSampleRate)
        );
    }

    #[test]
    fn a_sample_rate_with_a_fraction_is_refused() {
        // 44 100.5 Hz: the bit below the units, in the first and the last mantissa byte.
        let mut half = AIFF_44100;
        half[2..10].copy_from_slice(&((44_100u64 << 1 | 1) << (63 - 16)).to_be_bytes());
        assert_eq!(
            parse_aiff_common(&comm(2, 16, half, b"NONE"), true),
            Err(WavError::InvalidSampleRate)
        );
        let mut low = AIFF_44100;
        low[9] = 1;
        assert_eq!(
            parse_aiff_common(&comm(2, 16, low, b"NONE"), true),
            Err(WavError::InvalidSampleRate)
        );
    }

    #[test]
    fn halves_96_khz_with_the_half_band_filter() {
        let format = WavPcm16Format::new(2, 96_000, PcmSample::S24Le);
        assert_eq!((format.frame_bytes(), format.rate_hz()), (12, 48_000));
        // An odd file frame at the end is left out.
        let descriptor = WavPcm16SourceDescriptor::new(format, 0, 6 * 2001).unwrap();
        assert_eq!(descriptor.frame_count(), 1000);

        // `cycles` per `period` frames; the phase is reduced exactly, as f32
        // loses it over a long tone.
        let tone = |cycles: usize, period: usize, frames: usize| -> std::vec::Vec<u8> {
            let mut bytes = std::vec::Vec::new();
            for n in 0..frames {
                let phase = (cycles * n % period) as f32 / period as f32;
                let x = 0.5 * (2.0 * core::f32::consts::PI * phase).sin();
                let v = (x * 8_388_607.0) as i32;
                for _ in 0..2 {
                    bytes.extend_from_slice(&v.to_le_bytes()[..3]);
                }
            }
            bytes
        };
        let peak = |frames: &[PcmFrame]| {
            frames[100..]
                .iter()
                .map(|frame| i32::from(frame.left).abs())
                .max()
                .unwrap()
        };
        // 1 kHz passes at the same level; 40 kHz would alias to 8 kHz and is gone.
        let pass = peak(&decode_all(format, &tone(1, 96, 4_000)));
        assert!((16_300..=16_400).contains(&pass), "{pass}");
        let stop = peak(&decode_all(format, &tone(5, 12, 4_000)));
        assert!(stop <= 2, "{stop}");

        assert_eq!(
            WavPcm16SourceDescriptor::new(WavPcm16Format::pcm16(2, 192_000), 0, 0).err(),
            Some(WavError::InvalidSampleRate)
        );
    }

    #[test]
    fn a_restart_keeps_the_filter_running() {
        let format = WavPcm16Format::new(1, 96_000, PcmSample::S16Le);
        let dc = [0x00u8, 0x10].repeat(200);
        let mut decoder = WavPcm16Decoder::new(format, dc.len() as u64).unwrap();
        let mut output = [PcmFrame::default(); 100];
        decoder.decode(&dc, &mut output);
        assert_eq!(output[99].left, 0x1000);
        // A loop's wrap: the next frames carry on from the history, no fade-in.
        decoder.restart(4).unwrap();
        decoder.decode(&dc[..4], &mut output[..1]);
        assert_eq!(output[0].left, 0x1000);
        assert_eq!(
            decoder.restart(2),
            Err(WavError::DataMisaligned {
                data_bytes: 2,
                block_align: 4,
            })
        );
    }

    #[test]
    fn decoder_preserves_stereo_samples_across_split_reads() {
        let format = parse_pcm16_format(&fmt(2)).unwrap();
        let source = [
            0x34, 0x12, 0xcc, 0xed, // 0x1234, -0x1234
            0x00, 0x80, 0xff, 0x7f, // -32768, 32767
        ];
        let mut decoder = WavPcm16Decoder::new(format, source.len() as u64).unwrap();
        let mut output = [PcmFrame::default(); 2];

        let first = decoder.decode(&source[..3], &mut output);
        assert_eq!(first.consumed_bytes, 3);
        assert_eq!(first.produced_frames, 0);

        let second = decoder.decode(&source[3..], &mut output);
        assert_eq!(second.consumed_bytes, 5);
        assert_eq!(second.produced_frames, 2);
        assert!(second.finished);
        assert_eq!(
            output,
            [
                PcmFrame {
                    left: 0x1234,
                    right: -0x1234,
                },
                PcmFrame {
                    left: i16::MIN,
                    right: i16::MAX,
                },
            ]
        );
    }

    #[test]
    fn decoder_duplicates_mono_into_canonical_stereo() {
        let format = parse_pcm16_format(&fmt(1)).unwrap();
        let source = [1, 0, 0xff, 0xff];
        let mut decoder = WavPcm16Decoder::new(format, source.len() as u64).unwrap();
        let mut output = [PcmFrame::default(); 2];

        let progress = decoder.decode(&source, &mut output);
        assert_eq!(progress.produced_frames, 2);
        assert!(progress.finished);
        assert_eq!(
            output,
            [
                PcmFrame { left: 1, right: 1 },
                PcmFrame {
                    left: -1,
                    right: -1
                },
            ]
        );
    }

    #[test]
    fn output_backpressure_leaves_unconsumed_input_with_no_hidden_allocation() {
        let format = parse_pcm16_format(&fmt(2)).unwrap();
        let source = [1, 0, 2, 0, 3, 0, 4, 0];
        let mut decoder = WavPcm16Decoder::new(format, source.len() as u64).unwrap();
        let mut one = [PcmFrame::default(); 1];

        let first = decoder.decode(&source, &mut one);
        assert_eq!(first.consumed_bytes, 4);
        assert_eq!(first.produced_frames, 1);
        assert!(!first.finished);

        let second = decoder.decode(&source[first.consumed_bytes..], &mut one);
        assert_eq!(second.consumed_bytes, 4);
        assert_eq!(second.produced_frames, 1);
        assert!(second.finished);
        assert_eq!(decoder.decoded_frames(), 2);
    }

    #[test]
    fn decoder_revalidates_public_format_values() {
        let mut invalid = parse_pcm16_format(&fmt(2)).unwrap();
        invalid.block_align = 0;
        assert_eq!(
            WavPcm16Decoder::new(invalid, 8).err(),
            Some(WavError::InvalidBlockAlign {
                expected: 4,
                actual: 0,
            })
        );
    }

    #[test]
    fn misaligned_data_chunk_fails_before_decode() {
        let format = parse_pcm16_format(&fmt(2)).unwrap();
        assert_eq!(
            WavPcm16Decoder::new(format, 5).err(),
            Some(WavError::DataMisaligned {
                data_bytes: 5,
                block_align: 4,
            })
        );
    }
}

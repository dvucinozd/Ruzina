# Synthetic codec fixtures (CC0)

All audio here is a generated chirp/sine sum or an integer boundary pattern.
No third-party recordings are included. `generate.py` reproduces the fixtures;
the retained baseline used Python 3 and Ubuntu FFmpeg 6.1.1 with libmp3lame.
Encoder versions can change compressed bytes and decoded golden PCM, so changing
the fixtures requires deliberate review.

WAV sources contain 12,000 frames. MP3 fixtures cover 48 kHz CBR stereo, 44.1 kHz
VBR stereo, 22.05 kHz mono, and CBR without Xing length/gapless metadata. An eight-second CBR stream exercises late loop checkpoints and recent seek restoration. Two eight-second
44.1 kHz VBR streams (`long-vbr*.mp3`, alternating tone and seeded noise so frame
sizes vary, with and without the Xing/LAME frame, both behind FFmpeg's ID3v2 tag)
exercise RP-08 indexed cold seeks and scanned duration. They were added by
`long_vbr()` alone, so the older fixtures kept their bytes. Native
FLAC covers 16-bit stereo/mono, 24-bit 96 kHz stereo (9,216-frame blocks), and a
hand-built 32-bit VERBATIM stereo frame with valid header/frame CRCs. `hires.flac`
(added by `hires()` alone) is 50 ms of 16-bit 96 kHz stereo: 1 kHz on the left, 30 kHz
on the right, both stopping at 31 ms. The deck halves 96 kHz FLAC, so the first must pass and the second must
be filtered out.

`*-reference.pcm` is independently decoded signed PCM16 stereo from FFmpeg.
Mono is duplicated at unity explicitly; FFmpeg's automatic stereo upmix would
attenuate it. MP3 tests require matching frame count, >70 dB SNR and at most 16
sample units of decoder difference. FLAC16 matches source PCM exactly. Deeper
FLAC conversions permit one PCM16 unit for rounding differences. `deep.flac` is halved
to 48 kHz and compared with `stereo.wav`, 15 frames late.

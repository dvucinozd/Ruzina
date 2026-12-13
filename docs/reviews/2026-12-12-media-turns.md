# USB media errors and cover scheduling · 2026-12-12

This follows [the earlier LOAD measurements](2026-12-07-load-turns.md). Those timings apply to the older image. The changes here have host coverage; the board checks on s293 are [at the end](#on-the-board-s293-2026-12-13).

## R7 · Each source owns its status

The Library and Web Remote use the same per-source state. Initial absence, reading, ready, unsupported volume, catalog failure, read failure and removal are distinct. A mount or catalog error ends the reading indication. Only a live binding may publish import results. The C owner can also report a failed device before Rust receives a binding. A new session starts fresh.

The regression uses simulated blocks. It goes from an invalid volume to exFAT without a valid export and then to a valid catalog. It also checks the other source's playback flag. This establishes state isolation only. Real continuous audio during replacement still needs a listening check.

## R8 · Artwork follows audio

- Each source has separate foreground and artwork request slots. The worker takes foreground first and runs one physical transfer at a time. A transfer already in progress can delay a later foreground request.
- After the decoder turns the producer can poll one cover job across both decks. It checks the current lease and track serial. Cancellation removes queued work and waits for the worker to return an active buffer before discarding it. The producer continues serving audio during that wait.
- A playing deck below 250 ms of pitch-adjusted PCM supply defers the next poll. Paused decks do not gate artwork. The threshold is an initial engineering choice. Sustained low supply can leave the artwork blank.
- The separate exFAT cursor uses eight 8 KiB cache lines. JPEG payload reads yield between 4 KiB chunks. The filesystem may fetch a full cache line. Neither chunk size nor the cooperative time slice guarantees a maximum wall time. One compressed file can occupy up to 64 KiB in addition to the cache and cursor overhead. The medium JPEG is tried first, then the original. Decoding stays on the cover task.

## Reading a future capture

Record the exact image hash, flags, media, tracks, pitch, Master Tempo and duration. Compare identical workloads. Keep the first window separate from steady playback.

| Signal | Interpretation |
| --- | --- |
| rust_load event 13 / producer_stats max_gap_us | Largest interval between starts of producer turns in a 1,024-turn window |
| rust_load event 70, UAC profiling only | Nearest-rank p99 in microseconds for the same window. The first window has 1,023 intervals. The eleventh largest interval gives p99 in either case. This measures the shared producer loop, not each deck individually. |
| rust_load event 71, UAC profiling only | Reserved LOAD processing through successful handoff of the result, including failure results. Bits 24 and above identify the zero-based deck. Low 24 bits hold elapsed microseconds capped at 16,777,215. Excludes queueing before pickup and time to audible output. |
| rust_load event 66 | Cover job elapsed time including waits after job creation. The high byte identifies the source. It excludes waiting before creation and JPEG decoding. |
| producer_water and deck_mix_stats | Compare per-deck low_us, underrun counter changes and buffered frames. Check log_drops and USB errors before interpreting a run. |

For a later hardware session, exercise a bad volume, a missing catalog and a valid replacement in the same socket while the other deck plays. Then compare two-stick playback with Master Tempo, repeated LOADs, missing artwork and rapid track replacement. Check serial-correct covers, continuous audio, memory headroom and the timing signals above. Record any audible defects even when counters stay flat.

## On the board (s293, 2026-12-13)

s293 (app `e42b2c34…`) is all of main `01accdaa`: R1 to R8 and the split render path. It came through the Web Remote into ota_0 and was kept. Both sticks were in, USB 1 with 17 tracks and USB 2 with 189, and the FLX4 was on. Nothing here ran Master Tempo, and events 70 and 71 are not in this image (UAC profiling only).

Through the Web Remote, with nothing playing:

- One track from USB 2 onto each deck: both READY, both covers decoded (event 68: 385 and 344 ms on the cover task), cover jobs 58 and 86 ms (event 66).
- A Hot Cue or a seek with a stale load generation got 409 "Deck track changed", and no cue was set. A seek with the current generation moved the deck.

The owner at the board, "sve radi":

- A LOAD from the screen took the track at the first press.
- A track from USB 2 loaded onto deck 2 while deck 1 played: cover job 123 ms, decode 538 ms, no break in the sound.
- USB 1 pulled out and put back while both decks played from USB 2: they played on, and USB 1 was read again in about 7 s with its 17 tracks. USB 2 pulled out: deck 2, which played from it, ended; deck 1, on USB 1, played on, and USB 2 came back with its 189 tracks.
- A LOAD onto a playing deck was refused twice: LOAD LOCK is on.
- A Hot Cue set on deck 1 while it played waited in memory while a deck played. Once no deck played, two banks reached flash (event 17: 16.6 and 15.2 ms). The same track loaded again onto deck 1 lit pad 1, and the pad jumped to the cue.

0/0 underruns the whole time, longest fill 2934 µs, no panic. The one error line came from the USB host when USB 1 was pulled out: `EXT_PORT: Port1 enabled, but doesn't have a device`.

Not shown on the board: the CHECK VOLUME, CATALOG ERROR and STICK FAILED messages (no bad volume or broken export was tried); R1's exact case, a save still pending while the same deck reloads (here the save came first); a memory cue STORE (it leaves no log line). Logs: `s293-web-checks/run-1.log` and `s293-owner-checks/run-1.log` in `D:\BoardEvidence\JC1060-20261030-COM3`.

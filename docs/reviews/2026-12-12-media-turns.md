# USB media errors and cover scheduling · 2026-12-12

This follows [the earlier LOAD measurements](2026-12-07-load-turns.md). Those timings apply to the older image. The changes here have host coverage. Target timing, playback and hot-plug checks are pending.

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

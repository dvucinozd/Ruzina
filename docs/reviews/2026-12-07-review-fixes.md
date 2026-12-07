# Fixes from the outside review of main `5a592f4`

Dated 2026-12-07. Board: the owner's JC1060, the FLX4 and two sticks on a powered hub on
the HS port. Logs in `D:\BoardEvidence\JC1060-20261030-COM3`.

An outside review of main `5a592f4` (2026-12-07) listed ten findings. All ten held in the
code. Most need a stick pulled out at one exact moment, or a narrow timing window, so three
are rated P2 here (1, 4, 7) and the rest P3. They are fixed in four pull requests, by area.

| PR | Findings | Area |
|---|---|---|
| A, #219 | 1, 2, 5 | The decks' transport and the sticks' sessions |
| B, #220 | 3, 4, 6, 10 | The Library's playlists and the Web Remote's catalog over a stick's life |
| C, #221 | 7 | The Hot Cue journal opened again after a flash fault |
| D, #222 | 8, 9 | A tap on the overview names its track and reaches any length |

All four were merged on 2026-12-07; main `ce462a1` has them all.

## PR A: the transport and the sticks' sessions

| Finding | What went wrong | The fix |
|---|---|---|
| 1 | A load from USB 2 onto a deck playing a USB 1 track: USB 2 pulled before the producer took the load stopped and emptied the deck | The engine takes the load's permit back with `DeckLoadGate::withdraw`, which says whether the producer had begun the replacement. Before it, the deck's own track plays on, and the producer's claim fails, so it keeps that track open. After it, the old track is closed and the deck empties, as before |
| 2 | A stick gone and a new session of its slot published before the engine ran again: the engine never saw the old session end, and a late result of the old load left the deck refusing every next LOAD | A new lease of a slot ends the old one in the engine like a revoke (`media_gone`), and a result of an older session of its stick ends its own pending load |
| 5 | A stick pulled while its import finished: the client task could make the ended session live again after its owner's revoke | The owner now ends the read queue before the revoke, and the client checks the queue after making the session live (`Ready::go_live`), taking it back if the queue ended. Either the client sees the end, or the revoke follows the activation |

Tests: `a_withdrawn_permit_says_whether_the_old_session_survived` (ruzina-deck);
`a_stick_pulled_during_a_load_from_it_leaves_the_track_from_the_other_stick_playing` (both
stick orders, before and after the replacement began),
`a_new_session_seen_before_the_old_one_ended_frees_the_deck_for_the_next_load`, and the
USB 2 import test going live and then gone before going live.

On the board: s278 (app `b787729a…`, `6af0e5b`), sent from the Web Remote and kept, log
`s278-check-3`. Deck 1 played a USB 1 track, LOAD LOCK off. A LOAD of a USB 2 track onto
deck 1, with USB 2 pulled during it: the preparation had finished (64 ms), so the
replacement had begun. The stick failed its next read, the load failed, and deck 1
emptied as designed, along with deck 2's USB 2 track. USB 2 back in, the next LOAD onto
deck 1 went through at once, with no refused loads. Underruns 0/0 for the whole capture.
The window before the replacement (the preparation, about 60 ms) is too short to hit by
hand; the engine tests cover it. Before that, a USB 2 track on the empty deck 2, with
USB 2 pulled after the load finished, emptied deck 2 while deck 1 played on.

## PR B: the Library's playlists and the Web Remote's catalog over a stick's life

| Finding | What went wrong | The fix |
|---|---|---|
| 3 | Each playlist tree published stayed in memory until a restart, so putting sticks back again and again used up memory | Readers go through `deck_view::with_shelf`, which counts them in and out. A tree taken down waits in `RETIRED` until a moment with no read in, and the client task frees it at its next turn (`reclaim_shelves`), never the engine or the screen |
| 4 | A stick with no playlists, after one with them, still showed the old stick's playlists, and their rows named tracks of the new catalog | The tree is published as an `Option`: a stick gone (`withdraw_library`) and a catalog with no playlists both take the last tree down |
| 6 | A stick pulled out was listed on the Web Remote as an empty catalog with a fresh revision, so the page could not tell it from an empty export | A stick gone empties the screen's list only (`withdraw_library`). The page keeps the revoke's answer: no revision, the list 503, until the next stick is read |
| 10 | Web Settings counted USB 1's tracks only, and read its state from USB 1 | `/api/settings` carries `sticks: [{tracks, media}, …]` for USB 1 and USB 2, and the page shows a line for each: the tracks, READING… while a stick in is read (`media_signal::attached`), or NO STICK |

Tests: `a_stick_with_no_playlists_after_one_with_them_shows_none`,
`a_tree_taken_down_is_freed_once_no_read_holds_it` (deck_view);
`a_stick_pulled_out_has_no_list_until_the_next_is_read`,
`the_settings_page_shows_each_stick` (web_remote); the Settings JSON (ruzina-web) and the
page's USB 1 and USB 2 lines (`app.test.cjs`).

On the board: s281 (app `57e6c91f…`), PRs #220, #221 and #222 merged locally, in slot
ota_0. Web Settings showed a line for USB 1 and for USB 2. USB 2 pulled out three times
while a USB 1 track was loaded: each time the Library and the web lost USB 2's list and
NO STICK showed, and USB 2 back showed READING… and then its tracks. Free PSRAM went to
15 540 268 with USB 2 out and back to 13 076 564 with it in, the same each time, so the old
trees are freed. Underruns 0/0.

## PR C: the Hot Cue journal opens again after a fault

| Finding | What went wrong | The fix |
|---|---|---|
| 7 | Since the client task became one task for the whole run, the journal was opened once before its loop. A failed read, write or spare erase turned it off until the next boot, so every bank set after that stayed in RAM only and was lost at the restart | The client task opens the journal again (`JournalRetry`). It waits until no deck plays, because the journal's first use reads flash. The first opening comes 30 s after the fault, and each later fault doubles the wait (60, 120, 240, 480 s), up to five openings. A bank saved resets the count. Each opening logs event 69 with its number, and the engine then offers the banks it kept. A fault that stays leaves the banks in RAM, where a reload in this session still finds them |

Test: `a_failed_journal_opens_again_a_few_times_further_apart_while_no_deck_plays`
(sticks).

On the board: s281 (app `57e6c91f…`), PRs #220, #221 and #222 merged locally, in slot
ota_0. A Hot Cue set while a deck played was saved once both decks stopped (event 17), with
no 18 or 69. Underruns 0/0.

## PR D: a tap on the overview names its track and reaches any length

| Finding | What went wrong | The fix |
|---|---|---|
| 8 | A tap on a deck's overview went to the USB task as milliseconds alone. Had the deck taken another track before the tap was handled, the old track's position moved the new one | The screen records the serial of the track it shows on each deck (`deck_view::show_track`), and the tap carries its low 13 bits (`overview_tap`). The USB task finds the position only while the deck's last published track still has that serial (`tap_position`). A tap on a track replaced since does nothing |
| 9 | The tap's milliseconds had 23 bits in the touch queue's word, so nothing past 2 h 19 min 48 s could be reached on a longer recording | The tap carries a 16-bit share of the track instead, and the USB task turns it into milliseconds with the track's own length. On a 3-hour recording one step of the share is 165 ms, and the end is reached |

Tests: `a_tap_on_the_overview_names_a_position_in_the_track_shown`,
`a_tap_on_a_track_replaced_since_does_nothing`,
`a_tap_reaches_the_end_of_a_three_hour_recording` (deck_view).

What stays: the screen shows a new track a moment before the engine takes its load. A tap
in that moment would move the old track. A tap needs the new view drawn and a finger on
it, which takes longer than the engine's next turn.

On the board: s281 (app `57e6c91f…`), PRs #220, #221 and #222 merged locally, in slot
ota_0. A tap on each deck's overview moved its track to the place tapped. Underruns 0/0.

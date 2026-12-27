use super::*;

#[test]
fn texts_read_like_the_deck_panel() {
    assert_eq!(clock(0), "00:00");
    assert_eq!(clock(61_999), "01:01");
    assert_eq!(clock(3_723_000), "1:02:03");
    assert_eq!(remaining(1_000, 182_400), "-03:02");
    assert_eq!(remaining(182_400, 182_400), "-00:00");
    assert_eq!(remaining(200_000, 182_400), "-00:00");
    assert_eq!(pitch(0), "+0.00%");
    assert_eq!(pitch(156), "+1.56%");
    assert_eq!(pitch(-1_000), "-10.00%");
    assert_eq!(bpm(12_800, 0), "128.00");
    assert_eq!(bpm(12_800, 156), "130.00");
    assert_eq!(bpm(12_000, -1_000), "108.00");
    assert_eq!(bpm(0, 0), "--.--");
}

#[test]
fn the_fx_word_round_trips() {
    for effect in 0..4 {
        for beat in 0..5 {
            let fx = FxSnapshot {
                effect,
                beat,
                target: 2,
                depth: 127,
                on: true,
            };
            assert_eq!(FxSnapshot::unpack(fx.pack()), fx);
        }
    }
    let fx = FxSnapshot {
        depth: 64,
        ..FxSnapshot::default()
    };
    assert_eq!(fx.depth_percent(), 50);
    assert_eq!(fx.effect_name(), "FILTER");
    assert_eq!(FxSnapshot { beat: 2, ..fx }.beat_name(), "1");
}

#[test]
fn the_browse_knob_steps_the_zoom_through_the_donors_beats() {
    // The zoom is shared: the engine's Shift + browse test moves it too.
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(window_ms(12_000), 8_000, "16 beats at 120 BPM by default");
    zoom_by(-1);
    assert_eq!(window_ms(12_000), 6_000);
    zoom_by(-10);
    assert_eq!(window_ms(12_000), 1_000, "2 beats at the closest");
    assert_eq!(window_ms(0), 1_000, "500 ms beats without a tempo");
    assert_eq!(window_ms(30_000), 500, "at least 0.5 s");
    zoom_by(10);
    assert_eq!(window_ms(12_000), 16_000, "32 beats at the widest");
    assert_eq!(window_ms(6_000), 30_000, "at most 30 s");
    assert_eq!(window_ms(1), 30_000);
    zoom_by(-1);
    assert_eq!(window_ms(12_000), 12_000);
    zoom_by(-1);
    assert_eq!(window_ms(12_000), 8_000);
}

#[test]
fn the_meter_reads_the_loudest_peak_since_it_last_looked() {
    let peaks = Peaks::new();
    peaks.add([0, 1_000]);
    peaks.add([200, 23_197]);
    peaks.add([0, 500]);
    assert_eq!(peaks.take(1), 23_197);
    assert_eq!(peaks.take(1), 0);
    assert_eq!(peaks.take(0), 200);
    assert_eq!(meter_segments(0), 0);
    assert_eq!(meter_segments(327), 0, "below -40 dBFS");
    assert_eq!(meter_segments(328), 1);
    assert_eq!(meter_segments(11_627), 7, "-9 dBFS: all green");
    assert_eq!(meter_segments(23_197), 9, "-3 dBFS: the amber");
    assert_eq!(meter_segments(30_934), 10, "-0.5 dBFS: red");
    assert_eq!(meter_segments(u32::from(u16::MAX)), 10);
}

#[test]
fn the_controller_meter_rises_at_once_and_falls_by_steps() {
    assert_eq!(meter_led(0, 32_767), 126);
    assert_eq!(meter_led(0, u32::from(u16::MAX)), 127, "clipped at the top");
    assert_eq!(meter_led(0, 16_384), 63, "-6 dBFS: half way");
    assert_eq!(meter_led(100, 0), 88, "falls 12 an update");
    assert_eq!(meter_led(100, 16_384), 88);
    assert_eq!(meter_led(60, 16_384), 63, "a louder peak wins");
    assert_eq!(meter_led(5, 0), 0);
}

#[test]
fn a_held_cue_or_pad_keeps_a_slot_for_its_release() {
    let queue = TouchQueue::new();
    let pad = |pad, down| TouchControl::HotCue {
        pad,
        delete: false,
        down,
        serial: 0,
    };
    assert!(queue.push(0, TouchControl::Cue(true)));
    assert!(queue.push(1, pad(7, true)));
    // Anything else fills the queue only up to the two held releases.
    let mut pushed = 2;
    while queue.push(0, TouchControl::Play) {
        pushed += 1;
    }
    assert_eq!(pushed, TOUCH_SLOTS - 2);
    assert!(!queue.push(0, pad(0, true)), "no slot for its release");
    // The releases still go in, and fill the queue.
    assert!(queue.push(1, pad(7, false)));
    assert!(queue.push(0, TouchControl::Cue(false)));
    assert!(!queue.push(0, TouchControl::Play));
    // The USB task gets each press and its release.
    assert_eq!(queue.pop(), Some((0, TouchControl::Cue(true))));
    assert_eq!(queue.pop(), Some((1, pad(7, true))));
    for _ in 2..TOUCH_SLOTS - 2 {
        assert_eq!(queue.pop(), Some((0, TouchControl::Play)));
    }
    assert_eq!(queue.pop(), Some((1, pad(7, false))));
    assert_eq!(queue.pop(), Some((0, TouchControl::Cue(false))));
    assert_eq!(queue.pop(), None);
    // With nothing held, the whole queue is free again.
    for _ in 0..TOUCH_SLOTS {
        assert!(queue.push(0, TouchControl::Play));
    }
}

#[test]
fn touches_reach_the_usb_task_in_order_and_a_full_queue_drops_the_newest() {
    let queue = TouchQueue::new();
    assert!(queue.push(0, TouchControl::Play));
    assert!(queue.push(1, TouchControl::Cue(true)));
    assert!(queue.push(1, TouchControl::Cue(false)));
    assert_eq!(queue.pop(), Some((0, TouchControl::Play)));
    assert_eq!(queue.pop(), Some((1, TouchControl::Cue(true))));
    assert_eq!(queue.pop(), Some((1, TouchControl::Cue(false))));
    assert!(queue.push(0, TouchControl::LibraryOpen));
    assert!(queue.push(0, TouchControl::LibraryPlaylists));
    assert_eq!(queue.pop(), Some((0, TouchControl::LibraryOpen)));
    assert_eq!(queue.pop(), Some((0, TouchControl::LibraryPlaylists)));
    let memory = |n, shown| TouchControl::Memory { n, shown };
    assert!(queue.push(1, memory(0, 1)));
    assert!(queue.push(0, memory(15, memory_key(0x1fff, 62))));
    assert_eq!(queue.pop(), Some((1, memory(0, 1))));
    assert_eq!(queue.pop(), Some((0, memory(15, memory_key(0x1fff, 62)))));
    // The MEMORY list's edits ride the same bit, with their kind beside it.
    for control in [
        TouchControl::MemoryStore { shown: 0 },
        TouchControl::MemoryStore {
            shown: MEMORY_KEY_MASK,
        },
        TouchControl::MemoryDelete { row: 0, shown: 5 },
        TouchControl::MemoryDelete {
            row: 15,
            shown: memory_key(0x1fff, 63),
        },
        TouchControl::MemoryReset {
            shown: memory_key(8_193, 2),
        },
    ] {
        assert!(queue.push(1, control));
        assert_eq!(queue.pop(), Some((1, control)));
    }
    assert!(queue.push(0, TouchControl::LibraryStick(1)));
    assert!(queue.push(0, TouchControl::LibraryStick(0)));
    assert_eq!(queue.pop(), Some((0, TouchControl::LibraryStick(1))));
    assert_eq!(queue.pop(), Some((0, TouchControl::LibraryStick(0))));
    assert_eq!(queue.pop(), None);
    for _ in 0..TOUCH_SLOTS {
        assert!(queue.push(0, TouchControl::Play));
    }
    assert!(!queue.push(1, TouchControl::Play), "full");
    assert_eq!(queue.pop(), Some((0, TouchControl::Play)));
    // A press needs a slot for its release too, so the last slot takes only a request
    // that holds nothing; the release of a dropped press is dropped with it.
    assert!(!queue.push(1, TouchControl::Cue(true)));
    assert!(
        !queue.push(1, TouchControl::Cue(false)),
        "its press was dropped"
    );
    assert!(queue.push(1, TouchControl::Play));
    while queue.pop().is_some() {}
    let track = TouchControl::Load(ShownLoad {
        stick: 0,
        revision: u32::MAX,
        row: Row::Track(17),
    });
    let folder = TouchControl::Load(ShownLoad {
        stick: 1,
        revision: 42,
        row: Row::Node(65537),
    });
    for _ in 0..TOUCH_SLOTS {
        assert!(queue.push(1, track));
        assert!(queue.push(0, folder));
        assert_eq!(queue.pop(), Some((1, track)));
        assert_eq!(queue.pop(), Some((0, folder)));
    }
    assert!(queue.push(0, TouchControl::MasterTempo));
    assert_eq!(queue.pop(), Some((0, TouchControl::MasterTempo)));
    for fx in [
        FxTouch::Effect(3),
        FxTouch::Beat(4),
        FxTouch::Target(2),
        FxTouch::Depth(127),
        FxTouch::Depth(0),
        FxTouch::On,
    ] {
        assert!(queue.push(1, TouchControl::Fx(fx)));
        assert_eq!(queue.pop(), Some((1, TouchControl::Fx(fx))));
    }
    for (pad, delete, down, serial) in [
        (0, false, true, 0),
        (0, false, false, 1),
        (7, true, true, 0x1fff),
        (7, true, false, 4_097),
        (5, true, true, 8_191),
    ] {
        let control = TouchControl::HotCue {
            pad,
            delete,
            down,
            serial,
        };
        assert!(queue.push(0, control));
        assert_eq!(queue.pop(), Some((0, control)));
    }
}

#[test]
fn the_settings_page_gets_the_mix_figures() {
    publish_stats([1, 2, 3, 4, 5, 6, 7, 8]);
    let read: [u32; 8] = core::array::from_fn(|i| STATS[i].load(Ordering::Relaxed));
    assert_eq!(read, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn the_library_selection_stays_within_the_list() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let row = |title: &str| LibraryRow {
        title: title.into(),
        ..LibraryRow::default()
    };
    publish_library(0, std::vec![row("a"), row("b"), row("c")]);
    assert_eq!(take_library(0).map(|library| library.rows.len()), Some(3));
    assert!(take_library(0).is_none());
    select(0);
    browse(1);
    assert_eq!(selected(), Some(1));
    browse(SHIFT_BROWSE_ROWS);
    assert_eq!(selected(), Some(2), "stops at the last");
    browse(-SHIFT_BROWSE_ROWS);
    assert_eq!(selected(), Some(0), "stops at the first");
    select(9);
    assert_eq!(selected(), Some(2));
    publish_library(0, std::vec![row("a")]);
    assert_eq!(selected(), Some(0), "a shorter list keeps it inside");
    publish_library(0, std::vec::Vec::new());
    assert_eq!(selected(), None);
}

#[test]
fn the_browse_knob_and_load_follow_the_sorted_filtered_view() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    publish_library(0, std::vec![LibraryRow::default(); 4]);
    // The page shows tracks 3 and 1, in that order.
    publish_view(0, Level::All, Some(&[3, 1]), 0);
    assert_eq!(level_len(Level::All), 2);
    assert_eq!(base_len(Level::All), 4);
    assert_eq!(row_at(Level::All, 0), Some(Row::Track(3)));
    assert_eq!(row_at(Level::All, 1), Some(Row::Track(1)));
    assert_eq!(row_at(Level::All, 2), None);
    select(0);
    browse(5);
    assert_eq!(selected(), Some(1), "the knob stops at the view's last row");
    assert_eq!(
        selected_row(),
        Some(Row::Track(1)),
        "LOAD takes the row shown"
    );
    // A view of another level leaves this one as it is.
    publish_view(0, Level::Top, Some(&[0]), 0);
    assert_eq!(level_len(Level::All), 4);
    assert_eq!(row_at(Level::All, 3), Some(Row::Track(3)));
    publish_view(0, Level::All, None, 0);
    assert_eq!(level_len(Level::All), 4);
    publish_library(0, std::vec::Vec::new());
}

#[test]
fn load_reads_a_new_view_with_its_own_selection_and_waits_out_a_write() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    publish_library(0, std::vec![LibraryRow::default(); 4]);
    publish_view(0, Level::All, Some(&[3, 1]), 1);
    assert_eq!(selected_row(), Some(Row::Track(1)));
    // The list is sorted again: track 1 is now first, and the selection comes with it.
    publish_view(0, Level::All, Some(&[1, 2, 3]), 0);
    assert_eq!(selected_row(), Some(Row::Track(1)));
    // While the screen task writes the view, nothing is selected: the catalog's own
    // order would put another track under the selection.
    VIEW_SEQUENCE.fetch_add(1, Ordering::AcqRel);
    assert_eq!(selected_row(), None);
    assert_eq!(row_at(Level::All, 0), None);
    assert_eq!(level_len(Level::All), 0);
    VIEW_SEQUENCE.fetch_add(1, Ordering::AcqRel);
    assert_eq!(selected_row(), Some(Row::Track(1)));
    publish_view(0, Level::All, None, 2);
    assert_eq!(selected_row(), Some(Row::Track(2)));
    publish_library(0, std::vec::Vec::new());
}

#[test]
fn the_library_shows_one_stick_and_its_view_and_playlists_stay_its_own() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    clear_shelf();
    publish_library(0, std::vec![LibraryRow::default(); 4]);
    publish_library(1, std::vec![LibraryRow::default(); 2]);
    assert_eq!(take_library(1).map(|library| library.rows.len()), Some(2));
    assert_eq!(take_library(0).map(|library| library.rows.len()), Some(4));
    assert_eq!(library_len(0), 4, "USB 1's count");
    assert_eq!(library_len(1), 2, "USB 2's count");
    // USB 1's sorted view, its third row selected.
    publish_view(0, Level::All, Some(&[3, 1, 0]), 2);
    assert_eq!(selected_row(), Some(Row::Track(0)));
    show_stick(1);
    assert_eq!(stick(), 1);
    assert_eq!(level(), Level::All);
    // USB 1's view is not USB 2's: USB 2's two tracks in their own order.
    assert_eq!(level_len(Level::All), 2);
    assert_eq!(selected_row(), Some(Row::Track(0)), "from the top");
    // A view the screen task built for USB 1 before the switch, published after it,
    // moves neither USB 2's list nor its selection.
    publish_view(0, Level::All, Some(&[1, 0, 3]), 1);
    assert_eq!(level_len(Level::All), 2);
    assert_eq!(selected_row(), Some(Row::Track(0)));
    browse(5);
    assert_eq!(selected_row(), Some(Row::Track(1)));
    // USB 1's playlists come in: USB 2's Library stays where it is, with none.
    publish_shelf(0, Some(shelf_fixture()));
    assert_eq!(level(), Level::All);
    assert!(with_shelf(|shelf| shelf.is_none()));
    assert!(!back(), "USB 2 has no playlists");
    show_stick(1);
    assert_eq!(
        selected(),
        Some(1),
        "showing the stick shown changes nothing"
    );
    show_stick(0);
    assert_eq!(stick(), 0);
    assert!(with_shelf(|shelf| shelf.is_some()));
    assert_eq!(level_len(Level::All), 3, "USB 1's view again");
    assert_eq!(
        selected_row(),
        Some(Row::Track(0)),
        "on the row USB 1's last view selected"
    );
    // Each stick keeps its own level: USB 1 on its playlists, USB 2 on its tracks.
    assert!(back());
    assert_eq!(level(), Level::Top);
    show_stick(1);
    assert_eq!(level(), Level::All);
    assert_eq!(selected(), Some(1));
    show_stick(0);
    assert_eq!(level(), Level::Top);
    clear_shelf();
    publish_view(0, Level::All, None, 0);
    for stick in 0..STICKS {
        publish_library(stick, std::vec::Vec::new());
        take_library(stick);
    }
}

#[test]
fn the_mailbox_hands_over_the_latest_track_once() {
    // Deck 2 only: deck 1's slot belongs to the engine tests that load tracks.
    while take_track(1).is_some() {}
    let mut first = LoadedTrack::none();
    first.index = 1;
    let mut second = LoadedTrack::none();
    second.index = 2;
    publish_track(1, Box::new(first));
    publish_track(1, Box::new(second));
    assert_eq!(take_track(1).map(|track| track.index), Some(2));
    assert!(take_track(1).is_none());
}

#[test]
fn marks_change_their_revision_only_when_they_change() {
    let slot = MarksSlot::new();
    let (first, marks) = slot.load();
    assert_eq!(marks, Marks::NONE);
    let mut cued = Marks::NONE;
    cued.cues[2] = Some(1_500);
    cued.looped = Some((2_000, 4_000));
    cued.pending_in = Some(7_000);
    slot.store(cued);
    let (second, marks) = slot.load();
    assert_eq!(marks, cued);
    assert_ne!(second, first);
    assert_eq!(second % 2, 0, "even once written");
    slot.store(cued);
    assert_eq!(slot.load().0, second, "the same marks keep the revision");
    slot.store(Marks::NONE);
    assert_eq!(slot.load().1, Marks::NONE);
}

/// A catalog of three tracks (source ids 10, 20 and 30) and its playlist tree:
/// `Warmup` (a playlist, sorted second) and `Clubs` (a folder) at the top, `Peak` (a
/// playlist) in `Clubs`.
fn shelf_fixture() -> Shelf {
    use ruzina_core::MediaTrackId;
    use ruzina_media_catalog::playlists::{InlinePlaylistStore, PlaylistBuilder};
    use ruzina_media_catalog::{CatalogBuilder, CatalogText, CatalogTrack};
    use ruzina_media_session::{MediaGeneration, MediaLease, MediaSourceId};
    let lease = MediaLease {
        generation: MediaGeneration::initial(),
        source: MediaSourceId::new(1).unwrap(),
    };
    let mut catalog = CatalogBuilder::<4>::new(lease);
    for (id, source) in [(1, 10), (2, 20), (3, 30)] {
        catalog
            .push(CatalogTrack {
                track_id: MediaTrackId([id; 16]),
                source_track_id: source,
                title: CatalogText::try_from_str("t").unwrap(),
                ..CatalogTrack::EMPTY
            })
            .unwrap();
    }
    let catalog = catalog.finish(1);
    let mut tree = PlaylistBuilder::new(InlinePlaylistStore::<8, 8>::new());
    assert!(tree.push_node(5, 0, 2, false, "Warmup"));
    assert!(tree.push_node(7, 0, 1, true, "Clubs"));
    assert!(tree.push_node(9, 7, 0, false, "Peak"));
    for (list, index, track) in [(5, 2, 30), (5, 1, 10), (9, 0, 20), (9, 1, 20)] {
        assert!(tree.push_entry(list, index, track));
    }
    Shelf::from_index(&tree.finish(&catalog))
}

#[test]
fn the_shelf_keeps_rekordboxs_tree_and_order() {
    let shelf = shelf_fixture();
    let name = |node: u32| shelf.nodes[node as usize].name.as_str();
    let top: Vec<_> = shelf.top.iter().map(|&node| name(node)).collect();
    assert_eq!(top, ["Clubs", "Warmup"]);
    let clubs = &shelf.nodes[shelf.top[0] as usize];
    assert!(clubs.folder && clubs.tracks.is_empty() && clubs.parent.is_none());
    let peak = &shelf.nodes[clubs.children[0] as usize];
    assert_eq!(peak.name, "Peak");
    assert_eq!(peak.parent, Some(shelf.top[0]));
    assert_eq!(
        peak.tracks,
        [1, 1],
        "a track twice in a playlist stays twice"
    );
    let warmup = &shelf.nodes[shelf.top[1] as usize];
    assert_eq!(warmup.tracks, [0, 2], "in the playlist's order");
}

#[test]
fn back_returns_to_the_row_it_came_from_however_deep_the_tree() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    // A chain of 20 folders, deeper than the old 16-level history. Each one sits among two
    // empty playlists, folder d's child at row d % 3, so every level's row differs.
    const LEVELS: usize = 20;
    let mut shelf = Shelf::default();
    let node = |shelf: &mut Shelf, folder: bool, parent: Option<u32>| {
        shelf.nodes.push(ShelfNode {
            name: std::format!("n{}", shelf.nodes.len()),
            folder,
            parent,
            children: std::vec::Vec::new(),
            tracks: std::vec::Vec::new(),
        });
        shelf.nodes.len() as u32 - 1
    };
    let mut chain = std::vec![node(&mut shelf, true, None)];
    let pads = [node(&mut shelf, false, None), node(&mut shelf, false, None)];
    shelf.top = std::vec![pads[0], chain[0], pads[1]];
    for d in 0..LEVELS - 1 {
        let parent = Some(chain[d]);
        let child = node(&mut shelf, true, parent);
        let mut rows = std::vec![
            node(&mut shelf, false, parent),
            node(&mut shelf, false, parent)
        ];
        rows.insert(d % 3, child);
        shelf.nodes[chain[d] as usize].children = rows;
        chain.push(child);
    }
    publish_library(0, std::vec![LibraryRow::default(); 1]);
    publish_shelf(0, Some(shelf));
    assert!(back());
    assert_eq!(level(), Level::Top);
    select(1);
    assert!(open());
    for d in 0..LEVELS - 1 {
        select(d as u32 % 3);
        assert!(open());
    }
    assert_eq!(level(), Level::Node(chain[LEVELS - 1]));
    assert_eq!(path_names().len(), LEVELS, "the whole path, however deep");
    for d in (0..LEVELS - 1).rev() {
        assert!(back());
        assert_eq!(level(), Level::Node(chain[d]));
        assert_eq!(selected(), Some(d as u32 % 3), "back at level {d}");
    }
    assert!(back());
    assert_eq!((level(), selected()), (Level::Top, Some(1)));
    clear_shelf();
    publish_library(0, std::vec::Vec::new());
    take_library(0);
}

#[test]
fn playlist_toggles_with_the_tracks_and_climbs_straight_to_the_top_level() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    publish_library(0, std::vec![LibraryRow::default(); 3]);
    clear_shelf();
    select(2);
    assert!(!playlists(), "no playlists: the track list stays");
    assert_eq!((level(), selected()), (Level::All, Some(2)));
    // Top level: a playlist, then a folder with a folder in it, which holds a playlist.
    let mut shelf = Shelf::default();
    for (name, folder, parent) in [
        ("first", false, None),
        ("outer", true, None),
        ("inner", true, Some(1)),
        ("deep", false, Some(2)),
    ] {
        shelf.nodes.push(ShelfNode {
            name: name.into(),
            folder,
            parent,
            children: std::vec::Vec::new(),
            tracks: std::vec::Vec::new(),
        });
    }
    shelf.top = std::vec![0, 1];
    shelf.nodes[1].children = std::vec![2];
    shelf.nodes[2].children = std::vec![3];
    publish_shelf(0, Some(shelf));
    select(2);
    assert!(playlists());
    assert_eq!((level(), selected()), (Level::Top, Some(0)));
    assert!(playlists(), "a second tap goes back to the tracks");
    assert_eq!(
        (level(), selected()),
        (Level::All, Some(2)),
        "on the track it left"
    );
    assert!(playlists());
    select(1);
    assert!(open());
    assert!(open());
    assert!(open());
    assert_eq!(level(), Level::Node(3));
    assert!(playlists(), "from two folders down");
    assert_eq!(
        (level(), selected()),
        (Level::Top, Some(1)),
        "on the top-level folder it lies under"
    );
    clear_shelf();
    publish_library(0, std::vec::Vec::new());
    take_library(0);
}

#[cfg(feature = "slint-ui")]
#[test]
fn a_screen_load_opens_only_the_folder_shown_in_the_same_tree() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    clear_shelf();
    publish_shelf(0, Some(shelf_fixture()));
    assert!(back());
    let Row::Node(node) = selected_row().unwrap() else {
        panic!()
    };
    let old = shelf_generation();
    select(1);
    open_shown(0, old, node);
    assert_eq!(level(), Level::Top);
    publish_shelf(0, Some(shelf_fixture()));
    assert!(back());
    open_shown(0, old, node);
    assert_eq!(level(), Level::Top);
    open_shown(0, shelf_generation(), node);
    assert_eq!(path_names(), ["Clubs"]);
    clear_shelf();
}

#[test]
fn the_library_walks_the_playlists_and_comes_back_where_it_was() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    publish_library(0, std::vec![LibraryRow::default(); 3]);
    clear_shelf();
    select(2);
    assert!(!back(), "no playlists: the track list stays");
    publish_shelf(0, Some(shelf_fixture()));
    assert_eq!(level(), Level::All);
    select(2);
    assert!(!open(), "a track does not open");
    assert_eq!(selected_row(), Some(Row::Track(2)));

    assert!(back());
    assert_eq!(level(), Level::Top);
    assert_eq!(level_len(Level::Top), 2);
    assert_eq!(selected(), Some(0));
    let clubs = selected_row();
    assert!(open());
    assert_eq!(path_names(), ["Clubs"]);
    assert!(open());
    assert_eq!(path_names(), ["Clubs", "Peak"]);
    assert_eq!(selected_row(), Some(Row::Track(1)));
    assert_eq!(level_len(level()), 2);

    assert!(back());
    assert_eq!(path_names(), ["Clubs"]);
    assert!(back());
    assert_eq!((level(), selected_row()), (Level::Top, clubs));
    select(1);
    assert!(open());
    assert_eq!(path_names(), ["Warmup"]);
    select(1);
    assert_eq!(selected_row(), Some(Row::Track(2)));
    assert!(back());
    assert_eq!(selected(), Some(1), "back on Warmup");
    assert!(back());
    assert_eq!(level(), Level::All);
    assert_eq!(selected(), Some(2), "the track list's selection");

    clear_shelf();
    publish_library(0, std::vec::Vec::new());
    take_library(0);
}

/// The names on the path to the level shown, as the page's heading lists them.
fn path_names() -> std::vec::Vec<String> {
    let mut heading = String::new();
    push_path(&mut heading);
    heading.split(" / ").skip(1).map(String::from).collect()
}

#[test]
fn a_stick_with_no_playlists_after_one_with_them_shows_none() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    clear_shelf();
    publish_library(0, std::vec![LibraryRow::default(); 3]);
    publish_shelf(0, Some(shelf_fixture()));
    assert_eq!(base_len(Level::Top), 2);
    // The stick comes out: its playlists go with its tracks.
    withdraw_library(0);
    assert_eq!((library_len(0), base_len(Level::Top)), (0, 0));
    // The next stick's catalog has no playlists (`Ready::publish` hands `None`).
    publish_library(0, std::vec![LibraryRow::default()]);
    publish_shelf(0, None);
    assert_eq!(base_row_at(Level::Top, 0), None, "the old stick's playlist");
    assert!(!back(), "no playlists: the track list stays");
    clear_shelf();
    publish_library(0, std::vec::Vec::new());
    take_library(0);
}

#[test]
fn a_tree_taken_down_is_freed_once_no_read_holds_it() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    clear_shelf();
    publish_shelf(0, Some(shelf_fixture()));
    with_shelf(|old| {
        // The stick comes out while the screen reads its tree.
        publish_shelf(0, None);
        reclaim_shelves();
        assert_eq!(retired_shelves(), 1, "kept for the read");
        assert_eq!(old.map(|shelf| shelf.nodes.len()), Some(3));
    });
    reclaim_shelves();
    assert_eq!(retired_shelves(), 0, "freed after it");
    // A stick put back again and again leaves no tree behind.
    let before = shelf_generation();
    for _ in 0..100 {
        publish_shelf(0, Some(shelf_fixture()));
        reclaim_shelves();
    }
    assert_eq!(shelf_generation(), before.wrapping_add(100));
    assert_eq!(retired_shelves(), 0);
    clear_shelf();
}

#[test]
fn every_tree_taken_down_during_one_read_is_kept_and_then_freed() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    clear_shelf();
    publish_shelf(0, Some(shelf_fixture()));
    publish_shelf(1, Some(shelf_fixture()));
    with_shelf(|old| {
        // Two new catalogs of USB 1 and one of USB 2 while the screen reads: each tree
        // taken down is kept, none overwrites another, and nothing waits for the read.
        publish_shelf(0, Some(shelf_fixture()));
        publish_shelf(0, None);
        publish_shelf(1, None);
        reclaim_shelves();
        assert_eq!(retired_shelves(), 3, "kept for the read");
        assert_eq!(old.map(|shelf| shelf.nodes.len()), Some(3));
    });
    reclaim_shelves();
    assert_eq!(retired_shelves(), 0, "all freed after it");
    clear_shelf();
}

#[test]
fn a_playing_deck_is_drawn_where_it_will_be_when_the_frame_shows() {
    let playing = DeckSnapshot {
        position_ms: 10_000,
        flags: LOADED | PLAYING,
        pitch_centipercent: 0,
        bpm_x100: 12_800,
        serial: 1,
    };
    assert_eq!(ahead(playing, 25_000).position_ms, 10_025);
    // At +8 % pitch the deck moves 8 % faster.
    let pitched = DeckSnapshot {
        pitch_centipercent: 800,
        ..playing
    };
    assert_eq!(ahead(pitched, 25_000).position_ms, 10_027);
    let slowed = DeckSnapshot {
        pitch_centipercent: -800,
        ..playing
    };
    assert_eq!(ahead(slowed, 25_000).position_ms, 10_023);
    // Paused, looping, or a frame too far off: the position as read.
    let paused = DeckSnapshot {
        flags: LOADED,
        ..playing
    };
    assert_eq!(ahead(paused, 25_000), paused);
    let looping = DeckSnapshot {
        flags: LOADED | PLAYING | LOOPING,
        ..playing
    };
    assert_eq!(ahead(looping, 25_000), looping);
    assert_eq!(ahead(playing, 40_001), playing);
    // A time before the snapshot wraps to a large count: also as read.
    assert_eq!(ahead(playing, 0u32.wrapping_sub(5_000)), playing);
}

#[test]
fn a_playing_deck_is_drawn_from_a_steady_clock_that_follows_the_engine() {
    let at = |ms: u32| DeckSnapshot {
        position_ms: ms,
        flags: LOADED | PLAYING,
        pitch_centipercent: 0,
        bpm_x100: 12_800,
        serial: 1,
    };
    // A first frame is drawn where it is read.
    let (drawn, state, _) = steady(None, at(10_000), 1_000_000);
    assert_eq!(drawn.position_ms, 10_000);
    // The engine reads 12 ms ahead one frame and 4 ms behind the next: the drawn
    // position moves 16 ms a 16 ms frame, closing an eighth of each gap.
    let (drawn, state, gap) = steady(state, at(10_028), 1_016_000);
    assert_eq!((drawn.position_ms, gap), (10_017, 12_000));
    let (drawn, state, gap) = steady(state, at(10_028), 1_032_000);
    assert_eq!(gap, -5_500);
    assert_eq!(drawn.position_ms, 10_032);
    // A jump (a cue, a seek) is drawn at once.
    let (drawn, state, gap) = steady(state, at(2_000), 1_048_000);
    assert_eq!(drawn.position_ms, 2_000);
    assert!(gap < -30_000);
    // Paused or looping: as read.
    let paused = DeckSnapshot {
        flags: LOADED,
        ..at(5_000)
    };
    assert_eq!(steady(state, paused, 1_064_000).0, paused);
    let looping = DeckSnapshot {
        flags: LOADED | PLAYING | LOOPING,
        ..at(5_000)
    };
    assert_eq!(steady(state, looping, 1_064_000).0, looping);
}

#[test]
fn a_new_track_stays_shown_until_its_deck_has_been_loaded_and_is_no_longer() {
    let mut shown = ShownTrack::default();
    // An empty deck: the track arrives before the engine has it LOADED.
    shown.arrived();
    assert!(shown.keep(false));
    assert!(shown.keep(false));
    assert!(shown.keep(true));
    assert!(shown.keep(true));
    // Unloaded afterwards (its stick pulled out, or a fault): it goes.
    assert!(!shown.keep(false));
    // A deck already LOADED with another track keeps the new one through the swap.
    shown.arrived();
    assert!(shown.keep(true));
    assert!(shown.keep(true));
    assert!(!shown.keep(false));
}

#[test]
fn a_cover_shows_for_its_own_track_and_waits_for_one_not_shown_yet() {
    let cover = |serial| {
        Some(Box::new(Cover {
            serial,
            pixels: std::vec![serial as u16],
        }))
    };
    let shown = |cover: Option<Box<Cover>>| cover.map(|cover| cover.serial);
    let mut pending = PendingCover::default();
    // The cover for the track shown shows at once.
    assert_eq!(shown(pending.for_track(Some(3), cover(3))), Some(3));
    assert_eq!(shown(pending.for_track(Some(3), None)), None);
    // One that came before its track waits for it, through frames with nothing new.
    assert_eq!(shown(pending.for_track(Some(3), cover(4))), None);
    assert_eq!(shown(pending.for_track(None, None)), None);
    assert_eq!(shown(pending.for_track(Some(4), None)), Some(4));
    // One for an older track is dropped, and a newer one replaces one still waiting.
    assert_eq!(shown(pending.for_track(Some(6), cover(5))), None);
    assert_eq!(shown(pending.for_track(Some(7), cover(8))), None);
    assert_eq!(shown(pending.for_track(Some(7), cover(9))), None);
    assert_eq!(shown(pending.for_track(Some(9), None)), Some(9));
}

#[test]
fn a_memory_list_that_comes_before_its_track_waits_for_it() {
    let list = |serial| {
        Some(Box::new(MemoryList {
            serial,
            revision: 0,
            own: Some(ruzina_hot_cues::memory::MemoryCueBank::empty(
                ruzina_core::MediaTrackId([serial as u8; 16]),
            )),
        }))
    };
    let shown = |list: Option<Box<MemoryList>>| list.map(|list| list.serial);
    let mut pending = Pending::<MemoryList>::default();
    // The engine took the load and published its list before the screen took the track:
    // the list waits, and shows with its track.
    assert_eq!(shown(pending.for_track(Some(4), list(5))), None);
    assert_eq!(shown(pending.for_track(Some(4), None)), None);
    assert_eq!(shown(pending.for_track(Some(5), None)), Some(5));
    // An edit's list for the track shown shows at once; one for an older track goes.
    assert_eq!(shown(pending.for_track(Some(5), list(5))), Some(5));
    assert_eq!(shown(pending.for_track(Some(6), list(5))), None);
    assert_eq!(shown(pending.for_track(Some(6), None)), None);
}

#[test]
fn each_published_track_counts_up_its_deck_serial() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let first = publish_track(0, Box::new(LoadedTrack::none()));
    let second = publish_track(0, Box::new(LoadedTrack::none()));
    assert_eq!(second, first + 1);
    assert_eq!(take_track(0).map(|track| track.serial), Some(second));
    publish_cover(0, second, std::vec![0; 4]);
    assert_eq!(take_cover(0).map(|cover| cover.serial), Some(second));
    assert!(take_cover(0).is_none());
}

#[test]
fn a_tap_on_the_overview_names_a_position_in_the_track_shown() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut track = LoadedTrack::none();
    (track.index, track.duration_ms) = (3, 200_000);
    let serial = publish_track(1, Box::new(track));
    show_track(1, Some(serial));
    // The tap goes through the touch queue whole, then lands in the track.
    let queue = TouchQueue::new();
    let at = |across: f32| {
        assert!(queue.push(1, overview_tap(1, across).expect("a track shown")));
        match queue.pop() {
            Some((1, TouchControl::Seek { fraction, serial })) => tap_position(1, fraction, serial),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(at(0.0), Some(0));
    assert_eq!(at(0.25), Some(50_000));
    // Past either end it stays on the track, short of its very end.
    assert_eq!(at(1.5), Some(199_999));
    assert_eq!(at(-1.0), Some(0));
    assert_eq!(overview_tap(1, f32::NAN), None);
    // No track shown, no tap.
    show_track(1, None);
    assert_eq!(overview_tap(1, 0.5), None);
    publish_track(1, Box::new(LoadedTrack::none()));
    take_track(1);
}

#[test]
fn a_tap_on_a_track_replaced_since_does_nothing() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let track = |index: u32| {
        let mut track = LoadedTrack::none();
        (track.index, track.duration_ms) = (index, 200_000);
        Box::new(track)
    };
    let old = publish_track(0, track(3));
    show_track(0, Some(old));
    let Some(TouchControl::Seek { fraction, serial }) = overview_tap(0, 0.5) else {
        panic!("a track shown");
    };
    // A new track comes before the USB task takes the tap.
    publish_track(0, track(4));
    assert_eq!(tap_position(0, fraction, serial), None);
    publish_track(0, Box::new(LoadedTrack::none()));
    show_track(0, None);
    take_track(0);
}

#[test]
fn a_tap_reaches_the_end_of_a_three_hour_recording() {
    let _decks = crate::DECK_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut track = LoadedTrack::none();
    (track.index, track.duration_ms) = (0, 10_800_000);
    let serial = publish_track(0, Box::new(track));
    show_track(0, Some(serial));
    let Some(TouchControl::Seek { fraction, serial }) = overview_tap(0, 0.9) else {
        panic!("a track shown");
    };
    // 90 % of 3 h, to within one step of the 16-bit share (165 ms).
    let at = tap_position(0, fraction, serial).expect("same track");
    assert!(at.abs_diff(9_720_000) <= 165, "{at}");
    let Some(TouchControl::Seek { fraction, serial }) = overview_tap(0, 1.0) else {
        panic!("a track shown");
    };
    assert_eq!(tap_position(0, fraction, serial), Some(10_799_999));
    publish_track(0, Box::new(LoadedTrack::none()));
    show_track(0, None);
    take_track(0);
}

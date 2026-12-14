//! The deck screen on the panel: Slint for everything that changes rarely, and direct
//! drawing for the waveforms, which change many times a second.
//!
//! It shows the decks: what the engine publishes in `deck_view::LIVE`, and each
//! loaded track's title, key and analysis. It logs draw times as load events: 21 the
//! Slint parts (worst, then 31 the average), 22 a waveform frame (32). A Slint frame over
//! `SLOW_FRAME_US` also logs 23 its draw (pass: the rows drawn) and 24 the page updates
//! before it (pass: the open page), then 25 each area drawn (pass: first and last row,
//! value: first and last column, 16 bits each) and 26 the lines (pass) and pixels drawn;
//! 27 to 29 where its time went, and 50 to 52 the parts of the scene's preparation.
//!
//! The boot screen and the screensaver lie over everything (`screen_idle`); Rust then draws
//! nothing. So does UPDATING FIRMWARE while the Web Remote writes a new image; once it is
//! drawn, the screen draws nothing at all until the update ends.
use crate::deck_phase::{self, Ticks};
use crate::deck_view::{self, DeckSnapshot, FxSnapshot, Library, LibraryRow, LoadedTrack, Marks};
use crate::library_view::{self, Camelot, Column, KeyFit, Sort};
use crate::screen_idle::{Cover, Saver};
use alloc::boxed::Box;
use alloc::rc::Rc;
use ruzina_track_analysis::{AnalysisMemoryCue, Beat, WaveformColumn};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize};

slint::include_modules!();

const WIDTH: usize = 1024;
const HEIGHT: usize = 600;
const REPORT_MS: u64 = 20_000;
/// A Slint frame longer than this is logged on its own.
const SLOW_FRAME_US: u32 = 30_000;

// A rectangle Rust draws, which Slint must never write over. The numbers below match
// the dark rectangles in `overview.slint`.
use ruzina_screen_lines::Area;

const LANE_WIDTH: usize = 814;
/// The lanes' left edge: their playhead (column `PLAYHEAD_X`, three wide) then falls on
/// the middle of the gap between the deck cards, x 536 (the owner asked, 2026-11-26).
const LANES_X: usize = 129;
const _: () = assert!(LANES_X + LANE_WIDTH / 2 == 536);
const LANE_HEIGHT: usize = 200;
/// The two lanes, right of the deck buttons, with the phase strip's 24 pixels between them:
/// their bar triangles touch it (the owner asked, on s185p).
const LANES: [Area; 2] = [
    Area {
        x: LANES_X,
        y: 8,
        width: LANE_WIDTH,
        height: LANE_HEIGHT,
    },
    Area {
        x: LANES_X,
        y: 232,
        width: LANE_WIDTH,
        height: LANE_HEIGHT,
    },
];
/// The overviews, at the bottom of the deck cards: 80 pixels high on the overview page,
/// whose cards are taller, and 45 under the other pages.
const MINIS: [Area; 2] = [
    Area {
        x: 60,
        y: 510,
        width: 466,
        height: 80,
    },
    Area {
        x: 546,
        y: 510,
        width: 466,
        height: 80,
    },
];
const MINIS_COVERED: [Area; 2] = [
    Area {
        x: 60,
        y: 548,
        width: 466,
        height: 45,
    },
    Area {
        x: 546,
        y: 548,
        width: 466,
        height: 45,
    },
];
/// The channel meters, left of the lanes and centred on them: ten segments, 11 pixels
/// high and 14 apart.
const METERS: [Area; 2] = [
    Area {
        x: 117,
        y: 38,
        width: 10,
        height: 140,
    },
    Area {
        x: 117,
        y: 262,
        width: 10,
        height: 140,
    },
];
/// The phase strip between the lanes: deck 1's beats in its upper half, deck 2's in its
/// lower, over four of the master's beats in real time, the playhead in the middle.
const PHASE: Area = Area {
    x: LANES_X,
    y: 208,
    width: LANE_WIDTH,
    height: 24,
};
const PHASE_BEATS: u32 = 4;
/// The phase strip's halves that move: each deck's beats (`draw_phase` draws the rest).
const PHASE_HALVES: [Area; 2] = [
    Area {
        x: PHASE.x,
        y: PHASE.y + 2,
        width: LANE_WIDTH,
        height: 9,
    },
    Area {
        x: PHASE.x,
        y: PHASE.y + 13,
        width: LANE_WIDTH,
        height: 9,
    },
];
/// The phase strip: dark grey, a few shades above black, with deck 1's beats in bright
/// red and deck 2's in bright blue, and a white playhead, apart from both (the owner's
/// choice, 2026-11-26). Greys whose RGB565 green is twice their red stay neutral.
const PHASE_BACK: u16 = rgb(0x20, 0x20, 0x20);
const PHASE_MIDDLE: u16 = rgb(0x40, 0x40, 0x40);
const PHASE_TICKS: [u16; 2] = [rgb(0xff, 0x00, 0x33), rgb(0x00, 0x66, 0xff)];
const PHASE_PLAYHEAD: u16 = rgb(0xf5, 0xf0, 0xed);
const DIRECT: [Area; 7] = [
    LANES[0], LANES[1], MINIS[0], MINIS[1], METERS[0], METERS[1], PHASE,
];
/// The Library, Hot Cues, Settings and FX pages cover the lanes and meters; Rust then draws only
/// the overviews.
const COVERED_DIRECT: [Area; 2] = [MINIS_COVERED[0], MINIS_COVERED[1]];
/// The cover's shine: one sweep across the word every `SHINE_PERIOD_MS`, taking
/// `SHINE_SWEEP_MS`, from `SHINE_FROM` to `SHINE_TO` pixels from the word's left edge (the
/// word is 720 px wide; the band's soft edges start and end off it).
const SHINE_PERIOD_MS: u64 = 4_000;
const SHINE_SWEEP_MS: u64 = 2_500;
const SHINE_FROM: i64 = -150;
const SHINE_TO: i64 = 720 + 150;
/// Between sweeps the shine rests off the word.
const SHINE_OFF: i32 = -1_000;
/// The screensaver's sayings: one a minute, of three.
const QUOTE_MS: u64 = 60_000;
const QUOTES: u64 = 3;
/// The Library page's rows.
const LIBRARY_ROWS: u32 = 10;
// The owner's Rust palette (`docs/reviews/2026-11-21-rust-palette.md`). The main
// background is black (the owner's choice, 2026-11-26; it was #100C08).
const PANEL: u16 = rgb(0x00, 0x00, 0x00);
/// The meters: acid green to 0 dB, deep coral red above it, laser red at the top.
const METER_OFF: u16 = rgb(0x2a, 0x1b, 0x14);
const METER_GREEN: u16 = rgb(0x39, 0xff, 0x14);
const METER_AMBER: u16 = rgb(0xe6, 0x19, 0x3c);
const METER_RED: u16 = rgb(0xff, 0x00, 0x33);

const BACKGROUND: u16 = rgb(0x00, 0x00, 0x00);
const BEAT_LINE: u16 = rgb(0x38, 0x25, 0x1e);
const BAR_LINE: u16 = rgb(0x57, 0x4b, 0x45);
/// Neon green (the owner's choice, 2026-12-06; it was rekordbox's red).
const PLAYHEAD: u16 = rgb(0x39, 0xff, 0x14);
const PLAYHEAD_X: usize = LANE_WIDTH / 2;
/// Refreshes per frame of the deck screen: up to 61 frames a second. The lanes move at
/// every refresh however long a frame takes (`LaneCache`).
const REFRESHES_PER_FRAME: u32 = 1;
const PLAYED_SHADE: u16 = rgb(0x38, 0x25, 0x1e);
/// As the lanes' playhead.
const MINI_PLAYHEAD: u16 = PLAYHEAD;
/// The waveform by frequency: lows, mids and highs, as rekordbox's 3-band view (blue,
/// gold, white; the owner's choice, 2026-11-26). Rekordbox's detail waveform (PWV3)
/// has no bands, only how white each column is, 0 to 7: the whiter, the brighter the
/// sound, so 0 to 2 draw as lows, 3 and 4 as mids, 5 to 7 as highs.
const BANDS: [[u8; 3]; 3] = [[0x2f, 0x6b, 0xff], [0xe0, 0xa0, 0x40], [0xf5, 0xf0, 0xed]];
/// A track's last stretch: its time left blinks red, `BLINK_MS` on and off.
const ENDING_MS: u32 = 30_000;
const BLINK_MS: u64 = 500;
const LOWS: u16 = rgb(BANDS[0][0], BANDS[0][1], BANDS[0][2]);
const MIDS: u16 = rgb(BANDS[1][0], BANDS[1][1], BANDS[1][2]);
const HIGHS: u16 = rgb(BANDS[2][0], BANDS[2][1], BANDS[2][2]);
/// The acid green triangle on each bar line, for beat matching: its base at the lane's
/// edge towards the other deck, pointing into the lane.
const BAR_CAP: u16 = rgb(0x39, 0xff, 0x14);
const BAR_CAP_REACH: i64 = 6;
const BAR_CAP_HEIGHT: usize = 8;
/// Hot Cues A to H: a line through the lane and a flag at the edge away from the bar
/// triangles.
/// A to D as the spec has them; E to H chosen with the owner (2026-11-21).
const CUE_RGB: [[u8; 3]; 8] = [
    [0x00, 0xff, 0x66],
    [0x00, 0xe5, 0xff],
    [0xff, 0x00, 0x33],
    [0xff, 0xd6, 0x00],
    [0xa2, 0x59, 0xff],
    [0xff, 0x2e, 0xc4],
    [0x2f, 0x6b, 0xff],
    [0xb6, 0xff, 0x00],
];
const CUE_COLORS: [u16; 8] = {
    let mut colors = [0; 8];
    let mut pad = 0;
    while pad < 8 {
        let [red, green, blue] = CUE_RGB[pad];
        colors[pad] = rgb(red, green, blue);
        pad += 1;
    }
    colors
};
const CUE_FLAG_WIDTH: i64 = 7;
const CUE_FLAG_HEIGHT: usize = 7;
/// Rekordbox's memory cues, in warm white (red is Hot Cue C's): a line through the lane
/// (and at a memory loop's end), and at its start a triangle at the Hot Cue flags' edge,
/// pointing into the lane. The overview marks them at its top and bottom.
const MEMORY: u16 = rgb(0xf5, 0xf0, 0xed);
const MEMORY_FLAG_REACH: i64 = 5;
const MEMORY_FLAG_HEIGHT: usize = 7;
const MINI_MEMORY_ROWS: usize = 5;
/// The running loop: its ends as lines, and its span shaded behind the waveform.
const LOOP_EDGE: u16 = rgb(0xff, 0x77, 0x00);
const LOOP_SHADE: u16 = rgb(0x30, 0x1c, 0x00);
/// The white edge on loud peaks.
const TIP: u16 = rgb(0xf5, 0xf0, 0xed);
const TIP_LOUDNESS: u8 = 26;

const fn rgb(red: u8, green: u8, blue: u8) -> u16 {
    ((red as u16 >> 3) << 11) | ((green as u16 >> 2) << 5) | (blue as u16 >> 3)
}

unsafe extern "C" {
    fn esp_timer_get_time() -> i64;
    fn ruzina_panel_flush(buffer: *mut u16, y: u32, rows: u32);
    fn ruzina_panel_refreshes() -> u32;
    fn ruzina_panel_wait_refresh();
    /// Starts the lanes' task and makes the lane caches (`LaneCache`).
    fn ruzina_lanes_start(
        frame: *mut u16,
        x: u32,
        width: u32,
        playhead: u32,
        count: u32,
        y: *const u32,
        height: *const u32,
        caches: *mut *mut u16,
    ) -> bool;
    fn ruzina_lanes_publish(lane: u32, model: *const LaneModel);
    /// Returns once the lanes' task has finished any copies it had begun.
    fn ruzina_lanes_settle();
    fn ruzina_lanes_blit(
        from: *const u16,
        from_width: u32,
        from_x: u32,
        cache: *mut u16,
        x: u32,
        width: u32,
        height: u32,
    ) -> i32;
    /// A strip of `pixels` pixels in internal RAM, made on the first call, or null.
    fn ruzina_panel_strip(pixels: u32) -> *mut u16;
    fn ruzina_panel_blit(
        from: *const u16,
        from_width: u32,
        from_x: u32,
        to: *mut u16,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> i32;
    /// As `ruzina_panel_blit`, but returns once the copy has begun (0), after the one
    /// before it has ended.
    fn ruzina_panel_blit_start(
        from: *const u16,
        from_width: u32,
        from_x: u32,
        to: *mut u16,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> i32;
    /// Waits for the copy begun last: 0 once it has ended, or if none is under way.
    fn ruzina_panel_blit_wait() -> i32;
    fn ruzina_bridge_load_report(pass: u32, event: u32, value: u32);
    /// Whether media put back are read again without an app restart (a USB stick).
    fn ruzina_media_reinsertable() -> bool;
    /// The running app's description (IDF `esp_app_desc_t`).
    fn esp_app_get_description() -> *const AppDescription;
    /// GT911 touches now (0 when none or no touch controller), the first one mapped to
    /// the screen in `x` and `y`; [`TOUCH_UNCHANGED`] when the chip has no new scan or
    /// the read failed.
    fn ruzina_touch_poll(
        raw_x: *mut u32,
        raw_y: *mut u32,
        x: *mut u32,
        y: *mut u32,
        errors: *mut u32,
    ) -> u32;
}

/// `ruzina_touch_poll`'s answer when nothing new came (`TOUCH_UNCHANGED` in
/// `main/touch_poll.h`): the GT911 scans about every 10 ms and a frame may poll sooner,
/// so it is no release.
const TOUCH_UNCHANGED: u32 = 0xff;

/// Polls without news after which a held touch is let go (about 0.5 s of frames): a
/// touch controller that stopped answering leaves no press stuck.
const TOUCH_STALE_POLLS: u8 = 30;

/// The touch the screen holds: the last touched point, and the polls since news came.
#[derive(Default)]
struct Touch {
    down: Option<slint::LogicalPosition>,
    stale: u8,
}

/// Reads the touch controller and hands Slint a press, a move or a release.
fn touch(window: &slint::Window, held: &mut Touch, errors: &mut u32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (mut raw_x, mut raw_y, mut x, mut y) = (0, 0, 0, 0);
    // SAFETY: five writable locals; C reads I2C on this task only.
    let mut touches = unsafe { ruzina_touch_poll(&mut raw_x, &mut raw_y, &mut x, &mut y, errors) };
    if touches == TOUCH_UNCHANGED {
        held.stale = held.stale.saturating_add(1);
        if held.down.is_none() || held.stale < TOUCH_STALE_POLLS {
            return;
        }
        touches = 0;
    }
    held.stale = 0;
    let down = &mut held.down;
    let event = match (touches > 0, *down) {
        (true, None) => {
            let position = slint::LogicalPosition::new(x as f32, y as f32);
            *down = Some(position);
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            }
        }
        (true, Some(_)) => {
            let position = slint::LogicalPosition::new(x as f32, y as f32);
            *down = Some(position);
            WindowEvent::PointerMoved { position }
        }
        (false, Some(position)) => {
            *down = None;
            let _ = window.dispatch_event_with_result(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
            WindowEvent::PointerExited
        }
        (false, None) => return,
    };
    let _ = window.dispatch_event_with_result(event);
}

/// The start of IDF's `esp_app_desc_t` at v6.1, which the Settings page shows.
#[repr(C)]
struct AppDescription {
    magic_word: u32,
    secure_version: u32,
    reserved: [u32; 2],
    version: [u8; 32],
    project_name: [u8; 32],
    time: [u8; 16],
    date: [u8; 16],
    idf_version: [u8; 32],
    elf_sha256: [u8; 32],
}

/// A C string field as text, up to its first zero.
/// The running firmware's version, build date and build time, for the Web Remote.
#[cfg(feature = "web-remote")]
pub(crate) fn firmware_texts() -> (&'static str, &'static str, &'static str) {
    // SAFETY: IDF returns its static app description, valid for the program's life.
    let app: &'static AppDescription = unsafe { &*esp_app_get_description() };
    (c_text(&app.version), c_text(&app.date), c_text(&app.time))
}

fn c_text(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    core::str::from_utf8(&bytes[..end]).unwrap_or("?")
}

/// The Settings page's choices, as the settings in force have them.
fn show_setting_values(ui: &Overview) {
    use ruzina_settings::{JogMode, MasterTrim, Screensaver};
    let settings = crate::deck_settings::current();
    ui.set_setting_load_lock(settings.load_lock);
    ui.set_setting_jog_cdj_1(settings.jog_modes[0] == JogMode::Cdj);
    ui.set_setting_jog_cdj_2(settings.jog_modes[1] == JogMode::Cdj);
    ui.set_setting_backlight(i32::from(settings.backlight_percent));
    ui.set_setting_trim(match settings.master_trim {
        MasterTrim::ZeroDb => 0,
        MasterTrim::Minus3Db => 1,
        MasterTrim::Minus6Db => 2,
    });
    ui.set_setting_cue_split(settings.cue_mode == ruzina_settings::CueMode::SplitMono);
    ui.set_setting_screensaver(match settings.screensaver {
        Screensaver::Off => 0,
        Screensaver::Minutes2 => 1,
        Screensaver::Minutes5 => 2,
        Screensaver::Minutes10 => 3,
    });
    ui.set_setting_main_dac(settings.main_output == ruzina_settings::MainOutput::ExternalDac);
}

/// The Settings page's two columns, as their models: left, then right.
type SettingsModels = (
    Rc<slint::VecModel<SettingLine>>,
    Rc<slint::VecModel<SettingLine>>,
);

/// Brings `model` to `lines`, changing only the rows that differ.
fn sync_rows(model: &slint::VecModel<SettingLine>, lines: alloc::vec::Vec<SettingLine>) {
    use slint::Model;
    let len = lines.len();
    for (row, line) in lines.into_iter().enumerate() {
        if row >= model.row_count() {
            model.push(line);
        } else if model.row_data(row).as_ref() != Some(&line) {
            model.set_row_data(row, line);
        }
    }
    while model.row_count() > len {
        model.remove(model.row_count() - 1);
    }
}

/// The Settings page's two columns of figures: the decks, then the mix and the
/// firmware. The settings themselves sit below the decks.
fn show_settings(models: &SettingsModels, uptime_ms: u64) {
    use core::sync::atomic::Ordering::Relaxed;
    let stats: [u32; 8] = core::array::from_fn(|i| deck_view::STATS[i].load(Relaxed));
    let line = |label: &str, value: alloc::string::String| SettingLine {
        label: label.into(),
        value: value.into(),
    };
    // Each stick's tracks.
    let mut left: alloc::vec::Vec<SettingLine> = ["USB 1", "USB 2"]
        .into_iter()
        .enumerate()
        .map(|(stick, label)| {
            line(
                label,
                match deck_view::library_len(stick) {
                    0 => "no tracks".into(),
                    1 => "1 track".into(),
                    tracks => alloc::format!("{tracks} tracks"),
                },
            )
        })
        .collect();
    // Each deck on one line: its source rate, the audio buffered, and its underruns.
    for deck in 0..2 {
        let rate = stats[5 + deck];
        let buffered = stats[3 + deck];
        left.push(line(
            if deck == 0 { "Deck 1" } else { "Deck 2" },
            if rate == 0 {
                "no track".into()
            } else {
                let buffered = match buffered.checked_mul(100).and_then(|b| b.checked_div(rate)) {
                    Some(centiseconds) => {
                        alloc::format!("{}.{:02} s", centiseconds / 100, centiseconds % 100)
                    }
                    None => "-".into(),
                };
                alloc::format!(
                    "{}.{} kHz, {}, {} underruns",
                    rate / 1_000,
                    rate % 1_000 / 100,
                    buffered,
                    stats[1 + deck]
                )
            },
        ));
    }
    // SAFETY: IDF returns its static app description, valid for the program's life.
    let app = unsafe { &*esp_app_get_description() };
    let right = alloc::vec![
        line(
            "Controller",
            match crate::controller_midi::attached() {
                None => "none".into(),
                Some((_, _, Some(name))) => name.into(),
                Some((vid, pid, None)) => alloc::format!("{vid:04X}:{pid:04X}, no profile"),
            }
        ),
        line(
            "Played",
            deck_view::clock((u64::from(stats[0]) * 1_000 / 48_000) as u32),
        ),
        line("Limiter", alloc::format!("{} samples", stats[7])),
        line("Hot Cues", hot_cue_state()),
        line(
            "Uptime",
            deck_view::clock(uptime_ms.min(u64::from(u32::MAX)) as u32)
        ),
        line("Firmware", c_text(&app.version).into()),
        line(
            "Built",
            alloc::format!("{} {}", c_text(&app.date), c_text(&app.time)),
        ),
        line(
            "ELF",
            alloc::format!(
                "{:02x}{:02x}{:02x}{:02x}",
                app.elf_sha256[0],
                app.elf_sha256[1],
                app.elf_sha256[2],
                app.elf_sha256[3]
            ),
        ),
        line(
            "Soak DJ",
            if cfg!(feature = "soak-autoplay") {
                "on"
            } else {
                "off"
            }
            .into(),
        ),
    ];
    #[cfg(feature = "idf-web-remote")]
    let right = {
        let mut right = right;
        let (network, password) = wifi_credentials();
        right.push(line("Wi-Fi", network));
        right.push(line("Password", password));
        right
    };
    sync_rows(&models.0, left);
    sync_rows(&models.1, right);
}

/// Whether flash holds the Hot Cues set on the decks: saves wait for both decks to stop,
/// and a failed journal keeps them in memory until the next media session.
fn hot_cue_state() -> alloc::string::String {
    use core::sync::atomic::Ordering::Relaxed;
    let unsaved = deck_view::HOT_CUES_UNSAVED.load(Relaxed);
    let lost = deck_view::HOT_CUES_LOST.load(Relaxed);
    let up = crate::deck_transport::HOT_CUE_STORE_UP.load(Relaxed);
    let mut text = match (up, unsaved) {
        (true, 0) => alloc::string::String::from("saved"),
        (true, n) => alloc::format!("{n} waiting for a stop"),
        (false, 0) => alloc::string::String::from("flash failed"),
        (false, n) => alloc::format!("flash failed: {n} in memory"),
    };
    let unread = deck_view::HOT_CUES_UNREAD.load(Relaxed);
    if unread > 0 {
        text.push_str(&alloc::format!(", {unread} not saved"));
    }
    let refused = deck_view::HOT_CUES_REFUSED.load(Relaxed);
    if refused > 0 {
        text.push_str(&alloc::format!(", {refused} refused"));
    }
    if lost > 0 {
        text.push_str(&alloc::format!(", {lost} lost"));
    }
    text
}

/// The deck's own Wi-Fi network and its password, from the C6 probe.
#[cfg(feature = "idf-web-remote")]
fn wifi_credentials() -> (alloc::string::String, alloc::string::String) {
    unsafe extern "C" {
        fn ruzina_wifi_credentials(
            ssid: *mut u8,
            ssid_len: usize,
            password: *mut u8,
            password_len: usize,
        ) -> bool;
    }
    let (mut ssid, mut password) = ([0u8; 33], [0u8; 65]);
    // SAFETY: both buffers are writable for their lengths; C writes NUL-terminated text.
    let ready = unsafe {
        ruzina_wifi_credentials(
            ssid.as_mut_ptr(),
            ssid.len(),
            password.as_mut_ptr(),
            password.len(),
        )
    };
    if !ready {
        return ("starting".into(), "-".into());
    }
    (c_text(&ssid).into(), c_text(&password).into())
}

#[cfg(all(feature = "screen-still", feature = "fill-gap-cycle"))]
compile_error!("The still screen and the fill gap cycle each need the diagnostic phase");

/// What the USB audio fill's profile learns ran beside it (`uac_profile_sched.h`).
const SCREEN: u32 = 0;
const MOVE: u32 = 3;
const FLUSH: u32 = 4;

/// Profile images: the USB audio fill learns whether a frame was being drawn, a lane
/// moved or rows written back while it ran.
#[cfg(feature = "idf-uac-profile")]
fn mark(which: u32, running: bool) {
    unsafe extern "C" {
        fn ruzina_uac_activity(which: u32, running: bool);
    }
    // SAFETY: two scalars; only this task marks these activities.
    unsafe { ruzina_uac_activity(which, running) };
}
#[cfg(not(feature = "idf-uac-profile"))]
fn mark(_: u32, _: bool) {}

/// Profile images: the screen counts only while this task is on the CPU, not while it
/// sleeps waiting for a gap between fills. A lane's move goes on in the PPA meanwhile and
/// counts as its own activity.
#[cfg(feature = "idf-uac-profile")]
fn mark_own_task() {
    unsafe extern "C" {
        fn xTaskGetCurrentTaskHandle() -> *mut core::ffi::c_void;
        fn ruzina_uac_activity_task(which: u32, task: *const core::ffi::c_void);
    }
    // SAFETY: the running task's handle, kept by C only to compare in its switch hooks.
    unsafe { ruzina_uac_activity_task(SCREEN, xTaskGetCurrentTaskHandle()) };
}

/// The 30 s diagnostic phases (`--screen-still`, `--fill-gap-cycle`): on every other 30 s.
/// The fill's profile is told which.
#[cfg(any(feature = "screen-still", feature = "fill-gap-cycle"))]
fn diagnostic_phase() -> bool {
    const PHASE_US: u64 = 30_000_000;
    unsafe extern "C" {
        fn ruzina_uac_phase(on: bool);
    }
    let on = (now_us() / PHASE_US) % 2 == 1;
    // SAFETY: a scalar.
    unsafe { ruzina_uac_phase(on) };
    on
}

/// The steps of a frame that move the most memory, each kept out of the USB audio fills.
#[derive(Clone, Copy)]
enum Step {
    /// Slint's lines, their copy into the frame buffer and its write-back.
    Slint = 0,
    /// A lane's new columns, drawn into its cache (`LaneCache`).
    Columns = 2,
}

/// Keeps the screen's memory work out of the USB audio fills: on s163 a screen frame
/// during a fill made 88 % of the Master Tempo fills over 3 ms. Each step waits, asleep,
/// for a gap between fills that it fits, by how long it took before (`fill_gap.h`).
struct Gate {
    /// Each step's recent mean, in microseconds.
    means: [u32; 3],
    /// The diagnostic phase in which the screen does not wait (`--fill-gap-cycle`).
    #[cfg_attr(not(feature = "fill-gap-cycle"), allow(dead_code))]
    off: bool,
    /// This frame's waits, in microseconds.
    waited: u32,
    /// When this frame started, and the panel's refresh count then.
    frame_started: u64,
    refreshes_at_start: u32,
    /// The recent mean of a frame's work without its waits, and of the panel's refresh
    /// period, in microseconds.
    work: u32,
    refresh: u32,
    /// How long this frame may wait in all: what its slot of [`REFRESHES_PER_FRAME`]
    /// refreshes leaves after its work. On s183 waiting whatever it took cost a frame in
    /// three (about 20 fps instead of 29) and the lanes stuttered.
    allowance: u32,
    /// Profile images: each step's time and each frame's waits.
    #[cfg(feature = "idf-uac-profile")]
    times: [Times; 4],
}

impl Gate {
    fn new() -> Self {
        Self {
            means: [0; 3],
            off: false,
            waited: 0,
            frame_started: 0,
            refreshes_at_start: 0,
            work: 0,
            refresh: 0,
            allowance: 0,
            #[cfg(feature = "idf-uac-profile")]
            times: Default::default(),
        }
    }

    /// The start of a frame, at `now` with the panel's `refreshes` so far.
    fn frame_start(&mut self, now: u64, refreshes: u32) {
        let frames = refreshes.wrapping_sub(self.refreshes_at_start);
        if self.frame_started != 0 && (1..=8).contains(&frames) {
            let period = ((now - self.frame_started) / u64::from(frames)) as u32;
            self.refresh = mean_of(self.refresh, period);
        }
        self.frame_started = now;
        self.refreshes_at_start = refreshes;
        self.waited = 0;
        self.allowance = wait_allowance(self.refresh * REFRESHES_PER_FRAME, self.work);
    }

    fn run<R>(&mut self, step: Step, work: impl FnOnce() -> R) -> R {
        let mean = &mut self.means[step as usize];
        // A quarter over the mean, for the steps that run long.
        let budget = *mean + *mean / 4;
        #[cfg(feature = "fill-gap-cycle")]
        let gated = !self.off;
        #[cfg(not(feature = "fill-gap-cycle"))]
        let gated = true;
        // A wait takes up to a fill period; start one only while the frame has that left.
        let gated = gated && self.allowance.saturating_sub(self.waited) >= GAP_WAIT_US;
        if gated {
            unsafe extern "C" {
                fn ruzina_uac_wait_gap(budget_us: u32) -> u32;
            }
            // SAFETY: a scalar; this is the screen's task, the only one that waits.
            self.waited += unsafe { ruzina_uac_wait_gap(budget) };
        }
        let started = now_us();
        let result = work();
        let took = (now_us() - started) as u32;
        *mean = mean_of(*mean, took);
        #[cfg(feature = "idf-uac-profile")]
        self.times[step as usize].add(took);
        result
    }

    /// The end of a frame: its waits, and its work without them.
    fn frame_done(&mut self) {
        #[cfg(feature = "idf-uac-profile")]
        self.times[3].add(self.waited);
        let took = (now_us() - self.frame_started) as u32;
        self.work = mean_of(self.work, took.saturating_sub(self.waited));
        self.waited = 0;
    }

    /// Profile images: each step's longest and mean time, and the frames' waits.
    #[cfg(feature = "idf-uac-profile")]
    fn report(&mut self) {
        for (i, times) in self.times.iter_mut().enumerate() {
            times.report(33 + i as u32);
        }
    }
}

/// A wait for a gap between fills takes up to a fill period (about 6 ms), half on average.
const GAP_WAIT_US: u32 = 3_000;
/// Left free in each frame's slot, for the frames that run long.
const SLOT_MARGIN_US: u32 = 2_000;

/// A running mean over about eight values; the first value starts it.
fn mean_of(mean: u32, value: u32) -> u32 {
    if mean == 0 {
        value
    } else {
        (mean * 7 + value) / 8
    }
}

/// How long a frame may wait for gaps: what a `slot` leaves after the frame's `work` and a
/// margin. Before the slot is known, nothing: the screen then draws as it did before the
/// gate.
fn wait_allowance(slot: u32, work: u32) -> u32 {
    slot.saturating_sub(work + SLOT_MARGIN_US)
}

fn now_us() -> u64 {
    // SAFETY: IDF monotonic task-safe clock, no retained pointer.
    unsafe { esp_timer_get_time() as u64 }
}

struct Board {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Board {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> core::time::Duration {
        core::time::Duration::from_micros(now_us())
    }
}

/// A loaded track's waveform as the lane needs it.
#[derive(Clone, Copy)]
struct Wave<'a> {
    detail: &'a [WaveformColumn],
    beats: &'a [Beat],
    rate_hz: u16,
    /// The time the lane shows.
    window_ms: i64,
    marks: Marks,
    /// The playhead, where the shading from a Loop In ends.
    position_ms: u32,
    memory: &'a [AnalysisMemoryCue],
}

impl Wave<'_> {
    /// The track time at the start of track pixel `at`.
    const fn pixel_ms(&self, at: i64) -> i64 {
        at * self.window_ms / LANE_WIDTH as i64
    }

    /// The track pixel at `position_ms`.
    const fn track_pixel(&self, position_ms: u32) -> i64 {
        position_ms as i64 * LANE_WIDTH as i64 / self.window_ms
    }

    /// Loudness and colour of the loudest detail column under track pixel `at`;
    /// `None` outside the track.
    fn sample(&self, at: i64) -> Option<(u8, u16)> {
        if self.rate_hz == 0 || at < 0 {
            return None;
        }
        let rate = i64::from(self.rate_hz);
        let first = usize::try_from(self.pixel_ms(at) * rate / 1_000).ok()?;
        let len = self.detail.len();
        if first >= len {
            return None;
        }
        let last = usize::try_from((self.pixel_ms(at + 1) * rate + 999) / 1_000)
            .unwrap_or(0)
            .clamp(first + 1, len);
        self.detail[first..last]
            .iter()
            .map(|&column| ink(column))
            .reduce(|best, next| if next.0 > best.0 { next } else { best })
    }

    /// Half height, colour and white tip of track pixel `at`, drawn as the donor does:
    /// the loudest of the pixel and its two neighbours, at least a centre line, so the
    /// shape stays joined. `None` outside the track.
    fn column(&self, at: i64) -> Option<(u8, u16, bool)> {
        let own = self.sample(at)?;
        let (loudness, color) = [self.sample(at - 1), self.sample(at + 1)]
            .into_iter()
            .flatten()
            .fold(own, |best, next| if next.0 > best.0 { next } else { best });
        let half = 1 + u32::from(loudness) * (LANE_HEIGHT as u32 - 8) / 62;
        Some((half as u8, color, loudness >= TIP_LOUDNESS && half >= 3))
    }

    /// The grid line at track pixel `at`: a bar line on a downbeat, a beat line on other
    /// beats.
    fn grid(&self, at: i64) -> u16 {
        if at < 0 {
            return BACKGROUND;
        }
        let start = self.pixel_ms(at) as u32;
        let end = self.pixel_ms(at + 1) as u32;
        let next = self.beats.partition_point(|beat| beat.time_ms < start);
        match self.beats.get(next) {
            Some(beat) if beat.time_ms < end && beat.phase == 0 => BAR_LINE,
            Some(beat) if beat.time_ms < end => BEAT_LINE,
            _ if self.shaded(start) => LOOP_SHADE,
            _ => BACKGROUND,
        }
    }

    /// Whether the lane shades `ms`: inside the running loop, or from a Loop In waiting
    /// for its Out up to the playhead. Columns the playhead passes are drawn again each
    /// frame, so the shading follows it.
    fn shaded(&self, ms: u32) -> bool {
        self.marks
            .looped
            .is_some_and(|(from, to)| (from..to).contains(&ms))
            || self
                .marks
                .pending_in
                .is_some_and(|from| (from..self.position_ms).contains(&ms))
    }

    /// Whether `ms` falls in track pixel `at`.
    fn holds(&self, at: i64, ms: u32) -> bool {
        at >= 0 && (self.pixel_ms(at)..self.pixel_ms(at + 1)).contains(&i64::from(ms))
    }

    /// The Hot Cue at track pixel `at`, by pad.
    fn cue(&self, at: i64) -> Option<usize> {
        (0..8).find(|&pad| self.marks.cues[pad].is_some_and(|ms| self.holds(at, ms)))
    }

    /// Whether a memory cue starts in track pixel `at`, or with `ends` a memory loop
    /// ends there.
    fn memory_at(&self, at: i64, ends: bool) -> bool {
        self.memory.iter().any(|cue| {
            self.holds(at, cue.start_ms)
                || ends && cue.end_ms.is_some_and(|end| self.holds(at, end))
        })
    }

    /// The colour of a mark through the whole of track pixel `at`: a Hot Cue, else an
    /// end of the running loop, else a memory cue.
    fn mark(&self, at: i64) -> Option<u16> {
        if let Some(pad) = self.cue(at) {
            return Some(CUE_COLORS[pad]);
        }
        let loop_edge = match (self.marks.pending_in, self.marks.looped) {
            (Some(from), _) => self.holds(at, from),
            (None, Some((start, end))) => self.holds(at, start) || self.holds(at, end),
            (None, None) => false,
        };
        if loop_edge {
            return Some(LOOP_EDGE);
        }
        self.memory_at(at, true).then_some(MEMORY)
    }
}

/// A waveform column's loudness (0 to 31) and its colour in the donor's palette. A
/// Rekordbox column carries a 3-bit colour hint, which the import keeps as a blue to
/// white shade; other colours stay as they are.
fn ink(column: WaveformColumn) -> (u8, u16) {
    let loudness = ((u32::from(column.peak) * 31 + 32_767) / 65_535) as u8;
    let hint = ((column.color_rgb565 >> 11) * 7 + 15) / 31;
    let shade = ((hint * 31 / 7) << 11) | ((hint * 63 / 7) << 5) | 31;
    if shade != column.color_rgb565 {
        return (loudness, band_mix(column.color_rgb565));
    }
    let color = match hint {
        0..=2 => LOWS,
        3 | 4 => MIDS,
        _ => HIGHS,
    };
    (loudness, color)
}

/// A Rekordbox colour column (PWV4), whose red, green and blue are its bass, mid and
/// treble: the three band colours mixed in that measure.
fn band_mix(rgb565: u16) -> u16 {
    let weights = [
        u32::from(rgb565 >> 11) * 2,
        u32::from(rgb565 >> 5 & 0x3f),
        u32::from(rgb565 & 0x1f) * 2,
    ];
    let total: u32 = weights.iter().sum();
    if total == 0 {
        return LOWS;
    }
    let channel = |c: usize| {
        let sum: u32 = (0..3)
            .map(|band| weights[band] * u32::from(BANDS[band][c]))
            .sum();
        (sum / total) as u8
    };
    rgb(channel(0), channel(1), channel(2))
}

/// The lane's view of `track` with `marks` and the playhead at `position_ms`, showing
/// `window_ms` of it.
fn wave<'a>(
    track: Option<&'a LoadedTrack>,
    memory: &'a [AnalysisMemoryCue],
    window_ms: u32,
    marks: Marks,
    position_ms: u32,
) -> Wave<'a> {
    let window_ms = i64::from(window_ms);
    let Some(view) = track
        .and_then(|track| track.analysis.as_ref())
        .map(|a| a.view())
    else {
        return Wave {
            detail: &[],
            beats: &[],
            rate_hz: 0,
            window_ms,
            marks,
            position_ms,
            memory,
        };
    };
    Wave {
        detail: view.detail(),
        beats: view.beat_grid().map_or(&[], |grid| grid.beats()),
        rate_hz: view.detail_rate_hz(),
        window_ms,
        marks,
        position_ms,
        memory,
    }
}

/// A deck's memory cues: its track's own (`own`), or else the export's.
fn memory_of<'a>(
    track: Option<&'a LoadedTrack>,
    own: Option<&'a [AnalysisMemoryCue]>,
) -> &'a [AnalysisMemoryCue] {
    own.unwrap_or_else(|| {
        track
            .and_then(|track| track.analysis.as_ref())
            .map_or(&[], |analysis| analysis.view().memory_cues())
    })
}

/// Columns of a lane's strip in internal RAM (`draw_strips`): 25 KiB.
const STRIP_COLUMNS: usize = 64;
/// The strip in internal RAM: 16 of Slint's lines (`ruzina_screen_lines::Stage`), 32 KiB,
/// or a lane's columns in its start.
const STRIP_PIXELS: usize = 16 * WIDTH;
const _: () = assert!(STRIP_COLUMNS * LANE_HEIGHT <= STRIP_PIXELS);

/// Begins copying a block of Slint's lines from the strip into a frame buffer, by the PPA;
/// `wait_block` waits for it. Slint draws its next lines meanwhile, in the strip's other
/// half.
fn start_block(strip: &[u16], frame: &mut [u16], block: ruzina_screen_lines::Block) -> bool {
    mark(MOVE, true);
    // SAFETY: the block lies inside `strip`, `stage_width` to a row (screen-lines makes
    // it so); `frame` is one of the panel's frame buffers and C bounds the block to it.
    // Both stay alive, and screen-lines leaves the block's part of the strip and its rows
    // of the frame alone, until `wait_block` returns.
    let copied = unsafe {
        ruzina_panel_blit_start(
            strip.as_ptr(),
            block.stage_width as u32,
            block.stage_x as u32,
            frame.as_mut_ptr(),
            block.x as u32,
            block.y as u32,
            block.width as u32,
            block.height as u32,
        )
    } == 0;
    mark(MOVE, false);
    copied
}

/// Waits for the block `start_block` began last.
fn wait_block() -> bool {
    mark(MOVE, true);
    // SAFETY: no arguments; C waits on its own semaphore.
    let ended = unsafe { ruzina_panel_blit_wait() } == 0;
    mark(MOVE, false);
    ended
}

/// Where a lane's pixels go: the frame buffer, or a strip that holds columns `first` and
/// up of all the lane's rows, `stride` to a row.
struct Canvas<'a> {
    pixels: &'a mut [u16],
    stride: usize,
    /// The index of the lane's top left pixel, or of the strip's.
    base: usize,
    first: usize,
}

impl<'a> Canvas<'a> {
    fn frame(frame: &'a mut [u16], area: Area) -> Self {
        Self {
            pixels: frame,
            stride: WIDTH,
            base: area.y * WIDTH + area.x,
            first: 0,
        }
    }

    /// The index of the lane's column `x`, at or after `first`, in row `y`.
    fn index(&self, x: usize, y: usize) -> usize {
        self.base + y * self.stride + x - self.first
    }
}

/// Draws columns `columns` of the lane whose left edge shows detail column `left`. Each
/// row is built in internal RAM and written in one copy; rows mirror below the middle.
fn draw_columns(
    canvas: &mut Canvas<'_>,
    area: Area,
    wave: Wave<'_>,
    left: i64,
    columns: core::ops::Range<usize>,
) {
    let width = columns.len();
    if width == 0 {
        return;
    }
    let mut half = [0u8; LANE_WIDTH];
    let mut color = [BACKGROUND; LANE_WIDTH];
    let mut back = [BACKGROUND; LANE_WIDTH];
    // The distance from the middle where the white tip starts; past the column if none.
    let mut tip = [u8::MAX; LANE_WIDTH];
    for (i, x) in columns.clone().enumerate() {
        let at = left + x as i64;
        if (PLAYHEAD_X - 1..=PLAYHEAD_X + 1).contains(&x) {
            (color[i], back[i]) = (PLAYHEAD, PLAYHEAD);
            continue;
        }
        back[i] = wave.grid(at);
        if let Some(mark) = wave.mark(at) {
            back[i] = mark;
            continue;
        }
        if let Some((height, ink, tipped)) = wave.column(at) {
            (half[i], color[i]) = (height, ink);
            if tipped {
                tip[i] = height - 1;
            }
        }
    }
    let middle = LANE_HEIGHT / 2;
    let mut line = [BACKGROUND; LANE_WIDTH];
    for distance in 0..=middle {
        let reach = distance as u8;
        for (pixel, (((&height, &ink), &ground), &tip)) in line[..width]
            .iter_mut()
            .zip(half.iter().zip(&color).zip(&back).zip(&tip))
        {
            *pixel = if height == 0 || reach > height {
                ground
            } else if reach >= tip {
                TIP
            } else {
                ink
            };
        }
        for row in [middle - distance, middle + distance] {
            if row < LANE_HEIGHT {
                let start = canvas.index(columns.start, row);
                canvas.pixels[start..start + width].copy_from_slice(&line[..width]);
            }
        }
    }
    draw_bar_caps(canvas, area, wave, left, columns.clone());
    draw_memory_flags(canvas, area, wave, left, columns.clone());
    draw_cue_flags(canvas, area, wave, left, columns);
}

/// Draws the triangles of the memory cues near columns `columns`, clipped to them and
/// clear of the playhead: at the Hot Cue flags' edge, pointing into the lane. A Hot Cue's
/// flag is drawn over one.
fn draw_memory_flags(
    canvas: &mut Canvas<'_>,
    area: Area,
    wave: Wave<'_>,
    left: i64,
    columns: core::ops::Range<usize>,
) {
    if wave.memory.is_empty() {
        return;
    }
    let at_top = area.y == LANES[0].y;
    let (first, end) = (columns.start as i64, columns.end as i64);
    for centre in first - MEMORY_FLAG_REACH..end + MEMORY_FLAG_REACH {
        if !wave.memory_at(left + centre, false) {
            continue;
        }
        for row in 0..MEMORY_FLAG_HEIGHT {
            // Widest at the edge, a point towards the middle.
            let reach =
                MEMORY_FLAG_REACH * (MEMORY_FLAG_HEIGHT - row) as i64 / MEMORY_FLAG_HEIGHT as i64;
            let y = if at_top { row } else { LANE_HEIGHT - 1 - row };
            for x in (centre - reach).max(first)..=(centre + reach).min(end - 1) {
                let x = x as usize;
                if !(PLAYHEAD_X - 1..=PLAYHEAD_X + 1).contains(&x) {
                    let at = canvas.index(x, y);
                    canvas.pixels[at] = MEMORY;
                }
            }
        }
    }
}

/// Draws the flags of the Hot Cues near columns `columns`, clipped to them and clear of
/// the playhead: a square right of the cue's line, at the edge away from the bar
/// triangles (the top of deck 1's lane, the bottom of deck 2's).
fn draw_cue_flags(
    canvas: &mut Canvas<'_>,
    area: Area,
    wave: Wave<'_>,
    left: i64,
    columns: core::ops::Range<usize>,
) {
    let at_top = area.y == LANES[0].y;
    let (first, end) = (columns.start as i64, columns.end as i64);
    for line in first - CUE_FLAG_WIDTH..end {
        let Some(pad) = wave.cue(left + line) else {
            continue;
        };
        for row in 0..CUE_FLAG_HEIGHT {
            let y = if at_top { row } else { LANE_HEIGHT - 1 - row };
            for x in line.max(first)..(line + CUE_FLAG_WIDTH).min(end) {
                let x = x as usize;
                if !(PLAYHEAD_X - 1..=PLAYHEAD_X + 1).contains(&x) {
                    let at = canvas.index(x, y);
                    canvas.pixels[at] = CUE_COLORS[pad];
                }
            }
        }
    }
}

/// Draws the red triangles of the bar lines near columns `columns`, clipped to them and
/// clear of the playhead. Deck 1's lane has them at the bottom, deck 2's at the top.
fn draw_bar_caps(
    canvas: &mut Canvas<'_>,
    area: Area,
    wave: Wave<'_>,
    left: i64,
    columns: core::ops::Range<usize>,
) {
    let at_bottom = area.y == LANES[0].y;
    let (first, end) = (columns.start as i64, columns.end as i64);
    for centre in first - BAR_CAP_REACH..end + BAR_CAP_REACH {
        if wave.grid(left + centre) != BAR_LINE {
            continue;
        }
        for row in 0..BAR_CAP_HEIGHT {
            // Widest at the edge, a point towards the middle.
            let reach = BAR_CAP_REACH * (BAR_CAP_HEIGHT - row) as i64 / BAR_CAP_HEIGHT as i64;
            let y = if at_bottom {
                LANE_HEIGHT - 1 - row
            } else {
                row
            };
            for x in (centre - reach).max(first)..=(centre + reach).min(end - 1) {
                let x = x as usize;
                if !(PLAYHEAD_X - 1..=PLAYHEAD_X + 1).contains(&x) {
                    let at = canvas.index(x, y);
                    canvas.pixels[at] = BAR_CAP;
                }
            }
        }
    }
}

/// Draws columns `columns` of the lane in `frame`: in strips in internal RAM that the PPA
/// copies into `frame`, so the CPU does not write PSRAM. Without a strip, or once a copy
/// fails, it draws straight into `frame` and drops the strip, and the caller then writes
/// the lane's rows back: a later copy would discard what the CPU wrote there.
fn draw_strips(
    frame: &mut [u16],
    strip: &mut Option<&mut [u16]>,
    area: Area,
    wave: Wave<'_>,
    left: i64,
    columns: core::ops::Range<usize>,
) {
    let mut start = columns.start;
    while start < columns.end {
        let Some(pixels) = strip.as_deref_mut() else {
            draw_columns(
                &mut Canvas::frame(frame, area),
                area,
                wave,
                left,
                start..columns.end,
            );
            return;
        };
        let end = (start + STRIP_COLUMNS).min(columns.end);
        let width = end - start;
        let pixels = &mut pixels[..width * LANE_HEIGHT];
        let mut canvas = Canvas {
            pixels,
            stride: width,
            base: 0,
            first: start,
        };
        draw_columns(&mut canvas, area, wave, left, start..end);
        mark(MOVE, true);
        // SAFETY: the strip holds `width` by LANE_HEIGHT pixels; `frame` is one of the
        // panel's frame buffers and C bounds the block to it.
        let copied = unsafe {
            ruzina_panel_blit(
                canvas.pixels.as_ptr(),
                width as u32,
                0,
                frame.as_mut_ptr(),
                (area.x + start) as u32,
                area.y as u32,
                width as u32,
                LANE_HEIGHT as u32,
            )
        } == 0;
        mark(MOVE, false);
        if copied {
            start = end;
        } else {
            *strip = None;
        }
    }
}

/// What a lane cache holds: a deck's waveform, or its beats in a half of the phase strip
/// spanning `window_ms` of the track, as ticks two columns wide in `color`.
#[derive(Clone, Copy)]
enum Content<'a> {
    Wave(Wave<'a>),
    Ticks {
        beats: &'a [Beat],
        window_ms: i64,
        color: u16,
    },
}

/// Draws track pixels `at` to `at + width` of `content` into columns 0 to `width` of
/// `canvas`, a lane of `area`.
fn paint(canvas: &mut Canvas<'_>, area: Area, content: Content<'_>, at: i64, width: usize) {
    match content {
        Content::Wave(wave) => draw_columns(canvas, area, wave, at, 0..width),
        Content::Ticks {
            beats,
            window_ms,
            color,
        } => {
            let ms = |pixel: i64| pixel * window_ms / LANE_WIDTH as i64;
            let mut line = [PHASE_BACK; STRIP_COLUMNS];
            for (x, ink) in line[..width].iter_mut().enumerate() {
                // A beat in this pixel or the one before: its tick is two columns wide.
                let pixel = at + x as i64;
                let (from, to) = (ms(pixel - 1), ms(pixel + 1));
                let next = beats.partition_point(|beat| i64::from(beat.time_ms) < from);
                if beats
                    .get(next)
                    .is_some_and(|beat| i64::from(beat.time_ms) < to)
                {
                    *ink = color;
                }
            }
            for row in 0..area.height {
                let start = canvas.index(0, row);
                canvas.pixels[start..start + width].copy_from_slice(&line[..width]);
            }
        }
    }
}

/// A lane cache's width: a frame buffer's row, so each cache is a `WIDTH` by its lane's
/// height picture whose column `p mod WIDTH` holds track pixel `p` (`ruzina_lanes_start`).
const CACHE_WIDTH: i64 = WIDTH as i64;
/// Track pixels kept behind the lane's left edge, for a deck that steps back a little.
const CACHE_BEHIND: i64 = 32;
/// Track pixels kept drawn past the lane's right edge: at the largest zoom, about 25
/// refreshes of play, so a long frame of the deck screen does not let the lanes' task run
/// out of columns.
const CACHE_AHEAD: i64 = CACHE_WIDTH - LANE_WIDTH as i64 - CACHE_BEHIND;
/// The cache is topped up once less than this is left past the lane's right edge, so the
/// columns go in batches.
const CACHE_LOW: i64 = CACHE_AHEAD / 2;

/// Where a deck is, for the lanes' task: at `track_us` of its track at esp_timer `at_us`,
/// going at `rate_x10000` / 10000 of normal speed (0 when it stands), in a loop between
/// `looped` (in microseconds of the track) or none.
#[derive(Clone, Copy)]
struct Motion {
    at_us: i64,
    track_us: i64,
    rate_x10000: i32,
    looped: Option<(i64, i64)>,
    window_ms: u32,
}

/// A lane as the lanes' task reads it (`lane_model_t` in display_touch.c, the same
/// layout): the track pixels its front and spare caches hold, and where its deck is.
#[repr(C)]
struct LaneModel {
    lo: i64,
    hi: i64,
    spare_lo: i64,
    spare_hi: i64,
    at_us: i64,
    track_us: i64,
    loop_from_us: i64,
    loop_to_us: i64,
    rate_x10000: i32,
    window_ms: u32,
    revision: u32,
    front: u8,
    shown: bool,
}
const _: () = assert!(core::mem::size_of::<LaneModel>() == 80);

/// What a lane cache was drawn for: the track (or its beats), the time the lane shows,
/// the marks and the memory cue lists shown.
type CacheKey = (usize, i64, u32, u32);

/// A lane as the donor draws it: ring caches the deck screen draws a deck's waveform (or
/// its beats, in the phase strip) into ahead of the playhead. The lanes' task copies the
/// window the lane shows from the front cache into the frame at each refresh. The spare
/// cache takes a window drawn anew, which then becomes the front, and while a loop runs
/// it holds the window from the loop's start, for when the loop goes round.
struct LaneCache {
    /// The lane's number for the lanes' task.
    lane: u32,
    area: Area,
    pixels: [&'static mut [u16]; 2],
    /// Which cache is the front one.
    front: usize,
    key: Option<CacheKey>,
    /// The track pixels the front cache holds, `[lo, hi)`.
    lo: i64,
    hi: i64,
    /// The spare cache's window from a loop's start: what it was drawn for, and its first
    /// track pixel; it holds CACHE_WIDTH pixels from there.
    spare: Option<(CacheKey, i64)>,
    /// Bumped when columns the lane may show are drawn again.
    revision: u32,
    /// The playhead's track pixel when the Loop In shading last followed it.
    shaded_to: Option<i64>,
    /// Whether the lane was shown in the last frame; on showing, its playhead is drawn.
    shown: bool,
    /// The deck's motion as last published, at the scale the front cache holds.
    published: Option<Motion>,
}

impl LaneCache {
    fn new(lane: u32, area: Area, pixels: [&'static mut [u16]; 2]) -> Self {
        Self {
            lane,
            area,
            pixels,
            front: 0,
            key: None,
            lo: 0,
            hi: 0,
            spare: None,
            revision: 0,
            shaded_to: None,
            shown: false,
            published: None,
        }
    }

    /// Stops the lanes' task using the spare cache, before it is drawn over: publishes
    /// again what it last had, without the spare.
    fn drop_spare(&mut self, shown: bool) {
        if self.spare.take().is_some()
            && let Some(motion) = self.published
        {
            self.publish(shown, motion);
        }
    }

    /// Hides a shown lane at once, as last published: a page or cover is about to be drawn
    /// over it. The caller then waits for the lanes' task (`ruzina_lanes_settle`).
    fn hide(&mut self) {
        if self.shown
            && let Some(motion) = self.published
        {
            self.publish(false, motion);
            self.shown = false;
        }
    }

    /// Tells the lanes' task what the caches hold and where the deck is.
    fn publish(&mut self, shown: bool, motion: Motion) {
        self.published = Some(motion);
        let (loop_from_us, loop_to_us) = motion.looped.unwrap_or((0, 0));
        let (spare_lo, spare_hi) = self
            .spare
            .filter(|&(key, _)| Some(key) == self.key)
            .map_or((0, 0), |(_, lo)| (lo, lo + CACHE_WIDTH));
        let model = LaneModel {
            lo: self.lo,
            hi: self.hi,
            spare_lo,
            spare_hi,
            at_us: motion.at_us,
            track_us: motion.track_us,
            loop_from_us,
            loop_to_us,
            rate_x10000: motion.rate_x10000,
            window_ms: motion.window_ms,
            revision: self.revision,
            front: self.front as u8,
            shown,
        };
        // SAFETY: C copies the model under its lock before this returns.
        unsafe { ruzina_lanes_publish(self.lane, &model) };
    }

    /// Brings the caches to the lane at track pixel `left` and tells the lanes' task. A
    /// loop gone round makes the spare cache the front one. A new track, zoom or marks, or
    /// a jump, is drawn whole into the spare cache, which then becomes the front; else the
    /// front one is topped up ahead (or behind, for a deck going back) and follows the
    /// playhead with the Loop In shading. While a loop runs, whose window from its start
    /// (`loop_left`) the front cache does not hold, the spare one holds it. Columns are
    /// given up before they are drawn over, and offered once they are in.
    #[allow(clippy::too_many_arguments)]
    fn update(
        &mut self,
        gate: &mut Gate,
        strip: &mut Option<&mut [u16]>,
        content: Content<'_>,
        left: i64,
        key: CacheKey,
        shown: bool,
        motion: Motion,
        loop_left: Option<i64>,
    ) {
        let lane_end = left + LANE_WIDTH as i64;
        let holds = |lo: i64, hi: i64| left >= lo && lane_end <= hi;
        // The loop went round: the spare cache holds its start.
        if let Some((spare_key, lo)) = self.spare
            && self.key == Some(key)
            && spare_key == key
            && !holds(self.lo, self.hi)
            && holds(lo, lo + CACHE_WIDTH)
        {
            self.front = 1 - self.front;
            (self.lo, self.hi) = (lo, lo + CACHE_WIDTH);
            self.spare = None;
            self.revision = self.revision.wrapping_add(1);
            // Before the old front cache, now the spare, can be drawn over.
            self.publish(shown, motion);
        }
        // A move the cache cannot follow by topping up: back past its margin, or forward past
        // what it holds. Drawn whole into the spare cache, as a new zoom is; topped up, the
        // lanes' task would be told the new place before its columns were in, and miss the
        // refreshes until they were (about once in 80 s on s199p).
        let jumped = left < self.lo - CACHE_BEHIND || lane_end > self.hi;
        if self.key != Some(key) || jumped {
            // The lanes' task keeps the front cache meanwhile; it stops using the spare.
            self.drop_spare(shown);
            let back = 1 - self.front;
            let lo = left - CACHE_BEHIND;
            gate.run(Step::Columns, || {
                draw_cache(
                    &mut *self.pixels[back],
                    strip,
                    self.area,
                    content,
                    lo..lo + CACHE_WIDTH,
                );
            });
            self.front = back;
            self.key = Some(key);
            (self.lo, self.hi) = (lo, lo + CACHE_WIDTH);
            self.revision = self.revision.wrapping_add(1);
            self.shaded_to = None;
            self.publish(shown, motion);
        }
        let front = self.front;
        let (want_lo, want_hi) = (left - CACHE_BEHIND, lane_end + CACHE_AHEAD);
        if want_lo < self.lo {
            self.hi = self.hi.min(want_lo + CACHE_WIDTH);
            // The place last published until the columns behind are in: it is still held.
            let published = self.published.unwrap_or(motion);
            self.publish(shown, published);
            let range = want_lo..self.lo;
            gate.run(Step::Columns, || {
                draw_cache(&mut *self.pixels[front], strip, self.area, content, range);
            });
            self.lo = want_lo;
        }
        if self.hi - lane_end < CACHE_LOW {
            self.lo = self.lo.max(want_hi - CACHE_WIDTH);
            self.publish(shown, motion);
            let range = self.hi..want_hi;
            gate.run(Step::Columns, || {
                draw_cache(&mut *self.pixels[front], strip, self.area, content, range);
            });
            self.hi = want_hi;
        }
        // The shading from a Loop In to the playhead: the columns the playhead passed.
        let shading = match content {
            Content::Wave(wave) => wave.marks.pending_in.is_some(),
            Content::Ticks { .. } => false,
        };
        if shading {
            let playhead = left + PLAYHEAD_X as i64;
            let from = self.shaded_to.unwrap_or(playhead);
            let range =
                (from.min(playhead) - 1).max(self.lo)..(from.max(playhead) + 2).min(self.hi);
            if !range.is_empty() {
                gate.run(Step::Columns, || {
                    draw_cache(&mut *self.pixels[front], strip, self.area, content, range);
                });
                self.revision = self.revision.wrapping_add(1);
            }
            self.shaded_to = Some(playhead);
        } else {
            self.shaded_to = None;
        }
        // A running loop's start, unless the front cache holds it: in the spare cache.
        let start = loop_left
            .map(|start| start - CACHE_BEHIND)
            .filter(|&lo| lo < self.lo || lo + CACHE_WIDTH - CACHE_AHEAD > self.hi);
        match start {
            Some(lo) if self.spare != Some((key, lo)) => {
                // The lanes' task stops using the spare before it is drawn over.
                self.drop_spare(shown);
                let back = 1 - front;
                gate.run(Step::Columns, || {
                    draw_cache(
                        &mut *self.pixels[back],
                        strip,
                        self.area,
                        content,
                        lo..lo + CACHE_WIDTH,
                    );
                });
                self.spare = Some((key, lo));
            }
            Some(_) => {}
            None => self.spare = None,
        }
        if shown != self.shown {
            // Shown again: the lanes' task copies it whole.
            self.revision = self.revision.wrapping_add(1);
        }
        self.publish(shown, motion);
    }
}

/// Draws track pixels `range` of `content` into the ring cache `cache` of a lane of `area`,
/// in strips in internal RAM that the PPA copies in, so the CPU does not write PSRAM.
/// Without a strip, or once a copy fails, it draws straight into the cache and writes it
/// back.
fn draw_cache(
    cache: &mut [u16],
    strip: &mut Option<&mut [u16]>,
    area: Area,
    content: Content<'_>,
    range: core::ops::Range<i64>,
) {
    let mut at = range.start;
    while at < range.end {
        let column = at.rem_euclid(CACHE_WIDTH);
        let end = range
            .end
            .min(at + STRIP_COLUMNS as i64)
            .min(at + CACHE_WIDTH - column);
        let width = (end - at) as usize;
        let column = column as usize;
        if let Some(pixels) = strip.as_deref_mut() {
            let pixels = &mut pixels[..width * area.height];
            let mut canvas = Canvas {
                pixels,
                stride: width,
                base: 0,
                first: 0,
            };
            paint(&mut canvas, area, content, at, width);
            mark(MOVE, true);
            // SAFETY: the strip holds `width` by `area.height` pixels and the cache is a
            // lane cache of that height from `ruzina_lanes_start`; C bounds the block to
            // both.
            let copied = unsafe {
                ruzina_lanes_blit(
                    canvas.pixels.as_ptr(),
                    width as u32,
                    0,
                    cache.as_mut_ptr(),
                    column as u32,
                    width as u32,
                    area.height as u32,
                )
            } == 0;
            mark(MOVE, false);
            if !copied {
                *strip = None;
                continue;
            }
        } else {
            let mut canvas = Canvas {
                pixels: &mut *cache,
                stride: WIDTH,
                base: column,
                first: 0,
            };
            paint(&mut canvas, area, content, at, width);
            // The cache has a frame buffer's rows: its `area.height` rows go back.
            flush(cache, 0, area.height);
        }
        at = end;
    }
}

/// Draws a lane's playhead into `frame`: its three columns, which the lanes' task leaves
/// alone.
fn draw_playhead(frame: &mut [u16], strip: &mut Option<&mut [u16]>, area: Area) {
    let x = area.x + PLAYHEAD_X - 1;
    if let Some(pixels) = strip.as_deref_mut() {
        let pixels = &mut pixels[..3 * LANE_HEIGHT];
        pixels.fill(PLAYHEAD);
        // SAFETY: the strip holds 3 by LANE_HEIGHT pixels; `frame` is the panel's frame
        // buffer and C bounds the block to it.
        let copied = unsafe {
            ruzina_panel_blit(
                pixels.as_ptr(),
                3,
                0,
                frame.as_mut_ptr(),
                x as u32,
                area.y as u32,
                3,
                LANE_HEIGHT as u32,
            )
        } == 0;
        if copied {
            return;
        }
        *strip = None;
    }
    for row in 0..LANE_HEIGHT {
        let start = (area.y + row) * WIDTH + x;
        frame[start..start + 3].fill(PLAYHEAD);
    }
    flush(frame, area.y, LANE_HEIGHT);
}

/// Draws a channel meter with `lit` of its ten segments lit from the bottom: green, then
/// amber from the eighth, red at the top. Its rows go through `strip` and the PPA: its
/// cache lines reach into the lane, which the lanes' task writes in memory meanwhile, and
/// one written back from the CPU would put old lane pixels over the new. Without a strip,
/// or once a copy fails, it is drawn straight into `frame` and written back at once.
fn draw_meter(frame: &mut [u16], strip: &mut Option<&mut [u16]>, area: Area, lit: i32) {
    let color = |row: usize| {
        // Segment 9 is at the top; each is 11 rows with a 3-row gap below.
        let segment = 9 - (row / 14) as i32;
        if row % 14 >= 11 {
            PANEL
        } else if segment >= lit {
            METER_OFF
        } else if segment >= 9 {
            METER_RED
        } else if segment >= 7 {
            METER_AMBER
        } else {
            METER_GREEN
        }
    };
    if let Some(pixels) = strip.as_deref_mut() {
        let pixels = &mut pixels[..area.width * area.height];
        for (row, line) in pixels.chunks_exact_mut(area.width).enumerate() {
            line.fill(color(row));
        }
        // SAFETY: the strip holds the meter's pixels; `frame` is the panel's frame buffer
        // and C bounds the block to it.
        let copied = unsafe {
            ruzina_panel_blit(
                pixels.as_ptr(),
                area.width as u32,
                0,
                frame.as_mut_ptr(),
                area.x as u32,
                area.y as u32,
                area.width as u32,
                area.height as u32,
            )
        } == 0;
        if copied {
            return;
        }
        *strip = None;
    }
    for row in 0..area.height {
        let start = (area.y + row) * WIDTH + area.x;
        frame[start..start + area.width].fill(color(row));
    }
    flush(frame, area.y, area.height);
}

/// Draws the phase strip: each deck's beats as two-column ticks in its half, a line between
/// the halves and the playhead in the middle. Its rows go through `strip` in internal RAM and
/// the PPA copies them in, so the CPU does not write PSRAM during a fill; without a strip,
/// or once a copy fails, they go straight into `frame` and are written back.
fn draw_phase(frame: &mut [u16], strip: Option<&mut [u16]>, ticks: [Ticks; 2]) {
    let mut plain = [PHASE_BACK; LANE_WIDTH];
    let mut middle = [PHASE_MIDDLE; LANE_WIDTH];
    let mut halves = [[PHASE_BACK; LANE_WIDTH]; 2];
    for (deck, half) in halves.iter_mut().enumerate() {
        for &column in ticks[deck].columns() {
            let column = usize::from(column);
            half[column..(column + 2).min(LANE_WIDTH)].fill(PHASE_TICKS[deck]);
        }
    }
    let [upper, lower] = &mut halves;
    for row in [&mut plain, &mut middle, upper, lower] {
        row[PLAYHEAD_X - 1..=PLAYHEAD_X + 1].fill(PHASE_PLAYHEAD);
    }
    let line = |row: usize| match row {
        2..=10 => &halves[0],
        11..=12 => &middle,
        13..=21 => &halves[1],
        _ => &plain,
    };
    let mut row = 0;
    if let Some(pixels) = strip {
        // As many whole rows as the strip holds, a block at a time.
        let rows = (pixels.len() / PHASE.width).min(PHASE.height);
        while row < PHASE.height {
            let count = rows.min(PHASE.height - row);
            for (index, block) in pixels[..count * PHASE.width]
                .chunks_exact_mut(PHASE.width)
                .enumerate()
            {
                block.copy_from_slice(line(row + index));
            }
            mark(MOVE, true);
            // SAFETY: the strip holds `count` rows of PHASE.width pixels; `frame` is one of
            // the panel's frame buffers and C bounds the block to it.
            let copied = unsafe {
                ruzina_panel_blit(
                    pixels.as_ptr(),
                    PHASE.width as u32,
                    0,
                    frame.as_mut_ptr(),
                    PHASE.x as u32,
                    (PHASE.y + row) as u32,
                    PHASE.width as u32,
                    count as u32,
                )
            } == 0;
            mark(MOVE, false);
            if !copied {
                break;
            }
            row += count;
        }
    }
    if row < PHASE.height {
        for row in row..PHASE.height {
            let start = (PHASE.y + row) * WIDTH + PHASE.x;
            frame[start..start + PHASE.width].copy_from_slice(line(row));
        }
        flush(frame, PHASE.y + row, PHASE.height - row);
    }
}

/// What the overview marks: the track's memory cues and the deck's Hot Cues.
struct MiniMarks<'a> {
    memory: &'a [AnalysisMemoryCue],
    cues: [Option<u32>; 8],
}

/// A Hot Cue on the overview: a line through it in the pad's colour and, at its top, a
/// flag `MINI_FLAG_WIDTH` by `MINI_FLAG_HEIGHT` to the right of the line, as the lanes have
/// them (the owner asked for them, 2026-11-26).
const MINI_FLAG_WIDTH: usize = 6;
const MINI_FLAG_HEIGHT: usize = 7;

/// Draws the whole-track overview, shaded up to the playhead at `x`, with each memory
/// cue of a track `duration_ms` long marked at its top and bottom, and each Hot Cue as a
/// line with a flag.
fn draw_mini(
    frame: &mut [u16],
    area: Area,
    preview: &[WaveformColumn],
    x: Option<usize>,
    marks: MiniMarks<'_>,
    duration_ms: u32,
) {
    let middle = area.height / 2;
    let mut heights = [0u32; 512];
    let mut colors = [BACKGROUND; 512];
    let mut marked = [false; 512];
    let mut cue_lines: [Option<u16>; 512] = [None; 512];
    let mut flags: [Option<u16>; 512] = [None; 512];
    let column_of = |ms: u32| {
        (u64::from(ms.min(duration_ms)) * (area.width as u64 - 1) / u64::from(duration_ms)) as usize
    };
    if duration_ms != 0 {
        for cue in marks.memory {
            if let Some(mark) = marked.get_mut(column_of(cue.start_ms)) {
                *mark = true;
            }
        }
        for (pad, cue) in marks.cues.iter().enumerate() {
            let Some(ms) = *cue else { continue };
            let column = column_of(ms);
            if let Some(line) = cue_lines.get_mut(column) {
                *line = Some(CUE_COLORS[pad]);
            }
            let end = (column + MINI_FLAG_WIDTH).min(area.width);
            for flag in &mut flags[column..end.max(column)] {
                *flag = Some(CUE_COLORS[pad]);
            }
        }
    }
    for column in 0..area.width {
        if let Some(entry) = preview.get(column * preview.len() / area.width.max(1)) {
            // Half the overview's height, less a row, for a full-scale column.
            let half = (area.height as u32 / 2).saturating_sub(1);
            heights[column] = u32::from(entry.peak) * half / u32::from(u16::MAX);
            colors[column] = if x.is_some_and(|x| column < x) {
                PLAYED_SHADE
            } else {
                ink(*entry).1
            };
        }
    }
    for row in 0..area.height {
        let distance = row.abs_diff(middle) as u32;
        let edge = row < MINI_MEMORY_ROWS || row >= area.height - MINI_MEMORY_ROWS;
        let start = (area.y + row) * WIDTH + area.x;
        for column in 0..area.width {
            frame[start + column] = if x == Some(column) {
                MINI_PLAYHEAD
            } else if let Some(flag) = flags[column].filter(|_| row < MINI_FLAG_HEIGHT) {
                flag
            } else if let Some(line) = cue_lines[column] {
                line
            } else if edge && marked[column] {
                MEMORY
            } else if heights[column] != 0 && distance <= heights[column] {
                colors[column]
            } else {
                BACKGROUND
            };
        }
    }
    flush(frame, area.y, area.height);
}

/// Writes `rows` rows of the buffer `frame` back from cache, for the panel's DMA.
fn flush(frame: &mut [u16], y: usize, rows: usize) {
    mark(FLUSH, true);
    // SAFETY: `frame` is one of the two frame buffers; C bounds the rows to it.
    unsafe { ruzina_panel_flush(frame.as_mut_ptr(), y as u32, rows as u32) };
    mark(FLUSH, false);
}

#[derive(Clone, Copy, Default)]
struct Times {
    count: u32,
    worst: u32,
    total: u64,
}

impl Times {
    fn add(&mut self, us: u32) {
        self.count += 1;
        self.worst = self.worst.max(us);
        self.total += u64::from(us);
    }
    fn report(&mut self, event: u32) {
        if self.count != 0 {
            let average = (self.total / u64::from(self.count)) as u32;
            // SAFETY: diagnostic telemetry passes three u32 values only.
            unsafe {
                ruzina_bridge_load_report(self.count, event, self.worst);
                ruzina_bridge_load_report(self.count, event + 10, average);
            }
        }
        *self = Self::default();
    }
}

/// An overview as drawn: the track's catalog index, the playhead column and the Hot Cues' revision.
type MiniState = (u32, Option<usize>, u32);

/// One deck's texts and flags, as last handed to Slint.
#[derive(Clone, Default, PartialEq)]
struct DeckTexts {
    title: alloc::string::String,
    elapsed: alloc::string::String,
    remaining: alloc::string::String,
    bpm: alloc::string::String,
    pitch: alloc::string::String,
    key: alloc::string::String,
    status: &'static str,
    playing: bool,
    master_tempo: bool,
    quantize: bool,
    /// In the track's last `ENDING_MS`.
    ending: bool,
}

/// All a deck's texts are made of, to the second they show: compared each frame in
/// their place, so the texts (strings on the PSRAM heap) are built only when it changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TextsKey {
    track: Option<u32>,
    flags: u32,
    elapsed_s: u32,
    left_s: u32,
    bpm_x100: u32,
    pitch_centipercent: i32,
    ending: bool,
}

fn texts_key(track: Option<&LoadedTrack>, deck: DeckSnapshot) -> TextsKey {
    let loaded = deck.has(deck_view::LOADED);
    let duration = track.map_or(0, |track| track.duration_ms);
    let timed = loaded && duration != 0;
    let left_ms = duration.saturating_sub(deck.position_ms);
    TextsKey {
        track: track.map(|track| track.serial),
        flags: deck.flags
            & (deck_view::LOADED
                | deck_view::PLAYING
                | deck_view::SYNC
                | deck_view::LOOPING
                | deck_view::MASTER_TEMPO
                | deck_view::QUANTIZE),
        elapsed_s: if loaded { deck.position_ms / 1_000 } else { 0 },
        left_s: if timed { left_ms.div_ceil(1_000) } else { 0 },
        bpm_x100: deck.bpm_x100,
        pitch_centipercent: deck.pitch_centipercent,
        ending: timed && left_ms <= ENDING_MS,
    }
}

/// The texts [`texts_key`] stands for: change one, and change the other.
fn texts(track: Option<&LoadedTrack>, deck: DeckSnapshot) -> DeckTexts {
    let loaded = deck.has(deck_view::LOADED);
    let duration = track.map_or(0, |track| track.duration_ms);
    let title = track.map_or_else(alloc::string::String::new, |track| {
        if track.title.is_empty() {
            track.artist.clone()
        } else {
            track.title.clone()
        }
    });
    DeckTexts {
        title,
        // With no track (or no length), the times read as a loaded track's at its start,
        // so the deck card keeps its layout (the owner asked, 2026-12-06).
        elapsed: if loaded {
            deck_view::clock(deck.position_ms)
        } else {
            deck_view::clock(0)
        },
        remaining: if loaded && duration != 0 {
            deck_view::remaining(deck.position_ms, duration)
        } else {
            deck_view::remaining(0, 0)
        },
        bpm: deck_view::bpm(deck.bpm_x100, deck.pitch_centipercent),
        pitch: deck_view::pitch(deck.pitch_centipercent),
        key: track.map_or_else(alloc::string::String::new, |track| track.key.clone()),
        status: if !loaded {
            "EMPTY"
        } else if deck.has(deck_view::SYNC) {
            "SYNC"
        } else if deck.has(deck_view::LOOPING) {
            "LOOP"
        } else {
            ""
        },
        playing: deck.has(deck_view::PLAYING),
        master_tempo: deck.has(deck_view::MASTER_TEMPO),
        quantize: deck.has(deck_view::QUANTIZE),
        ending: loaded && duration != 0 && duration.saturating_sub(deck.position_ms) <= ENDING_MS,
    }
}

fn show_texts(ui: &Overview, deck: usize, texts: &DeckTexts) {
    let title = texts.title.as_str().into();
    let elapsed = texts.elapsed.as_str().into();
    let remaining = texts.remaining.as_str().into();
    let bpm = texts.bpm.as_str().into();
    let pitch = texts.pitch.as_str().into();
    let key = texts.key.as_str().into();
    let status = texts.status.into();
    if deck == 0 {
        ui.set_title_1(title);
        ui.set_elapsed_1(elapsed);
        ui.set_remaining_1(remaining);
        ui.set_bpm_1(bpm);
        ui.set_pitch_1(pitch);
        ui.set_key_1(key);
        ui.set_status_1(status);
        ui.set_playing_1(texts.playing);
        ui.set_master_tempo_1(texts.master_tempo);
        ui.set_quantize_1(texts.quantize);
        ui.set_ending_1(texts.ending);
    } else {
        ui.set_title_2(title);
        ui.set_elapsed_2(elapsed);
        ui.set_remaining_2(remaining);
        ui.set_bpm_2(bpm);
        ui.set_pitch_2(pitch);
        ui.set_key_2(key);
        ui.set_status_2(status);
        ui.set_playing_2(texts.playing);
        ui.set_master_tempo_2(texts.master_tempo);
        ui.set_quantize_2(texts.quantize);
        ui.set_ending_2(texts.ending);
    }
}

use crate::media_signal::StickState as StickNote;

/// The Library page as shown: the catalog version, the shelf, the level, the first row,
/// the selection, each deck's track, and the stick's note (while it is gone or failed,
/// its tracks cannot load).
type LibraryState = (
    u32,
    // The playlist tree's generation (`deck_view::shelf_generation`).
    u32,
    deck_view::Level,
    u32,
    Option<u32>,
    [u32; 2],
    StickNote,
    // The view's version (sort and filter), and the reference deck's key for the colours.
    u32,
    Option<Camelot>,
    // The stick shown (0 USB 1, 1 USB 2), and which sticks are in.
    usize,
    [bool; 2],
);

/// Shows the Library page's level from row `first`: the selected row, and each track's
/// decks.
///
/// The page's model lasts: only the lines that differ are replaced, so moving the
/// selection redraws two rows, not the page.
///
/// Returns whether any row changed, and the count to show under the buttons ("3 / 25").
/// The caller shows the count only in a frame where no row changes: Slint keeps at most a
/// few dirty rectangles, and a row and the count, drawn in one frame, merged into one
/// that took every row between them, 45 to 70 ms a step (s208p, s230p).
fn show_library(
    ui: &Overview,
    model: &slint::VecModel<LibraryLine>,
    rows: &[LibraryRow],
    state: LibraryState,
) -> (bool, Option<slint::SharedString>, Option<deck_view::Row>) {
    use deck_view::{Level, Row};
    use slint::Model;
    let (_, _, level, first, selected, decks, note, _, reference_key, stick, sticks_in) = state;
    ui.set_library_stick(stick as i32);
    ui.set_library_usb_1(sticks_in[0]);
    ui.set_library_usb_2(sticks_in[1]);
    let len = deck_view::level_len(level);
    // The rows are drawn while the playlist tree is read, so a tree taken down meanwhile
    // waits for them.
    let mut highlighted = None;
    let changed = deck_view::with_shelf(|shelf| {
        let lines = (first..len.min(first + LIBRARY_ROWS)).filter_map(|index| {
            let identity = deck_view::row_at(level, index)?;
            let line = match identity {
                Row::Track(track) => {
                    let row = rows.get(track as usize)?;
                    let on = |deck: usize| decks[deck] == track;
                    LibraryLine {
                        number: alloc::format!("{}", index + 1).into(),
                        title: if row.title.is_empty() {
                            row.artist.as_str().into()
                        } else {
                            row.title.as_str().into()
                        },
                        artist: row.artist.as_str().into(),
                        bpm: deck_view::bpm(row.bpm_x100, 0).into(),
                        key: row.key.as_str().into(),
                        fit: match library_view::key_fit(reference_key, &row.key) {
                            KeyFit::Unknown => 0,
                            KeyFit::Fits => 1,
                            KeyFit::Plus2 => 2,
                            KeyFit::Plus7 => 3,
                            KeyFit::Clash => 4,
                        },
                        time: deck_view::clock(row.duration_ms).into(),
                        decks: match (on(0), on(1)) {
                            (true, true) => "D1 D2",
                            (true, false) => "D1",
                            (false, true) => "D2",
                            (false, false) => "",
                        }
                        .into(),
                        selected: false,
                        kind: 0,
                    }
                }
                Row::Node(node) => {
                    let node = shelf?.nodes.get(node as usize)?;
                    let (count, what) = if node.folder {
                        (node.children.len(), "FOLDER")
                    } else {
                        (node.tracks.len(), "PLAYLIST")
                    };
                    LibraryLine {
                        number: alloc::format!("{}", index + 1).into(),
                        title: node.name.as_str().into(),
                        artist: alloc::format!("{what}  {count}").into(),
                        kind: if node.folder { 1 } else { 2 },
                        ..LibraryLine::default()
                    }
                }
            };
            if selected == Some(index) {
                highlighted = Some(identity);
            }
            Some(LibraryLine {
                selected: selected == Some(index),
                ..line
            })
        });
        let mut count = 0;
        let mut changed = false;
        for (row, line) in lines.enumerate() {
            count = row + 1;
            if row >= model.row_count() {
                model.push(line);
                changed = true;
            } else if model.row_data(row).as_ref() != Some(&line) {
                model.set_row_data(row, line);
                changed = true;
            }
        }
        while model.row_count() > count {
            model.remove(model.row_count() - 1);
            changed = true;
        }
        changed
    });
    // The media went away, or the stick in the slot cannot be read: the rows stay as they
    // were read, but none of them loads. A USB stick put back is read again from the
    // start; an SD card needs an app restart.
    let message = match note {
        StickNote::Empty | StickNote::Ready => None,
        StickNote::Reading => Some(("READING", "PLEASE WAIT")),
        StickNote::Unsupported => Some(("CHECK VOLUME", "USE EXFAT")),
        StickNote::CatalogError => Some(("CATALOG ERROR", "CHECK EXPORT")),
        StickNote::Removed => {
            // SAFETY: reads a build constant.
            let again = unsafe { ruzina_media_reinsertable() };
            Some((
                "MEDIA REMOVED",
                if again {
                    "PUT IT BACK"
                } else {
                    "RESTART NEEDED"
                },
            ))
        }
        StickNote::ReadError => Some(("STICK FAILED", "PULL IT OUT")),
    };
    if let Some((heading, count)) = message {
        ui.set_library_count(count.into());
        ui.set_library_heading(heading.into());
        ui.set_library_has_playlists(deck_view::level_len(Level::Top) != 0);
        ui.set_library_in_playlists(level != Level::All);
        return (changed, None, None);
    }
    let count_text = match selected {
        Some(index) => alloc::format!("{} / {}", index + 1, len).into(),
        None if level == Level::All => "NO TRACKS".into(),
        None => "EMPTY".into(),
    };
    let mut heading = alloc::string::String::from(match level {
        Level::All => "ALL TRACKS",
        Level::Top | Level::Node(_) => "PLAYLISTS",
    });
    deck_view::push_path(&mut heading);
    ui.set_library_heading(heading.into());
    ui.set_library_has_playlists(deck_view::level_len(Level::Top) != 0);
    ui.set_library_in_playlists(level != Level::All);
    (changed, Some(count_text), highlighted)
}

/// The Library page's first row: when the selection leaves the page, the list turns a
/// whole page, so scrolling redraws every row once a page rather than at every step (a
/// page of text takes about 100 ms to draw).
fn library_first(first: u32, selected: u32, len: u32) -> u32 {
    let first = if selected < first || selected >= first + LIBRARY_ROWS {
        selected - selected % LIBRARY_ROWS
    } else {
        first
    };
    first.min(len.saturating_sub(LIBRARY_ROWS))
}

/// Shows deck `deck`'s cover, `COVER_EDGE` square in RGB565, or none.
fn show_cover(ui: &Overview, deck: usize, cover: Option<&[u16]>) {
    let edge = u32::from(deck_view::COVER_EDGE);
    let image = cover
        .filter(|pixels| pixels.len() == (edge * edge) as usize)
        .map(|pixels| {
            let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(edge, edge);
            for (out, &pixel) in buffer.make_mut_slice().iter_mut().zip(pixels) {
                let (r, g, b) = (pixel >> 11, pixel >> 5 & 0x3f, pixel & 0x1f);
                *out = slint::Rgb8Pixel {
                    r: (r << 3 | r >> 2) as u8,
                    g: (g << 2 | g >> 4) as u8,
                    b: (b << 3 | b >> 2) as u8,
                };
            }
            slint::Image::from_rgb8(buffer)
        });
    let shown = image.is_some();
    let image = image.unwrap_or_default();
    if deck == 0 {
        ui.set_cover_1(image);
        ui.set_has_cover_1(shown);
    } else {
        ui.set_cover_2(image);
        ui.set_has_cover_2(shown);
    }
}

/// The Hot Cues page as shown: each deck's cues by pad, and whether it has a track.
type CueState = [([Option<u32>; 8], bool); 2];

/// Shows each deck's eight pads: the cue's time, or how to set one.
fn show_cues(ui: &Overview, state: CueState) {
    for (deck, (cues, loaded)) in state.into_iter().enumerate() {
        let tiles: alloc::vec::Vec<CueTile> = (0..8)
            .map(|pad| {
                let [red, green, blue] = CUE_RGB[pad];
                CueTile {
                    letter: alloc::format!("{}", char::from(b'A' + pad as u8)).into(),
                    time: match cues[pad] {
                        Some(ms) => {
                            alloc::format!("{}.{}", deck_view::clock(ms), ms / 100 % 10).into()
                        }
                        None if loaded => "TAP TO SET".into(),
                        None => "".into(),
                    },
                    set: cues[pad].is_some(),
                    tint: slint::Color::from_rgb_u8(red, green, blue),
                }
            })
            .collect();
        let tiles = slint::ModelRc::new(slint::VecModel::from(tiles));
        if deck == 0 {
            ui.set_cues_1(tiles);
            ui.set_loaded_1(loaded);
        } else {
            ui.set_cues_2(tiles);
            ui.set_loaded_2(loaded);
        }
    }
}

/// Lists a deck's memory cues on the Hot Cues page: each number, its time, and whether it
/// is a loop. `own` is the track's own list, which RESET can take back.
fn show_memory(
    ui: &Overview,
    deck: usize,
    track: Option<&LoadedTrack>,
    own: Option<&[AnalysisMemoryCue]>,
) {
    let lines: alloc::vec::Vec<MemoryLine> = memory_of(track, own)
        .iter()
        .enumerate()
        .map(|(n, cue)| MemoryLine {
            number: alloc::format!("{}", n + 1).into(),
            time: alloc::format!(
                "{}.{}",
                deck_view::clock(cue.start_ms),
                cue.start_ms / 100 % 10
            )
            .into(),
            looped: cue.end_ms.is_some(),
        })
        .collect();
    let lines = slint::ModelRc::new(slint::VecModel::from(lines));
    if deck == 0 {
        ui.set_memory_1(lines);
        ui.set_memory_own_1(own.is_some());
    } else {
        ui.set_memory_2(lines);
        ui.set_memory_own_2(own.is_some());
    }
}

fn show_fx(ui: &Overview, fx: FxSnapshot) {
    ui.set_fx_effect(fx.effect_name().into());
    ui.set_fx_beat(fx.beat_name().into());
    ui.set_fx_depth(fx.depth_percent());
    ui.set_fx_target(i32::from(fx.target));
    ui.set_fx_on(fx.on);
}

/// Runs the UI on this task. It draws into the buffer the panel shows, as the donor does:
/// Slint what changed, Rust the meters, phase strip and overviews, and the lanes' caches,
/// which a task above this one copies into it at each refresh (`LaneCache`). On s195p,
/// drawing into the other buffer and swapping them, a frame that ran long held both lanes
/// for a refresh and then jumped them twice as far.
///
/// # Safety
/// `shown` must be the panel's `1024 * 600` RGB565 frame buffer, written by no other code
/// but the lanes' task.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_slint_run(shown: *mut u16) {
    // This task's small allocations come from a pool, and the slow-frame log counts
    // them (`idf_alloc`).
    crate::idf_alloc::serve_task();
    // Slint redraws what changed in the one buffer.
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
    if slint::platform::set_platform(Box::new(Board {
        window: window.clone(),
    }))
    .is_err()
    {
        return;
    }
    let Ok(ui) = Overview::new() else { return };
    if ui.show().is_err() {
        return;
    }
    ui.on_play(|deck| {
        deck_view::TOUCH.push(deck as usize & 1, deck_view::TouchControl::Play);
    });
    ui.on_cue(|deck, down| {
        deck_view::TOUCH.push(deck as usize & 1, deck_view::TouchControl::Cue(down));
    });
    ui.on_overview_seek(|deck, across| {
        let deck = deck as usize & 1;
        if let Some(tap) = deck_view::overview_tap(deck, across) {
            deck_view::TOUCH.push(deck, tap);
        }
    });
    // The Library page's first row, which a tap counts from.
    let library_top = Rc::new(core::cell::Cell::new(0u32));
    let top = library_top.clone();
    ui.on_pick(move |row| {
        let index = top.get() + row.max(0) as u32;
        // A second tap on a selected folder or playlist opens it.
        let node = matches!(
            deck_view::row_at(deck_view::level(), index),
            Some(deck_view::Row::Node(_))
        );
        if node && deck_view::selected() == Some(index) {
            deck_view::TOUCH.push(0, deck_view::TouchControl::LibraryOpen);
        } else {
            deck_view::select(index);
        }
    });
    // The Library's sort and BPM filter, which the screen task applies (`library_view`).
    let library_sort: Rc<core::cell::Cell<Option<Sort>>> = Rc::default();
    let sort = library_sort.clone();
    ui.on_library_sort(move |column| {
        if let Some(column) = Column::from_index(column) {
            sort.set(Some(library_view::tap(sort.get(), column)));
        }
    });
    let bpm_filter: Rc<core::cell::Cell<bool>> = Rc::default();
    let filter = bpm_filter.clone();
    ui.on_library_bpm_filter_toggled(move || filter.set(!filter.get()));
    ui.on_library_playlists(|| {
        deck_view::TOUCH.push(0, deck_view::TouchControl::LibraryPlaylists);
    });
    ui.on_library_show_stick(|stick| {
        deck_view::TOUCH.push(0, deck_view::TouchControl::LibraryStick(stick as u8 & 1));
    });
    let shown_load = Rc::new(core::cell::Cell::new(None));
    let target = shown_load.clone();
    ui.on_load(move |deck| {
        if let Some(load) = target.get() {
            deck_view::TOUCH.push(deck as usize & 1, deck_view::TouchControl::Load(load));
        }
    });
    ui.on_fx(|kind, value| {
        use deck_view::FxTouch;
        let value = value.clamp(0.0, 127.0) as u8;
        let fx = match kind {
            0 => FxTouch::Effect(value),
            1 => FxTouch::Beat(value),
            2 => FxTouch::Target(value),
            // A drag along the depth bar sends only depths the engine does not have.
            3 if FxSnapshot::unpack(deck_view::FX.load(core::sync::atomic::Ordering::Relaxed))
                .depth
                == value =>
            {
                return;
            }
            3 => FxTouch::Depth(value),
            _ => FxTouch::On,
        };
        deck_view::TOUCH.push(0, deck_view::TouchControl::Fx(fx));
    });
    ui.on_master_tempo(|deck| {
        deck_view::TOUCH.push(deck as usize & 1, deck_view::TouchControl::MasterTempo);
    });
    ui.on_hot_cue(|deck, pad, down, delete| {
        let pad = (pad & 7) as u8;
        let deck = deck as usize & 1;
        let control = deck_view::TouchControl::HotCue {
            pad,
            delete,
            down,
            serial: deck_view::shown_serial(deck),
        };
        deck_view::TOUCH.push(deck, control);
    });
    ui.on_memory_cue(|deck, n| {
        let deck = deck as usize & 1;
        let control = deck_view::TouchControl::Memory {
            n: (n & 15) as u8,
            shown: deck_view::shown_memory_key(deck),
        };
        deck_view::TOUCH.push(deck, control);
    });
    // An edit names the list it was tapped on, so a list replaced before the USB task
    // takes it (another track, or the list edited) is left alone.
    ui.on_memory_store(|deck| {
        let deck = deck as usize & 1;
        let shown = deck_view::shown_memory_key(deck);
        deck_view::TOUCH.push(deck, deck_view::TouchControl::MemoryStore { shown });
    });
    ui.on_memory_delete(|deck, n| {
        let deck = deck as usize & 1;
        let control = deck_view::TouchControl::MemoryDelete {
            row: (n & 15) as u8,
            shown: deck_view::shown_memory_key(deck),
        };
        deck_view::TOUCH.push(deck, control);
    });
    ui.on_memory_reset(|deck| {
        let deck = deck as usize & 1;
        let shown = deck_view::shown_memory_key(deck);
        deck_view::TOUCH.push(deck, deck_view::TouchControl::MemoryReset { shown });
    });
    // A setting tapped: in force at once (the USB client task applies it on its next
    // turn, the brightness here), saved by the load task once it has been quiet.
    let weak = ui.as_weak();
    // The deck's network's password back to the default (the Settings page's DEFAULT), for
    // an owner who forgot the one set from the Web Remote.
    #[cfg(feature = "idf-web-remote")]
    ui.set_setting_wifi(true);
    ui.on_setting(move |kind, value| {
        use ruzina_settings::{JogMode, MasterTrim, Screensaver};
        if kind == 6 {
            #[cfg(feature = "idf-web-remote")]
            crate::deck_network::put(None);
            return;
        }
        let jog = if value == 1 {
            JogMode::Cdj
        } else {
            JogMode::Vinyl
        };
        let before = crate::deck_settings::current();
        let settings = crate::deck_settings::change((now_us() / 1_000) as u32, |s| match kind {
            0 => s.load_lock = value == 1,
            1 => s.jog_modes[0] = jog,
            2 => s.jog_modes[1] = jog,
            3 => {
                s.backlight_percent =
                    crate::deck_settings::step_backlight(s.backlight_percent, value == 1)
            }
            4 => {
                s.master_trim = match value {
                    1 => MasterTrim::Minus3Db,
                    2 => MasterTrim::Minus6Db,
                    _ => MasterTrim::ZeroDb,
                }
            }
            7 => {
                s.cue_mode = if value == 1 {
                    ruzina_settings::CueMode::SplitMono
                } else {
                    ruzina_settings::CueMode::StereoMaster
                }
            }
            8 => {
                s.main_output = if value == 1 {
                    ruzina_settings::MainOutput::ExternalDac
                } else {
                    ruzina_settings::MainOutput::Controller
                }
            }
            _ => {
                s.screensaver = match value {
                    0 => Screensaver::Off,
                    2 => Screensaver::Minutes5,
                    3 => Screensaver::Minutes10,
                    _ => Screensaver::Minutes2,
                }
            }
        });
        if settings.backlight_percent != before.backlight_percent {
            unsafe extern "C" {
                fn ruzina_display_backlight(percent: u32);
            }
            // SAFETY: a scalar; the C side clamps it and drives the backlight PWM.
            unsafe { ruzina_display_backlight(u32::from(settings.backlight_percent)) };
        }
        if let Some(ui) = weak.upgrade() {
            show_setting_values(&ui);
        }
    });
    show_setting_values(&ui);
    // Each stick's tracks, USB 1 and USB 2: the Library shows one of them.
    let mut libraries: [Box<Library>; deck_view::STICKS] = core::array::from_fn(|_| {
        Box::new(Library {
            revision: 0,
            rows: alloc::vec::Vec::new(),
        })
    });
    let mut library_version = 0u32;
    let mut shown_library: Option<LibraryState> = None;
    // The Library's count, waiting for a frame in which no row changes (`show_library`).
    let mut pending_count: Option<slint::SharedString> = None;
    let mut view_version = 0u32;
    let mut shown_view = None;
    let library_model = Rc::new(slint::VecModel::<LibraryLine>::default());
    ui.set_library_rows(slint::ModelRc::from(library_model.clone()));
    // The Settings page's two columns keep their models: a refresh changes only the
    // rows whose text changed, so Slint keeps the others' items.
    let settings_models: SettingsModels = (Rc::default(), Rc::default());
    ui.set_settings_left(slint::ModelRc::from(settings_models.0.clone()));
    ui.set_settings_right(slint::ModelRc::from(settings_models.1.clone()));
    let mut shown_cues: Option<CueState> = None;
    // When the Settings page next refreshes its figures.
    let mut settings_at = 0u64;
    // The settings the screen shows, and its brightness: a change from the Web Remote's
    // SETUP page reaches both on the next frame.
    let mut settings_shown = crate::deck_settings::current_packed();
    let mut backlight_shown = crate::deck_settings::current().backlight_percent;
    let mut was_covered = false;
    let mut shown_cover = Cover::Boot;
    let mut shown_shine = SHINE_OFF;
    let mut shown_quote = 0;
    let mut shown_blink = false;
    let (mut touched, mut touch_errors) = (Touch::default(), 0);
    // SAFETY: the caller hands over the shown frame buffer.
    let frame = unsafe { core::slice::from_raw_parts_mut(shown, WIDTH * HEIGHT) };
    let mut tracks: [Option<Box<LoadedTrack>>; 2] = [None, None];
    let mut shown_tracks = [deck_view::ShownTrack::default(); 2];
    // Per deck: its track's own memory cues, from the engine; `None` while the export's
    // stand.
    let mut own_memory: [Option<alloc::vec::Vec<AnalysisMemoryCue>>; 2] = [None, None];
    // A memory list that came before its track (`Pending`).
    let mut pending_memory: [deck_view::Pending<deck_view::MemoryList>; 2] = Default::default();
    // A cover decoded after its track came, waiting for that track (`PendingCover`).
    let mut pending_covers: [deck_view::PendingCover; 2] = Default::default();
    let mut shown_texts: [Option<DeckTexts>; 2] = [None, None];
    let mut shown_text_keys: [Option<TextsKey>; 2] = [None, None];
    let mut shown_reference_label: Option<(usize, Option<u32>)> = None;
    let mut shown_fx = None;
    // The channel meters' lit segments; they fall a segment a frame.
    let mut meters = [0i32; 2];
    // Per deck: the meter's lit segments.
    let mut meter_at: [Option<i32>; 2] = [None; 2];
    // The beats the phase strip shows.
    let mut phase_at: Option<[Ticks; 2]> = None;
    // Per deck: the overview's track and playhead.
    let mut mini_at: [Option<MiniState>; 2] = [None; 2];
    let (mut slint_times, mut wave_times) = (Times::default(), Times::default());
    // Each deck's steady drawing clock, and the size of its corrections (event 37).
    let mut steadies: [Option<deck_view::Steady>; 2] = [None; 2];
    let mut gap_times = Times::default();
    let start = now_us() / 1_000;
    let mut next_report = REPORT_MS;
    let mut gate = Gate::new();
    // SAFETY: C makes the strip once and hands it only to this task.
    let mut strip = unsafe {
        let pixels = ruzina_panel_strip(STRIP_PIXELS as u32);
        (!pixels.is_null()).then(|| core::slice::from_raw_parts_mut(pixels, STRIP_PIXELS))
    };
    #[cfg(feature = "idf-uac-profile")]
    mark_own_task();
    // The lanes' caches, and the task that copies them into the frame at each refresh. If
    // they cannot be had, the lanes are drawn whole into the frame when they move.
    let mut lanes: Option<[LaneCache; 4]> = {
        let areas = [LANES[0], LANES[1], PHASE_HALVES[0], PHASE_HALVES[1]];
        let y = areas.map(|area| area.y as u32);
        let height = areas.map(|area| area.height as u32);
        let mut caches = [core::ptr::null_mut(); 8];
        // SAFETY: `frame` is the shown frame buffer; C fills `caches` with two lane caches
        // for each lane, of WIDTH by its height pixels, made for this task alone.
        let started = unsafe {
            ruzina_lanes_start(
                frame.as_mut_ptr(),
                LANES[0].x as u32,
                LANE_WIDTH as u32,
                PLAYHEAD_X as u32,
                4,
                y.as_ptr(),
                height.as_ptr(),
                caches.as_mut_ptr(),
            )
        };
        started.then(|| {
            core::array::from_fn(|lane| {
                let area = areas[lane];
                // SAFETY: as above.
                let cache = |pixels: *mut u16| unsafe {
                    core::slice::from_raw_parts_mut(pixels, WIDTH * area.height)
                };
                LaneCache::new(
                    lane as u32,
                    area,
                    [cache(caches[2 * lane]), cache(caches[2 * lane + 1])],
                )
            })
        })
    };
    // Each deck's motion for the lanes' task, as this frame found it.
    let mut motions: [Option<Motion>; 2] = [None; 2];
    // Without the lanes' task: each lane's left column and time span as drawn.
    let mut lane_at: [Option<(i64, i64)>; 2] = [None; 2];
    // Each deck's memory cue lists shown, counted: a stored, deleted or reset memory cue
    // redraws the lane's caches, which draw the cues' lines and flags.
    let mut memory_lists = [0u32; 2];
    let timeout_ms = || crate::deck_settings::current().screensaver.timeout_ms();
    let mut saver = Saver::new(0, timeout_ms());
    // UPDATING FIRMWARE is on the screen: nothing more is drawn while the update runs.
    let mut updating_drawn = false;
    loop {
        if updating_drawn && crate::screen_idle::updating() {
            // SAFETY: waits on the panel's refresh.
            unsafe { ruzina_panel_wait_refresh() };
            continue;
        }
        // SAFETY: reads a counter.
        gate.frame_start(now_us(), unsafe { ruzina_panel_refreshes() });
        let ms = now_us() / 1_000 - start;
        if ms >= next_report {
            slint_times.report(21);
            wave_times.report(22);
            gap_times.report(37);
            #[cfg(feature = "idf-uac-profile")]
            gate.report();
            next_report = ms + REPORT_MS;
        }
        touch(ui.window(), &mut touched, &mut touch_errors);
        #[cfg(feature = "fill-gap-cycle")]
        {
            gate.off = diagnostic_phase();
        }
        #[cfg(feature = "screen-still")]
        if diagnostic_phase() {
            // SAFETY: waits on the panel's refresh.
            unsafe { ruzina_panel_wait_refresh() };
            continue;
        }
        let updates_started = now_us();
        // Each deck where it is now (`deck_view::ahead`); the lanes' task carries it on.
        let now = now_us();
        let show_us = now as u32;
        // Then from a steady clock that follows the engine slowly (`deck_view::steady`).
        let decks: [deck_view::DeckSnapshot; 2] = core::array::from_fn(|deck| {
            let (snapshot, stored_us) = deck_view::LIVE[deck].load_stamped();
            let read = deck_view::ahead(snapshot, show_us.wrapping_sub(stored_us));
            let (drawn, state, gap) = deck_view::steady(steadies[deck], read, show_us);
            steadies[deck] = state;
            if gap != 0 && gap.abs() < 30_000 {
                gap_times.add(gap.unsigned_abs().min(u64::from(u32::MAX)) as u32);
            }
            drawn
        });
        // The boot screen, then the screensaver once the deck has stood idle.
        let playing = decks.iter().any(|deck| deck.has(deck_view::PLAYING));
        let cover = saver.tick(ms as u32, touched.down.is_some(), playing, timeout_ms());
        // A firmware update covers everything, the boot screen and screensaver too.
        let cover = if crate::screen_idle::updating() {
            Cover::Updating
        } else {
            cover
        };
        if cover != shown_cover {
            ui.set_cover(match cover {
                Cover::None => 0,
                Cover::Boot => 1,
                Cover::Screensaver => 2,
                Cover::Updating => 3,
            });
            // Off again: the overviews come back, drawn anew.
            mini_at = [None; 2];
            shown_cover = cover;
        }
        let hidden = cover != Cover::None;
        // The shine slides across the word on the boot screen and screensaver; under
        // UPDATING FIRMWARE nothing moves, so nothing is drawn after it.
        let shine = (hidden && cover != Cover::Updating)
            .then_some(ms % SHINE_PERIOD_MS)
            .filter(|&at| at < SHINE_SWEEP_MS)
            .map_or(SHINE_OFF, |at| {
                (SHINE_FROM + (SHINE_TO - SHINE_FROM) * at as i64 / SHINE_SWEEP_MS as i64) as i32
            });
        if shine != shown_shine {
            ui.set_cover_shine(shine);
            shown_shine = shine;
        }
        let quote = ((ms / QUOTE_MS) % QUOTES) as i32;
        if cover == Cover::Screensaver && quote != shown_quote {
            ui.set_cover_quote(quote);
            shown_quote = quote;
        }
        for deck in 0..2 {
            if let Some(track) = deck_view::take_track(deck) {
                show_cover(&ui, deck, track.cover.as_deref());
                own_memory[deck] = None;
                show_memory(&ui, deck, Some(&track), None);
                deck_view::show_track(deck, Some(track.serial));
                tracks[deck] = Some(track);
                shown_tracks[deck].arrived();
                lane_at[deck] = None;
            }
            // A new track comes before the engine has it LOADED; it goes once unloaded.
            if !shown_tracks[deck].keep(decks[deck].has(deck_view::LOADED))
                && tracks[deck].is_some()
            {
                show_cover(&ui, deck, None);
                own_memory[deck] = None;
                show_memory(&ui, deck, None, None);
                tracks[deck] = None;
                deck_view::show_track(deck, None);
                lane_at[deck] = None;
            }
            // The track's own memory cues, after a load or an edit: a list that came before
            // its track waits for it, one for an older track is dropped.
            if let Some(list) = pending_memory[deck].for_track(
                tracks[deck].as_ref().map(|track| track.serial),
                deck_view::take_memory(deck),
            ) {
                own_memory[deck] = list.own.map(|bank| {
                    bank.cues()
                        .iter()
                        .map(|cue| AnalysisMemoryCue {
                            start_ms: cue.start_ms,
                            end_ms: cue.end_ms,
                        })
                        .collect()
                });
                show_memory(
                    &ui,
                    deck,
                    tracks[deck].as_deref(),
                    own_memory[deck].as_deref(),
                );
                deck_view::show_memory_key(deck, deck_view::memory_key(list.serial, list.revision));
                lane_at[deck] = None;
                memory_lists[deck] = memory_lists[deck].wrapping_add(1);
                mini_at[deck] = None;
            }
            // Its cover, decoded after it came.
            if let Some(cover) = pending_covers[deck].for_track(
                tracks[deck].as_ref().map(|track| track.serial),
                deck_view::take_cover(deck),
            ) {
                show_cover(&ui, deck, Some(&cover.pixels));
                if let Some(track) = tracks[deck].as_mut() {
                    track.cover = Some(cover.pixels);
                }
            }
            let key = texts_key(tracks[deck].as_deref(), decks[deck]);
            if shown_text_keys[deck] != Some(key) {
                shown_text_keys[deck] = Some(key);
                let texts = texts(tracks[deck].as_deref(), decks[deck]);
                if shown_texts[deck].as_ref() != Some(&texts) {
                    show_texts(&ui, deck, &texts);
                    shown_texts[deck] = Some(texts);
                }
            }
        }
        // A track's last stretch: its time left blinks.
        let blink = (ms / BLINK_MS).is_multiple_of(2);
        if blink != shown_blink && shown_texts.iter().flatten().any(|texts| texts.ending) {
            ui.set_blink(blink);
            shown_blink = blink;
        }
        for (deck, meter) in meters.iter_mut().enumerate() {
            *meter = deck_view::meter_segments(deck_view::PEAKS.take(deck)).max(*meter - 1);
        }
        // The browse knob pressed on another page shows the Library.
        if deck_view::SHOW_LIBRARY.swap(false, core::sync::atomic::Ordering::Relaxed) {
            ui.set_active_tab(1);
        }
        // Pressed on a track in the Library, it goes back to the Overview.
        if deck_view::SHOW_OVERVIEW.swap(false, core::sync::atomic::Ordering::Relaxed)
            && ui.get_active_tab() == 1
        {
            ui.set_active_tab(0);
        }
        // The Library page: the browse knob's target, and the list around the selection.
        let tab = ui.get_active_tab();
        let library_open = tab == 1;
        deck_view::LIBRARY_OPEN.store(library_open, core::sync::atomic::Ordering::Relaxed);
        // The Library, Hot Cues, Settings and FX pages cover the lanes and meters, and the
        // boot screen and screensaver cover everything.
        let covered = hidden || matches!(tab, 1..=4);
        if covered != was_covered {
            // A page covered the lanes and meters, or uncovered them: Rust draws them
            // again.
            lane_at = [None; 2];
            meter_at = [None; 2];
            phase_at = None;
            // The overviews move with the cards' size.
            mini_at = [None; 2];
            was_covered = covered;
        }
        let packed = crate::deck_settings::current_packed();
        if packed != settings_shown {
            let settings = crate::deck_settings::current();
            if settings.backlight_percent != backlight_shown {
                unsafe extern "C" {
                    fn ruzina_display_backlight(percent: u32);
                }
                // SAFETY: a scalar; the C side clamps it and drives the backlight PWM.
                unsafe { ruzina_display_backlight(u32::from(settings.backlight_percent)) };
                backlight_shown = settings.backlight_percent;
            }
            show_setting_values(&ui);
            settings_shown = packed;
        }
        // The Settings page's figures, twice a second while it is open.
        if tab == 3 {
            if ms >= settings_at {
                show_settings(&settings_models, ms);
                // The USB client task starts the DAC once MAIN has faded out.
                ui.set_setting_main_dac_failed(
                    crate::main_out::state() == crate::main_out::MainState::DacFailed,
                );
                settings_at = ms + 500;
            }
        } else {
            settings_at = 0;
        }
        if tab == 2 {
            let state = core::array::from_fn(|deck| {
                let loaded = decks[deck].has(deck_view::LOADED);
                (deck_view::MARKS[deck].load().1.cues, loaded)
            });
            if shown_cues != Some(state) {
                show_cues(&ui, state);
                shown_cues = Some(state);
            }
        }
        for (stick, library) in libraries.iter_mut().enumerate() {
            if let Some(rows) = deck_view::take_library(stick) {
                *library = rows;
                library_version = library_version.wrapping_add(1);
            }
        }
        let stick = deck_view::stick();
        let library = &libraries[stick];
        // The Library's view: the level's tracks sorted and, with the filter on, only those
        // within 4 % of the reference deck's tempo. The reference is the deck that plays,
        // or with both or neither playing the master (deck 1, unless deck 1 alone has SYNC).
        let reference = match (
            decks[0].has(deck_view::PLAYING),
            decks[1].has(deck_view::PLAYING),
        ) {
            (true, false) => 0,
            (false, true) => 1,
            _ => usize::from(decks[0].has(deck_view::SYNC) && !decks[1].has(deck_view::SYNC)),
        };
        let reference_track = tracks[reference].as_deref();
        let reference_bpm = reference_track
            .map(|_| {
                deck_phase::playing_bpm_x100(
                    decks[reference].bpm_x100,
                    decks[reference].pitch_centipercent,
                )
            })
            .filter(|&bpm| bpm != 0);
        let reference_key = reference_track.and_then(|track| library_view::camelot(&track.key));
        let sort = library_sort.get();
        let filter = bpm_filter.get();
        let level = deck_view::level();
        let shelf = deck_view::shelf_generation();
        // The reference deck and its tempo choose rows only with the filter on: without
        // it, the other deck starting does not rebuild the list. The tempo counts to a
        // tenth of a BPM, so a moving pitch does not rebuild it at every frame.
        let view = (
            library_version,
            stick,
            shelf,
            level,
            sort,
            filter,
            filter.then_some(reference),
            if filter {
                reference_bpm.map(|bpm| bpm / 10)
            } else {
                None
            },
        );
        if shown_view != Some(view) {
            let before = deck_view::selected_row();
            let tracks_of_level: Option<alloc::vec::Vec<(u32, u32)>> = match level {
                deck_view::Level::All => {
                    Some((0..library.rows.len() as u32).map(|i| (i, i)).collect())
                }
                deck_view::Level::Node(node) => deck_view::with_shelf(|shelf| {
                    shelf
                        .and_then(|shelf| shelf.nodes.get(node as usize))
                        .filter(|node| !node.folder)
                        .map(|node| {
                            let first = node.children.len() as u32;
                            node.tracks
                                .iter()
                                .enumerate()
                                .map(|(at, &track)| (first + at as u32, track))
                                .collect()
                        })
                }),
                deck_view::Level::Top => None,
            };
            let reference_x100 = if filter { reference_bpm } else { None };
            let rows = tracks_of_level
                .filter(|_| sort.is_some() || reference_x100.is_some())
                .map(|tracks| library_view::build(&library.rows, &tracks, sort, reference_x100));
            // The selection stays on the row it was on, if the new view still shows it. It
            // is found before the view goes out and published with it, so the engine never
            // reads the new view with the old view's selection.
            let shown_row = |i: u32| match &rows {
                Some(rows) => rows
                    .get(i as usize)
                    .and_then(|&position| deck_view::base_row_at(level, position)),
                None => deck_view::base_row_at(level, i),
            };
            let len = rows.as_ref().map_or_else(
                || deck_view::base_len(level),
                |rows| rows.len().min(deck_view::VIEW_MAX) as u32,
            );
            let at = before.and_then(|row| (0..len).find(|&i| shown_row(i) == Some(row)));
            deck_view::publish_view(stick, level, rows.as_deref(), at.unwrap_or(0));
            ui.set_library_sort_column(sort.map_or(-1, |sort| sort.column.index()));
            ui.set_library_sort_descending(sort.is_some_and(|sort| sort.descending));
            ui.set_library_bpm_filter(filter);
            view_version = view_version.wrapping_add(1);
            shown_view = Some(view);
        }
        // The filter's reference, beside it: its own text, filter on or off.
        let reference_label = (reference, reference_bpm);
        if shown_reference_label != Some(reference_label) {
            ui.set_library_bpm_reference(match reference_bpm {
                Some(bpm) => alloc::format!("D{} {}", reference + 1, deck_view::bpm(bpm, 0)).into(),
                None => "NO TRACK".into(),
            });
            shown_reference_label = Some(reference_label);
        }
        if library_open {
            let level = deck_view::level();
            let selected = deck_view::selected();
            let first = library_first(
                library_top.get(),
                selected.unwrap_or(0),
                deck_view::level_len(level),
            );
            library_top.set(first);
            // A deck's track, if it came from the stick shown.
            let decks = core::array::from_fn(|deck| {
                tracks[deck]
                    .as_ref()
                    .filter(|track| usize::from(track.stick) == stick)
                    .map_or(u32::MAX, |track| track.index)
            });
            let note = crate::media_signal::stick_state(stick);
            let sticks_in = core::array::from_fn(|source| {
                !matches!(
                    crate::media_signal::stick_state(source),
                    StickNote::Empty | StickNote::Removed
                )
            });
            let state = (
                library_version,
                shelf,
                level,
                first,
                selected,
                decks,
                note,
                view_version,
                reference_key,
                stick,
                sticks_in,
            );
            let mut rows_changed = false;
            if shown_library != Some(state) {
                let (changed, count, highlighted) =
                    show_library(&ui, &library_model, &library.rows, state);
                shown_load.set(highlighted.map(|row| deck_view::ShownLoad {
                    stick,
                    revision: match row {
                        deck_view::Row::Track(_) => library.revision,
                        deck_view::Row::Node(_) => shelf,
                    },
                    row,
                }));
                rows_changed = changed;
                // A newer state replaces any count still waiting. With the media gone or
                // failed, `show_library` has shown its message itself (no count), and a
                // count left from before must not overwrite it.
                pending_count = count;
                shown_library = Some(state);
            }
            if !rows_changed && let Some(count) = pending_count.take() {
                ui.set_library_count(count);
            }
        }
        let fx = FxSnapshot::unpack(deck_view::FX.load(core::sync::atomic::Ordering::Relaxed));
        if shown_fx != Some(fx) {
            show_fx(&ui, fx);
            shown_fx = Some(fx);
        }
        slint::platform::update_timers_and_animations();
        let buffer = &mut *frame;
        // A page or cover drawn over the lanes: they are hidden, and the lanes' task done
        // with any copy it had begun, before Slint draws it.
        if covered && let Some(lanes) = lanes.as_mut() {
            let shown = lanes.iter().any(|lane| lane.shown);
            for lane in lanes.iter_mut() {
                lane.hide();
            }
            if shown {
                // SAFETY: waits on the lanes' task; no arguments.
                unsafe { ruzina_lanes_settle() };
            }
        }
        mark(SCREEN, true);
        let allocs_before = crate::idf_alloc::counted();
        let started = now_us();
        let mut rows_drawn = 0;
        let mut drawn_areas = None;
        let mut split = None;
        let mut prep = None;
        let direct: &[Area] = if hidden {
            &[]
        } else if covered {
            &COVERED_DIRECT
        } else {
            &DIRECT
        };
        gate.run(Step::Slint, || {
            window.draw_if_needed(|renderer| {
                // Made in its own crate, built for speed (`ruzina-screen-lines`). Its lines
                // go through the strip and the PPA, off the CPU's writes to PSRAM. Under
                // the boot screen, screensaver and UPDATING FIRMWARE no deck plays, so the
                // CPU writes the frame itself: the shine's small copies, one each refresh,
                // left a PPA copy that never ended and the screen standing still (s214,
                // s215d: 58 copies begun, 57 done).
                let stage = strip.as_deref_mut().filter(|_| !hidden).map(|pixels| {
                    ruzina_screen_lines::Stage {
                        pixels,
                        start: start_block,
                        wait: wait_block,
                    }
                });
                renderer.set_probe_clock(now_us);
                let lines =
                    ruzina_screen_lines::render(renderer, &mut *buffer, direct, now_us, stage);
                prep = Some(renderer.scene_prep());
                drawn_areas = Some((lines.calls, lines.pixels, lines.runs, lines.run_count));
                let mut flush_us = 0;
                if lines.bottom > lines.top {
                    let (top, bottom) = (lines.top, lines.bottom);
                    rows_drawn = bottom - top;
                    // What the PPA copied is in memory; what the CPU wrote is in cache.
                    if lines.cpu_wrote {
                        let flushing = now_us();
                        flush(buffer, top, bottom - top);
                        flush_us = (now_us() - flushing) as u32;
                    }
                }
                split = Some((lines.prepare_us, lines.lines_us, lines.copy_us, flush_us));
            })
        });
        // This frame drew UPDATING FIRMWARE: the screen stands still from the next.
        updating_drawn = cover == Cover::Updating;
        let drawn = now_us();
        let slint_us = (drawn - started) as u32;
        slint_times.add(slint_us);
        if slint_us > SLOW_FRAME_US {
            // SAFETY: diagnostic telemetry passes three u32 values only.
            unsafe {
                ruzina_bridge_load_report(rows_drawn as u32, 23, slint_us);
                ruzina_bridge_load_report(tab as u32, 24, (started - updates_started) as u32);
                if let Some((calls, pixels, runs, count)) = drawn_areas {
                    for &(first, last, start, end) in runs.iter().take(count) {
                        ruzina_bridge_load_report(
                            u32::from(first) << 16 | u32::from(last),
                            25,
                            u32::from(start) << 16 | u32::from(end),
                        );
                    }
                    ruzina_bridge_load_report(calls, 26, pixels);
                }
                // Where the frame's time went: the scene's preparation and Slint's lines,
                // then the copy into the frame buffer and its write-back for the panel.
                if let Some((prepare, lines, copy, flush)) = split {
                    ruzina_bridge_load_report(prepare, 27, lines);
                    ruzina_bridge_load_report(copy, 28, flush);
                }
                // The draw's allocations and frees, and the microseconds they took.
                let (calls, cycles_8) = crate::idf_alloc::counted();
                let calls = calls.wrapping_sub(allocs_before.0);
                // 8-cycle units at the 360 MHz CPU clock.
                let us = u64::from(cycles_8.wrapping_sub(allocs_before.1)) * 8 / 360;
                ruzina_bridge_load_report(calls, 29, us as u32);
                // Inside the preparation (the vendored renderer's `ScenePrep`): the item
                // tree's dirty tracking, then the items gone over; the texts' share of
                // those, then the sorting of the scene; the texts and their glyphs.
                if let Some(prep) = prep {
                    ruzina_bridge_load_report(prep.dirty_us, 50, prep.items_us);
                    ruzina_bridge_load_report(prep.text_us, 51, prep.scene_us);
                    ruzina_bridge_load_report(prep.texts, 52, prep.glyphs);
                }
            }
        }
        for deck in 0..2 {
            let track = tracks[deck].as_deref();
            let (revision, marks) = deck_view::MARKS[deck].load();
            let wave = wave(
                track,
                memory_of(track, own_memory[deck].as_deref()),
                deck_view::window_ms(decks[deck].bpm_x100),
                marks,
                decks[deck].position_ms,
            );
            let left = wave.track_pixel(decks[deck].position_ms) - PLAYHEAD_X as i64;
            // Under the pages only the overviews are Rust's.
            if !covered && meter_at[deck] != Some(meters[deck]) {
                draw_meter(buffer, &mut strip, METERS[deck], meters[deck]);
                meter_at[deck] = Some(meters[deck]);
            }
            if let Some(lanes) = lanes.as_mut() {
                let snapshot = decks[deck];
                let looped = (snapshot.has(deck_view::LOOPING))
                    .then_some(marks.looped)
                    .flatten()
                    .map(|(from, to)| (i64::from(from) * 1_000, i64::from(to) * 1_000));
                let motion = Motion {
                    at_us: now as i64,
                    track_us: i64::from(snapshot.position_ms) * 1_000,
                    rate_x10000: if snapshot.has(deck_view::PLAYING) {
                        10_000 + snapshot.pitch_centipercent
                    } else {
                        0
                    },
                    looped,
                    window_ms: wave.window_ms as u32,
                };
                motions[deck] = Some(motion);
                let lane = &mut lanes[deck];
                let key = (
                    track.map_or(0, |track| core::ptr::from_ref(track) as usize),
                    wave.window_ms,
                    revision,
                    memory_lists[deck],
                );
                let loop_left = motion
                    .looped
                    .map(|(from, _)| wave.track_pixel((from / 1_000) as u32) - PLAYHEAD_X as i64);
                lane.update(
                    &mut gate,
                    &mut strip,
                    Content::Wave(wave),
                    left,
                    key,
                    !covered,
                    motion,
                    loop_left,
                );
                if !covered && !lane.shown {
                    draw_playhead(buffer, &mut strip, LANES[deck]);
                }
                lane.shown = !covered;
            } else if !covered && lane_at[deck] != Some((left, wave.window_ms)) {
                gate.run(Step::Columns, || {
                    draw_strips(buffer, &mut strip, LANES[deck], wave, left, 0..LANE_WIDTH);
                    if strip.is_none() {
                        flush(buffer, LANES[deck].y, LANE_HEIGHT);
                    }
                });
                lane_at[deck] = Some((left, wave.window_ms));
            }
            let index = track.map_or(u32::MAX, |track| track.index);
            let duration = track.map_or(0, |track| track.duration_ms);
            let playhead = (duration != 0).then(|| {
                (u64::from(decks[deck].position_ms.min(duration)) * (MINIS[deck].width as u64 - 1)
                    / u64::from(duration)) as usize
            });
            // Its Hot Cues too: a new revision draws it again.
            let mini = Some((index, playhead, revision));
            if !hidden && mini_at[deck] != mini {
                let view = track
                    .and_then(|track| track.analysis.as_ref())
                    .map(|analysis| analysis.view());
                let preview = view.as_ref().map_or(&[][..], |view| view.preview());
                let memory = memory_of(track, own_memory[deck].as_deref());
                let minis = if covered { &MINIS_COVERED } else { &MINIS };
                let mini_marks = MiniMarks {
                    memory,
                    cues: marks.cues,
                };
                draw_mini(buffer, minis[deck], preview, playhead, mini_marks, duration);
                mini_at[deck] = mini;
            }
        }
        // The master is deck 2 only while deck 1 alone follows it with SYNC.
        let master = usize::from(decks[0].has(deck_view::SYNC) && !decks[1].has(deck_view::SYNC));
        let tempo = |deck: usize| {
            deck_phase::playing_bpm_x100(decks[deck].bpm_x100, decks[deck].pitch_centipercent)
        };
        let span = deck_phase::span_ms(tempo(master), PHASE_BEATS);
        let beats = |deck: usize| {
            tracks[deck]
                .as_deref()
                .and_then(|track| track.analysis.as_ref())
                .and_then(|analysis| analysis.view().beat_grid())
                .map_or(&[][..], |grid| grid.beats())
        };
        // Each deck's beats in its half of the phase strip, a lane of the lanes' task: the
        // strip spans `span` of real time, so `span` at the deck's speed of its track.
        if let Some(lanes) = lanes.as_mut() {
            for deck in 0..2 {
                let rate = 10_000 + i64::from(decks[deck].pitch_centipercent);
                let window_ms = i64::from(span) * rate / 10_000;
                let Some(motion) = motions[deck].filter(|_| window_ms > 0) else {
                    continue;
                };
                let left = i64::from(decks[deck].position_ms) * LANE_WIDTH as i64 / window_ms
                    - PLAYHEAD_X as i64;
                let beats = beats(deck);
                let content = Content::Ticks {
                    beats,
                    window_ms,
                    color: PHASE_TICKS[deck],
                };
                let key = (beats.as_ptr() as usize, window_ms, beats.len() as u32, 0);
                let motion = Motion {
                    window_ms: window_ms as u32,
                    ..motion
                };
                let loop_left = motion.looped.map(|(from, _)| {
                    from / 1_000 * LANE_WIDTH as i64 / window_ms - PLAYHEAD_X as i64
                });
                lanes[2 + deck].update(
                    &mut gate, &mut strip, content, left, key, !covered, motion, loop_left,
                );
            }
            // Shown again: the strip's still rows and its playhead, under the halves.
            if !covered && !lanes[2].shown {
                draw_phase(buffer, strip.as_deref_mut(), [Ticks::default(); 2]);
            }
            for lane in &mut lanes[2..] {
                lane.shown = !covered;
            }
        }
        if !covered {
            let ticks = core::array::from_fn(|deck| {
                let snapshot = decks[deck];
                deck_phase::beat_columns(
                    beats(deck),
                    snapshot.position_ms,
                    snapshot.pitch_centipercent,
                    span,
                    PHASE.width,
                )
            });
            // Without the lanes' task, the strip is drawn as it moves.
            if lanes.is_none() && phase_at != Some(ticks) {
                draw_phase(buffer, strip.as_deref_mut(), ticks);
                phase_at = Some(ticks);
            }
        }
        wave_times.add((now_us() - drawn) as u32);
        gate.frame_done();
        mark(SCREEN, false);
        // The screen runs above the decoding client on its core. After a long frame (a
        // page full of text) it steps aside for two refreshes, so a run of them cannot
        // hold the decoders off: on s97 such a run kept them out for 250 ms, and a deck
        // that had just loaded ran dry.
        if slint_us > SLOW_FRAME_US {
            for _ in 0..2 {
                // SAFETY: waits on the panel's refresh.
                unsafe { ruzina_panel_wait_refresh() };
            }
        }
        // The next frame starts at the next refresh.
        // SAFETY: waits on the panel's refresh.
        unsafe { ruzina_panel_wait_refresh() };
    }
}

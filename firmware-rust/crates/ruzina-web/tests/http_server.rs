//! Raw HTTP requests through the whole adapter core (parse, route, guard,
//! handler, response) against a recording fake product backend.
use ruzina_controller_core::{ControlEvent, ControlValue, DeckId, SemanticControl};
use ruzina_web::{
    assets,
    json::{DeckStateText, DeckStatus, LibraryRow, MixerStatus},
    server::{
        CAPTIVE_PORTAL, ControlOutcome, LoadOutcome, SeekOutcome, StatusParts, WebBackend,
        WebServer,
    },
    settings::{
        ControllerProfile, Jog, Media, PasswordOutcome, SettingChange, SettingsInfo, SettingsView,
        StickInfo,
    },
};

const AP: &str = "192.168.4.1";

#[derive(Default)]
struct Fake {
    controls: Vec<ControlEvent>,
    seeks: Vec<(DeckId, u32, Option<u32>)>,
    loads: Vec<(DeckId, u32, u32)>,
    /// Loads from USB 2: deck, track and revision.
    stick_2_loads: Vec<(DeckId, u32, u32)>,
    /// (revision, rows) of USB 2's listed catalog.
    stick_2: Option<(u32, Vec<(u32, String)>)>,
    busy: bool,
    seek_outcome: Option<SeekOutcome>,
    load_outcome: Option<LoadOutcome>,
    duration: Option<u32>,
    /// (revision, rows) of the listed catalog.
    library: Option<(u32, Vec<(u32, String)>)>,
    /// The deck's settings, where it has them, and the changes it took.
    settings: Option<(bool, u8)>,
    setting_changes: Vec<SettingChange>,
    /// What a new network password gets, and the passwords taken.
    password_outcome: Option<PasswordOutcome>,
    passwords: Vec<String>,
    /// Whether the deck has a clock, and the clocks it took.
    has_clock: bool,
    clocks: Vec<u32>,
}

impl WebBackend for Fake {
    fn status(&mut self) -> StatusParts<'_> {
        StatusParts {
            name: "Ruzina-TEST",
            catalog: None,
            load_generations: [2, 0],
            decks: [
                DeckStatus {
                    title: "Helpless",
                    artist: "The Flirts",
                    bpm: 118,
                    pitch_centipercent: 0,
                    pitch_raw: 8192,
                    position_ms: 1000,
                    duration_ms: 465_000,
                    playing: true,
                    sync_enabled: false,
                    sync_master: false,
                    state: DeckStateText::Playing,
                    ..DeckStatus::EMPTY
                },
                DeckStatus::EMPTY,
            ],
            mixer: MixerStatus::default(),
        }
    }
    fn control(&mut self, events: &[ControlEvent], _generation: Option<u32>) -> ControlOutcome {
        if self.busy {
            return ControlOutcome::Busy;
        }
        self.controls.extend_from_slice(events);
        ControlOutcome::Applied
    }
    fn seek(&mut self, deck: DeckId, position_ms: u32, generation: Option<u32>) -> SeekOutcome {
        self.seeks.push((deck, position_ms, generation));
        self.seek_outcome.unwrap_or(SeekOutcome::Applied)
    }
    fn load(&mut self, deck: DeckId, track: u32, revision: u32) -> LoadOutcome {
        self.loads.push((deck, track, revision));
        self.load_outcome.unwrap_or(LoadOutcome::Loaded)
    }
    fn load_from(&mut self, deck: DeckId, stick: u8, track: u32, revision: u32) -> LoadOutcome {
        if stick == 1 {
            return self.load(deck, track, revision);
        }
        self.stick_2_loads.push((deck, track, revision));
        self.load_outcome.unwrap_or(LoadOutcome::Loaded)
    }
    fn library_of(&self, stick: u8) -> Option<(u32, usize)> {
        match stick {
            1 => self.library(),
            _ => self
                .stick_2
                .as_ref()
                .map(|(revision, rows)| (*revision, rows.len())),
        }
    }
    fn library_row_of(&self, stick: u8, index: usize) -> Option<LibraryRow<'_>> {
        if stick == 1 {
            return self.library_row(index);
        }
        let (key, title) = self.stick_2.as_ref()?.1.get(index)?;
        Some(LibraryRow {
            track_key: *key,
            title,
            artist: "Artist 2",
            bpm: 126,
            duration_ms: 20_000,
        })
    }
    fn deck_sticks(&self) -> [u8; 2] {
        [2, 1]
    }
    fn duration_ms(&self, _: DeckId) -> Option<u32> {
        self.duration
    }
    fn library(&self) -> Option<(u32, usize)> {
        self.library
            .as_ref()
            .map(|(revision, rows)| (*revision, rows.len()))
    }
    fn library_row(&self, index: usize) -> Option<LibraryRow<'_>> {
        let (key, title) = self.library.as_ref()?.1.get(index)?;
        Some(LibraryRow {
            track_key: *key,
            title,
            artist: "Artist",
            bpm: 120,
            duration_ms: 10_000,
        })
    }
    fn wave(&self, deck: DeckId) -> Option<(u32, &[u8])> {
        (deck == DeckId::One).then_some((7, &[0, 128, 255][..]))
    }
    fn settings(&mut self) -> Option<SettingsView<'_>> {
        let (load_lock, brightness_percent) = self.settings?;
        Some(SettingsView {
            load_lock,
            jog: [Jog::Vinyl, Jog::Cdj],
            brightness_percent,
            brightness_min: 10,
            brightness_max: 50,
            brightness_step: 5,
            trim_db: 3,
            cue_split: true,
            screensaver_min: 2,
            main_dac: true,
            main_dac_failed: false,
            main_dac_suits: true,
            info: SettingsInfo {
                network: "Ruzina-AB2D",
                firmware: "v1 \"test\"",
                built: "Nov 25 2026 12:00:00",
                controller: "DDJ-FLX4",
                sticks: [
                    StickInfo {
                        tracks: 25,
                        media: Media::Ready,
                    },
                    StickInfo {
                        tracks: 0,
                        media: Media::Removed,
                    },
                ],
                uptime_s: 61,
                slot: "ota_1",
                reset: "POWER ON",
                clock_unix: self.clocks.last().copied(),
            },
            profiles: &[
                ControllerProfile {
                    name: "Pioneer DDJ-FLX4",
                    vid: 0x2b73,
                    pid: 0x0045,
                    tested: true,
                    active: true,
                },
                ControllerProfile {
                    name: "Numark DJ2GO2 Touch",
                    vid: 0x15e4,
                    pid: 0x0050,
                    tested: false,
                    active: false,
                },
            ],
        })
    }
    fn change_setting(&mut self, change: SettingChange) -> bool {
        let Some((load_lock, brightness)) = self.settings.as_mut() else {
            return false;
        };
        match change {
            SettingChange::LoadLock(on) => *load_lock = on,
            SettingChange::Brightness(percent) => *brightness = percent.clamp(10, 50),
            _ => {}
        }
        self.setting_changes.push(change);
        true
    }
    fn set_clock(&mut self, unix: u32) -> bool {
        if self.has_clock {
            self.clocks.push(unix);
        }
        self.has_clock
    }
    fn change_network_password(&mut self, password: &str) -> PasswordOutcome {
        let Some(outcome) = self.password_outcome else {
            return PasswordOutcome::Unavailable;
        };
        if outcome == PasswordOutcome::Accepted {
            self.passwords.push(password.into());
        }
        outcome
    }
}

fn exchange(server: &mut WebServer, fake: &mut Fake, request: &str) -> String {
    exchange_in(server, fake, request, 4096)
}

fn exchange_in(server: &mut WebServer, fake: &mut Fake, request: &str, size: usize) -> String {
    let mut out = vec![0u8; size];
    let len = server.handle(request.as_bytes(), fake, &mut out);
    String::from_utf8(out[..len].to_vec()).unwrap()
}

fn post(path_query: &str) -> String {
    format!(
        "POST {path_query} HTTP/1.1\r\nHost: ruzina.local\r\nX-DDJ-Control: 1\r\n\
Origin: http://ruzina.local\r\nContent-Length: 0\r\n\r\n"
    )
}

fn status_line(response: &str) -> &str {
    response.split("\r\n").next().unwrap()
}

fn body(response: &str) -> &str {
    response.split_once("\r\n\r\n").unwrap().1
}

#[test]
fn the_setup_page_reads_and_changes_the_decks_settings() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake {
        settings: Some((false, 25)),
        ..Fake::default()
    };
    let read = exchange(
        &mut server,
        &mut fake,
        "GET /api/settings HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
    );
    assert_eq!(status_line(&read), "HTTP/1.1 200 OK");
    assert!(read.contains("\r\nContent-Type: application/json\r\n"));
    assert_eq!(
        body(&read),
        "{\"load_lock\":false,\"jog\":[\"vinyl\",\"cdj\"],\
\"brightness\":{\"percent\":25,\"min\":10,\"max\":50,\"step\":5},\"trim_db\":3,\
\"cue\":\"split\",\"screensaver_min\":2,\"main\":\"dac\",\"main_failed\":false,\"main_dac_suits\":true,\"info\":{\"network\":\"Ruzina-AB2D\",\"firmware\":\"v1 \\\"test\\\"\",\
\"built\":\"Nov 25 2026 12:00:00\",\"controller\":\"DDJ-FLX4\",\
\"sticks\":[{\"tracks\":25,\"media\":\"ready\"},{\"tracks\":0,\"media\":\"removed\"}],\
\"uptime_s\":61,\"slot\":\"ota_1\",\"reset\":\"POWER ON\",\"clock\":null},\"profiles\":[\
{\"name\":\"Pioneer DDJ-FLX4\",\"id\":\"2B73:0045\",\"tested\":true,\"active\":true},\
{\"name\":\"Numark DJ2GO2 Touch\",\"id\":\"15E4:0050\",\"tested\":false,\"active\":false}]}"
    );
    // A change answers with the settings as they then are.
    let changed = exchange(
        &mut server,
        &mut fake,
        &post("/api/settings?name=load_lock&value=1"),
    );
    assert_eq!(status_line(&changed), "HTTP/1.1 200 OK");
    assert!(body(&changed).starts_with("{\"load_lock\":true,"));
    let changed = exchange(
        &mut server,
        &mut fake,
        &post("/api/settings?name=brightness&value=90"),
    );
    assert!(body(&changed).contains("\"percent\":50,"));
    assert_eq!(
        fake.setting_changes,
        [SettingChange::LoadLock(true), SettingChange::Brightness(90)]
    );
    // A wrong name or value changes nothing.
    for query in [
        "/api/settings?name=wifi&value=1",
        "/api/settings?name=trim&value=2",
        "/api/settings?name=jog&deck=3&value=cdj",
    ] {
        let refused = exchange(&mut server, &mut fake, &post(query));
        assert_eq!(status_line(&refused), "HTTP/1.1 400 Bad Request");
    }
    assert_eq!(fake.setting_changes.len(), 2);
    // A change needs the control marker, as every other change does.
    let unmarked = exchange(
        &mut server,
        &mut fake,
        "POST /api/settings?name=load_lock&value=0 HTTP/1.1\r\nHost: ruzina.local\r\n\
Content-Length: 0\r\n\r\n",
    );
    assert_eq!(status_line(&unmarked), "HTTP/1.1 403 Forbidden");
    assert_eq!(fake.setting_changes.len(), 2);
}

fn post_body(path: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: ruzina.local\r\nX-DDJ-Control: 1\r\n\
Origin: http://ruzina.local\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn the_page_sets_the_decks_clock_within_the_rtcs_century() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake {
        has_clock: true,
        settings: Some((false, 20)),
        ..Fake::default()
    };
    let set = exchange(
        &mut server,
        &mut fake,
        &post_body("/api/clock", "{\"unix\":1764633600}"),
    );
    assert_eq!(status_line(&set), "HTTP/1.1 200 OK");
    assert_eq!(fake.clocks, [1_764_633_600]);
    let shown = exchange(
        &mut server,
        &mut fake,
        "GET /api/settings HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
    );
    assert!(shown.contains("\"clock\":1764633600"), "{shown}");
    // Before 2025, past 2099, not a number or without the marker: refused.
    for request in [
        post_body("/api/clock", "{\"unix\":1600000000}"),
        post_body("/api/clock", "{\"unix\":4200000000}"),
        post_body("/api/clock", "{\"unix\":\"now\"}"),
        post_body("/api/clock", "{}"),
    ] {
        let refused = exchange(&mut server, &mut fake, &request);
        assert_eq!(
            status_line(&refused),
            "HTTP/1.1 400 Bad Request",
            "{request}"
        );
    }
    let unmarked =
        post_body("/api/clock", "{\"unix\":1764633600}").replace("X-DDJ-Control: 1\r\n", "");
    assert_eq!(
        status_line(&exchange(&mut server, &mut fake, &unmarked)),
        "HTTP/1.1 403 Forbidden"
    );
    assert_eq!(fake.clocks.len(), 1);
    // A deck without a clock.
    fake.has_clock = false;
    let none = exchange(
        &mut server,
        &mut fake,
        &post_body("/api/clock", "{\"unix\":1764633600}"),
    );
    assert_eq!(status_line(&none), "HTTP/1.1 501 Not Implemented");
}

#[test]
fn a_new_network_password_travels_in_the_body_only() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake {
        password_outcome: Some(PasswordOutcome::Accepted),
        ..Fake::default()
    };
    let taken = exchange(
        &mut server,
        &mut fake,
        &post_body("/api/network", "{\"password\":\"club night 42\"}"),
    );
    assert_eq!(status_line(&taken), "HTTP/1.1 200 OK");
    assert_eq!(fake.passwords, ["club night 42"]);
    // In a query, empty, escaped, cut short or without the marker: refused.
    for request in [
        post("/api/network?password=club12345"),
        post_body("/api/network", "{\"password\":\"\"}"),
        post_body("/api/network", "{\"password\":\"a\\\"bcdefgh\"}"),
        post_body("/api/network", "{\"password\":\"club night 42\"}")
            .replace("Content-Length: 28", "Content-Length: 31"),
    ] {
        let refused = exchange(&mut server, &mut fake, &request);
        assert_eq!(
            status_line(&refused),
            "HTTP/1.1 400 Bad Request",
            "{request}"
        );
    }
    let unmarked = post_body("/api/network", "{\"password\":\"club night 42\"}")
        .replace("X-DDJ-Control: 1\r\n", "");
    assert_eq!(
        status_line(&exchange(&mut server, &mut fake, &unmarked)),
        "HTTP/1.1 403 Forbidden"
    );
    assert_eq!(fake.passwords.len(), 1);
    // The deck's own answers.
    fake.password_outcome = Some(PasswordOutcome::Busy);
    let busy = exchange(
        &mut server,
        &mut fake,
        &post_body("/api/network", "{\"password\":\"club night 42\"}"),
    );
    assert_eq!(status_line(&busy), "HTTP/1.1 409 Conflict");
    fake.password_outcome = Some(PasswordOutcome::Invalid);
    let short = exchange(
        &mut server,
        &mut fake,
        &post_body("/api/network", "{\"password\":\"short\"}"),
    );
    assert_eq!(status_line(&short), "HTTP/1.1 400 Bad Request");
}

#[test]
fn a_deck_without_settings_answers_not_implemented() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    let read = exchange(
        &mut server,
        &mut fake,
        "GET /api/settings HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
    );
    assert_eq!(status_line(&read), "HTTP/1.1 501 Not Implemented");
    let change = exchange(
        &mut server,
        &mut fake,
        &post("/api/settings?name=load_lock&value=1"),
    );
    assert_eq!(status_line(&change), "HTTP/1.1 501 Not Implemented");
}

#[test]
fn status_is_stamped_json_with_an_exact_length() {
    let mut server = WebServer::new(77, AP);
    let mut fake = Fake::default();
    let request = "GET /api/status HTTP/1.1\r\nHost: 192.168.4.1:80\r\n\r\n";
    let first = exchange(&mut server, &mut fake, request);
    assert_eq!(status_line(&first), "HTTP/1.1 200 OK");
    assert!(first.contains("\r\nContent-Type: application/json\r\n"));
    let json = body(&first);
    assert!(first.contains(&format!("\r\nContent-Length: {}\r\n", json.len())));
    assert!(json.starts_with("{\"stamp\":{\"boot\":77,\"sequence\":1,\"library_revision\":null,"));
    assert!(
        json.contains("\"deck1\":{\"title\":\"Helpless\",\"artist\":\"The Flirts\",\"bpm\":118")
    );
    assert!(json.ends_with("\"pfl2\":false}}"));
    let second = exchange(&mut server, &mut fake, request);
    assert!(
        body(&second).contains("\"sequence\":2"),
        "one stamp per response"
    );
}

#[test]
fn control_taps_and_faders_become_semantic_events() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    let ok = exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=cue&deck=2"),
    );
    assert_eq!(status_line(&ok), "HTTP/1.1 200 OK");
    assert_eq!(body(&ok), "OK");
    let press = |pressed| ControlEvent {
        deck: Some(DeckId::Two),
        control: SemanticControl::Cue,
        value: ControlValue::Pressed(pressed),
    };
    assert_eq!(
        fake.controls,
        [press(true), press(false)],
        "a tap, not a hold"
    );

    // Latest-value ordering: an older numbered fader value is not applied.
    fake.controls.clear();
    for seq in [5, 4, 6] {
        let request = post(&format!(
            "/api/control?action=volume&deck=1&value=8000&client=9&seq={seq}"
        ));
        assert_eq!(
            status_line(&exchange(&mut server, &mut fake, &request)),
            "HTTP/1.1 200 OK"
        );
    }
    assert_eq!(fake.controls.len(), 2, "seq 4 arrived late and was dropped");

    fake.busy = true;
    let busy = exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=sync&deck=1"),
    );
    assert_eq!(status_line(&busy), "HTTP/1.1 503 Service Unavailable");
    assert_eq!(body(&busy), "Control queue busy");

    for (query, message) in [
        ("action=dance&deck=1", "Unknown action"),
        ("action=cue&deck=3", "Deck must be 1 or 2"),
        (
            "action=volume&deck=1&value=16384",
            "Control value must be 0..16383",
        ),
        (
            "action=cue&deck=1&password=x",
            "Credentials do not belong in a query",
        ),
    ] {
        let refused = exchange(
            &mut server,
            &mut fake,
            &post(&format!("/api/control?{query}")),
        );
        assert_eq!(status_line(&refused), "HTTP/1.1 400 Bad Request");
        assert_eq!(body(&refused), message);
    }
}

#[test]
fn seeks_are_clamped_and_loads_carry_the_listed_revision() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake {
        duration: Some(10_000),
        ..Fake::default()
    };
    exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=seek&deck=1&value=99000"),
    );
    assert_eq!(fake.seeks, [(DeckId::One, 10_000, None)]);
    exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=seek&deck=2&value=500&generation=4"),
    );
    assert_eq!(fake.seeks[1], (DeckId::Two, 500, Some(4)));
    for (outcome, line, message) in [
        (
            SeekOutcome::NotSeekable,
            "HTTP/1.1 400 Bad Request",
            "Deck not seekable",
        ),
        (
            SeekOutcome::Held,
            "HTTP/1.1 409 Conflict",
            "Deck is scratching or looping",
        ),
        (
            SeekOutcome::TrackChanged,
            "HTTP/1.1 409 Conflict",
            "Deck track changed",
        ),
        (
            SeekOutcome::Busy,
            "HTTP/1.1 503 Service Unavailable",
            "Deck busy",
        ),
    ] {
        fake.seek_outcome = Some(outcome);
        let refused = exchange(
            &mut server,
            &mut fake,
            &post("/api/control?action=seek&deck=1&value=100"),
        );
        assert_eq!(status_line(&refused), line);
        assert_eq!(body(&refused), message);
    }
    fake.seek_outcome = None;

    let ok = exchange(
        &mut server,
        &mut fake,
        &post("/api/load?track_key=42&generation=3&deck=2"),
    );
    assert_eq!(body(&ok), "OK");
    assert_eq!(fake.loads, [(DeckId::Two, 42, 3)]);
    // A load from USB 2 names the revision of USB 2's listing, on either route.
    let usb_2 = exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=load&deck=1&track=5&revision=9&source=2"),
    );
    assert_eq!(body(&usb_2), "OK");
    let usb_2 = exchange(
        &mut server,
        &mut fake,
        &post("/api/load?track_key=6&generation=9&deck=2&source=2"),
    );
    assert_eq!(body(&usb_2), "OK");
    assert_eq!(
        fake.stick_2_loads,
        [(DeckId::One, 5, 9), (DeckId::Two, 6, 9)]
    );
    assert_eq!(fake.loads.len(), 1);
    for query in [
        "/api/control?action=load&deck=1&track=5&source=2",
        "/api/load?track_key=6&generation=9&deck=2&source=3",
    ] {
        let refused = exchange(&mut server, &mut fake, &post(query));
        assert_eq!(status_line(&refused), "HTTP/1.1 400 Bad Request", "{query}");
    }
    assert_eq!(fake.stick_2_loads.len(), 2);
    for (outcome, line, message) in [
        (
            LoadOutcome::Locked,
            "HTTP/1.1 409 Conflict",
            "Deck is playing (load lock)",
        ),
        (
            LoadOutcome::LibraryChanged,
            "HTTP/1.1 409 Conflict",
            "Library generation changed",
        ),
        (
            LoadOutcome::NotFound,
            "HTTP/1.1 404 Not Found",
            "Track not found",
        ),
    ] {
        fake.load_outcome = Some(outcome);
        let refused = exchange(
            &mut server,
            &mut fake,
            &post("/api/load?track_key=42&generation=3&deck=1"),
        );
        assert_eq!(status_line(&refused), line);
        assert_eq!(body(&refused), message);
    }
    let bad = exchange(
        &mut server,
        &mut fake,
        &post("/api/load?track_key=0&generation=3&deck=1"),
    );
    assert_eq!(body(&bad), "Invalid track identity or deck");
}

#[test]
fn admission_routing_and_framing_refusals() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    let cases = [
        // DNS rebinding: a foreign Host never reaches the API.
        (
            "GET /api/status HTTP/1.1\r\nHost: evil.example\r\n\r\n",
            "HTTP/1.1 403 Forbidden",
        ),
        (
            "POST /api/control?action=cue&deck=1 HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
            "HTTP/1.1 403 Forbidden",
        ),
        (
            "POST /api/control?action=cue&deck=1 HTTP/1.1\r\nHost: ruzina.local\r\n\
X-DDJ-Control: 1\r\nOrigin: http://evil.example\r\n\r\n",
            "HTTP/1.1 403 Forbidden",
        ),
        (
            "POST /api/control?action=cue&deck=1 HTTP/1.1\r\nHost: ruzina.local\r\n\
X-DDJ-Control: 1\r\nContent-Length: 4\r\n\r\nbody",
            "HTTP/1.1 413 Payload Too Large",
        ),
        (
            "GET /api/control HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
            "HTTP/1.1 405 Method Not Allowed",
        ),
        (
            "POST /api/nothing HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
            "HTTP/1.1 404 Not Found",
        ),
        (
            "GET /api/status HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            "HTTP/1.1 501 Not Implemented",
        ),
        (
            "GET /api/status HTTP/2.0\r\n\r\n",
            "HTTP/1.1 505 HTTP Version Not Supported",
        ),
        (
            "GET /api/firmware HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
            "HTTP/1.1 501 Not Implemented",
        ),
    ];
    for (request, line) in cases {
        assert_eq!(
            status_line(&exchange(&mut server, &mut fake, request)),
            line,
            "{request}"
        );
    }
    assert!(
        fake.controls.is_empty(),
        "no refused request reached the deck"
    );

    // Any unknown page is the captive portal, whatever the Host.
    let portal = exchange(
        &mut server,
        &mut fake,
        "GET /generate_204 HTTP/1.1\r\nHost: connectivitycheck.gstatic.com\r\n\r\n",
    );
    assert_eq!(status_line(&portal), "HTTP/1.1 302 Found");
    assert!(portal.contains(&format!("\r\nLocation: {CAPTIVE_PORTAL}\r\n")));

    // A buffer too small for the status JSON still gets a framed 500.
    let mut small = [0u8; 300];
    let len = server.handle(
        b"GET /api/status HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
        &mut fake,
        &mut small,
    );
    assert!(
        std::str::from_utf8(&small[..len])
            .unwrap()
            .starts_with("HTTP/1.1 500 ")
    );
}

#[test]
fn the_wave_names_its_track_and_needs_a_deck() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    let get = |query: &str| format!("GET /api/wave{query} HTTP/1.1\r\nHost: ruzina.local\r\n\r\n");
    let one = exchange(&mut server, &mut fake, &get("?deck=1"));
    assert_eq!(status_line(&one), "HTTP/1.1 200 OK");
    assert_eq!(body(&one), "{\"track_key\":7,\"peaks\":\"0080ff\"}");
    let two = exchange(&mut server, &mut fake, &get("?deck=2"));
    assert_eq!(body(&two), "{\"track_key\":0,\"peaks\":\"\"}");
    for query in ["", "?deck=3"] {
        let bad = exchange(&mut server, &mut fake, &get(query));
        assert_eq!(status_line(&bad), "HTTP/1.1 400 Bad Request");
    }
}

#[test]
fn library_pages_cover_one_catalog_revision() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    let get =
        |query: &str| format!("GET /api/library{query} HTTP/1.1\r\nHost: ruzina.local\r\n\r\n");
    let none = exchange(&mut server, &mut fake, &get(""));
    assert_eq!(status_line(&none), "HTTP/1.1 503 Service Unavailable");
    assert_eq!(body(&none), "Library snapshot unavailable");

    fake.library = Some((
        4,
        (1..=40)
            .map(|key| (key, format!("Track number {key}")))
            .collect(),
    ));
    // Small responses: follow `next` until null and collect every row once.
    let mut keys = Vec::new();
    let mut offset = Some(0u32);
    let mut pages = 0;
    while let Some(at) = offset {
        let page = exchange_in(&mut server, &mut fake, &get(&format!("?offset={at}")), 1500);
        assert_eq!(status_line(&page), "HTTP/1.1 200 OK");
        let json = body(&page);
        assert!(json.starts_with(&format!("{{\"generation\":4,\"total\":40,\"offset\":{at},")));
        for part in json.split("\"track_key\":").skip(1) {
            keys.push(part.split(',').next().unwrap().parse::<u32>().unwrap());
        }
        let next = json
            .rsplit_once("\"next\":")
            .unwrap()
            .1
            .trim_end_matches('}');
        offset = (next != "null").then(|| next.parse().unwrap());
        pages += 1;
    }
    assert!(pages > 1, "paged");
    assert_eq!(keys, (1..=40).collect::<Vec<_>>());

    let bad = exchange(&mut server, &mut fake, &get("?offset=-1"));
    assert_eq!(status_line(&bad), "HTTP/1.1 400 Bad Request");

    // USB 2 lists its own catalog, with its own revision; USB 1 is the default.
    let none = exchange(&mut server, &mut fake, &get("?source=2&offset=0"));
    assert_eq!(status_line(&none), "HTTP/1.1 503 Service Unavailable");
    fake.stick_2 = Some((9, vec![(3, "Other stick".into())]));
    let page = exchange(&mut server, &mut fake, &get("?source=2&offset=0"));
    let json = body(&page);
    assert!(
        json.starts_with("{\"generation\":9,\"total\":1,\"offset\":0,"),
        "{json}"
    );
    assert!(json.contains("\"track_key\":3,\"title\":\"Other stick\""));
    let page = exchange(&mut server, &mut fake, &get("?source=1&offset=0"));
    assert!(body(&page).starts_with("{\"generation\":4,\"total\":40,"));
    let bad = exchange(&mut server, &mut fake, &get("?source=3"));
    assert_eq!(status_line(&bad), "HTTP/1.1 400 Bad Request");
    assert_eq!(body(&bad), "Source must be 1 or 2");
    // The status names each stick's revision and the stick of each deck's track.
    let status = exchange(
        &mut server,
        &mut fake,
        "GET /api/status HTTP/1.1\r\nHost: ruzina.local\r\n\r\n",
    );
    let json = body(&status);
    assert!(json.contains("\"library_revisions\":[null,9]"), "{json}");
    assert!(json.contains("\"track_key\":0,\"source\":2}"), "{json}");
}

#[test]
fn the_web_remote_page_is_served_from_the_image() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake::default();
    for (path, asset) in [
        ("/", assets::INDEX),
        ("/index.html", assets::INDEX),
        ("/style.css", assets::STYLE),
        ("/app.js", assets::APP),
    ] {
        let response = exchange_in(
            &mut server,
            &mut fake,
            &format!("GET {path} HTTP/1.1\r\nHost: ruzina.local\r\n\r\n"),
            assets::LARGEST_BYTES + 512,
        );
        assert_eq!(status_line(&response), "HTTP/1.1 200 OK", "{path}");
        assert!(response.contains(&format!("\r\nContent-Type: {}\r\n", asset.content_type)));
        assert_eq!(body(&response).as_bytes(), asset.body, "{path}");
    }
    // The page uses only routes this server implements.
    let app = std::str::from_utf8(assets::APP.body).unwrap();
    for route in [
        "/api/status",
        "/api/control",
        "/api/load",
        "/api/library",
        "/api/wave",
        "/api/ota/p4",
    ] {
        assert!(app.contains(route), "{route}");
    }
    for unimplemented in [
        "/api/ota/config",
        "/api/firmware",
        "/api/recording",
        "/api/controller-profile",
    ] {
        assert!(!app.contains(unimplemented), "{unimplemented}");
    }
    assert!(app.contains("'X-DDJ-Control': '1'"));
}
#[test]
fn review_busy_value_must_remain_retryable() {
    let mut server = WebServer::new(1, AP);
    let mut fake = Fake {
        busy: true,
        ..Fake::default()
    };
    let request = post("/api/control?action=volume&deck=1&value=1000&client=7&seq=12");
    assert_eq!(
        status_line(&exchange(&mut server, &mut fake, &request)),
        "HTTP/1.1 503 Service Unavailable"
    );
    fake.busy = false;
    let retry = exchange(&mut server, &mut fake, &request);
    assert_eq!(status_line(&retry), "HTTP/1.1 200 OK");
    assert_eq!(
        fake.controls.len(),
        1,
        "The accepted retry must actually deliver its value"
    );
    exchange(&mut server, &mut fake, &request);
    assert_eq!(fake.controls.len(), 1, "duplicate must not apply twice");
    fake.busy = true;
    let newer = post("/api/control?action=volume&deck=1&value=2000&client=7&seq=14");
    exchange(&mut server, &mut fake, &newer);
    fake.busy = false;
    let middle = post("/api/control?action=volume&deck=1&value=1500&client=7&seq=13");
    exchange(&mut server, &mut fake, &middle);
    assert_eq!(fake.controls.len(), 2, "unaccepted 14 must not exclude 13");
    exchange(&mut server, &mut fake, &newer);
    exchange(&mut server, &mut fake, &middle);
    assert_eq!(fake.controls.len(), 3, "accepted 14 excludes late 13");
}

#[test]
fn a_page_from_before_a_restart_cannot_seek_load_or_set_a_hot_cue() {
    let mut server = WebServer::new(7, AP);
    let mut fake = Fake::default();
    let commands = [
        "/api/control?action=hot_cue&deck=1&value=1&generation=1",
        "/api/control?action=seek&deck=1&value=100&generation=1",
        "/api/control?action=load&deck=1&track=42&revision=3",
        "/api/load?track_key=42&generation=3&deck=1",
    ];
    for command in commands {
        for boot in ["6", "x"] {
            let refused = exchange(
                &mut server,
                &mut fake,
                &post(&format!("{command}&boot={boot}")),
            );
            assert_eq!(status_line(&refused), "HTTP/1.1 409 Conflict", "{command}");
            assert_eq!(body(&refused), "Deck restarted: try again");
        }
    }
    assert!(fake.seeks.is_empty() && fake.loads.is_empty() && fake.controls.is_empty());
    // This boot's page, and an older page that sends none.
    for command in commands {
        for query in [format!("{command}&boot=7"), command.to_string()] {
            let taken = exchange(&mut server, &mut fake, &post(&query));
            assert_eq!(status_line(&taken), "HTTP/1.1 200 OK", "{query}");
        }
    }
    // PLAY and the faders name no track: a page open over a restart keeps working.
    let play = exchange(
        &mut server,
        &mut fake,
        &post("/api/control?action=play_pause&deck=1&boot=6"),
    );
    assert_eq!(status_line(&play), "HTTP/1.1 200 OK");
}

//! Two-deck mix to MAIN and the headphones, through the product render graph.
//!
//! Both decks decode into their `deck_play` rings. On the USB client task,
//! `controller_audio` takes each packet's frames from 96-frame blocks of
//! `ruzina-audio-runtime`'s `FixedRateRenderGraph`: per-deck resampling to
//! 48 kHz with the Tempo fader as pitch, trim, EQ and filter, the channel
//! faders and crossfader, master gain and the MAIN limiter, plus the
//! headphone mix of the PFL taps and MAIN. The FLX4's mixer controls reach
//! `ruzina-mixer`'s `MixerState` as on the native firmware.
//!
//! A controller that streams at 44.1 kHz (the Inpulse 500 runs only at that
//! rate) gets the same frames through `ruzina-uac`'s `Resampler`, MAIN and
//! headphones together, pulled one packet at a time.
//!
//! A controller that mixes its own headphones (the Inpulse 500: its profile's
//! `native_headphone_controls`, S3CP v4 bit 5) gets the pre-fader cue bus at
//! unity on its headphone channels instead of the software headphone mix: its
//! hardware blends cue with MAIN and sets the level, so the deck must not do it
//! a second time. The software headphone settings stay and apply again with
//! any other controller.
//!
//! Two departures from the product, for a diagnostic on headphones:
//! - Master Volume and Headphone Level start at a quarter until each knob
//!   first moves, instead of the product's full scale.
//! - The headphone output keeps a fixed -12 dB ceiling while the deck sets the
//!   headphone level (a Headphone Level knob the controller reports, or no
//!   controller). A controller whose level is in its own audio hardware (the
//!   S2 MK3), or that mixes its own headphones (the Inpulse 500), gets them in
//!   full: its own knob is the level.
use crate::deck_play::{RINGS, Reader};
use crate::uac_profile::{self, Stage};
#[cfg(feature = "deck-engine")]
use alloc::boxed::Box;
use core::cell::UnsafeCell;
use ruzina_audio_dsp::PcmFrame;
use ruzina_audio_runtime::render::{
    FixedRateRenderGraph, RENDER_BLOCK_FRAMES, RENDER_SAMPLE_RATE_HZ, RenderControl,
    RenderDeckControl, RenderOutputBlock,
};
use ruzina_controller_core::{ControlEvent, ControlValue, DeckId, SemanticControl};
use ruzina_mixer::{HeadphoneGains, MIXER_CONTROL_MAX, MixerState};
use ruzina_uac::resample::Resampler;

/// Frames per render block: each 6 ms USB transfer of 288 frames takes exactly three,
/// so every fill renders the same work. 128-frame blocks gave fills of two or three
/// blocks, and the three-block fills ran over 3 ms.
pub(crate) const MIX_BLOCK_FRAMES: usize = 96;
const _: () = assert!(MIX_BLOCK_FRAMES <= RENDER_BLOCK_FRAMES && 288 % MIX_BLOCK_FRAMES == 0);

/// Render frames one resampled packet may take: a 1 ms packet at 44.1 kHz
/// needs at most 50 (`ruzina-uac` tests), with room for its 45 output frames.
const RESAMPLE_FRAMES: usize = 64;

/// The one device rate below 48 kHz the deck converts to: the descriptor
/// selection offers only 44.1 and 48 kHz.
const CONVERTED_RATE_HZ: u32 = 44_100;

/// MAIN left and right, then headphones left and right.
type Frame4 = [i16; 4];

/// The cue bus alone at unity: headphones for a controller that mixes them.
const NATIVE_HEADPHONES: HeadphoneGains = HeadphoneGains {
    cue: 1.0,
    master: 0.0,
    level: 1.0,
    split_mono: false,
};

/// Fixed headphone headroom on top of the product mix (-12 dB).
const HEADPHONE_CEILING: f32 = 0.25;

/// Master Volume and Headphone Level until each knob first moves, for a knob the
/// controller reports.
const START_LEVEL: u16 = MIXER_CONTROL_MAX / 4;

/// The levels a controller's knob may stand for, in `Mix::level_knobs` order.
const LEVELS: [SemanticControl; 2] = [
    SemanticControl::MasterVolume,
    SemanticControl::HeadphoneLevel,
];

pub(crate) struct Mix {
    graph: Option<FixedRateRenderGraph<'static>>,
    mixer: MixerState,
    /// Faders the Web Remote moved, which the controller's own picks up again.
    #[cfg(feature = "web-remote")]
    takeover: crate::web_remote::Takeover,
    /// Start levels are applied once, before the first control or block.
    started: bool,
    pitch: [i16; 2],
    readers: [Reader; 2],
    block: RenderOutputBlock,
    /// Next frame of `block` to hand out; a full block is consumed.
    position: usize,
    rendered: u32,
    /// Blocks in which a playing deck ran dry before its track ended.
    underruns: [u32; 2],
    limited: u32,
    /// With `deck-engine`, the product deck engine owns playback and pitch.
    #[cfg(feature = "deck-engine")]
    engine: crate::deck_engine::Engine,
    #[cfg(feature = "soak-autoplay")]
    exerciser: crate::soak_autoplay::Exerciser,
    #[cfg(feature = "deck-engine")]
    engine_revision: [u32; 2],
    /// Master Tempo: each deck's keylock, once allocated outside the fill.
    #[cfg(feature = "deck-engine")]
    keylocks: Option<Box<[crate::deck_keylock::Keylock; 2]>>,
    /// Which decks play through their keylock this block.
    keylocked: [bool; 2],
    /// Render blocks with Censor held, per deck, for the log.
    #[cfg(feature = "deck-engine")]
    censor_blocks: [u32; 2],
    /// The settings last applied, packed, and the MAIN trim's gain from them.
    #[cfg(feature = "deck-engine")]
    settings: Option<u32>,
    #[cfg(feature = "deck-engine")]
    trim: f32,
    /// The Settings page's HEADPHONES SPLIT: master left, cue right, both mono.
    #[cfg(feature = "deck-engine")]
    cue_split: bool,
    /// 48 kHz to the device's rate, and the rate it was made for; none at
    /// 48 kHz. Its buffers live here, not on the USB callback's stack.
    resampler: Option<(u32, Resampler<4>)>,
    /// The bound controller mixes its own headphones.
    native_headphones: bool,
    /// Whether the bound controller reports a knob for Master Volume and for Headphone
    /// Level; both until a controller binds. A level no knob reports is the controller's
    /// own, in its audio hardware, so it stays full here.
    level_knobs: [bool; 2],
    /// The levels set full for a controller without their knob, which start low again
    /// for one that has it.
    levels_raised: [bool; 2],
    resample_in: [Frame4; RESAMPLE_FRAMES],
    resample_out: [Frame4; RESAMPLE_FRAMES],
}

impl Mix {
    pub(crate) const fn new() -> Self {
        Self {
            graph: None,
            mixer: MixerState::new(),
            #[cfg(feature = "web-remote")]
            takeover: crate::web_remote::Takeover::new(),
            started: false,
            pitch: [0; 2],
            readers: [Reader::new(), Reader::new()],
            block: RenderOutputBlock::silence(),
            position: MIX_BLOCK_FRAMES,
            rendered: 0,
            underruns: [0; 2],
            limited: 0,
            #[cfg(feature = "deck-engine")]
            engine: crate::deck_engine::Engine::new(),
            #[cfg(feature = "soak-autoplay")]
            exerciser: crate::soak_autoplay::Exerciser::new(),
            #[cfg(feature = "deck-engine")]
            engine_revision: [0; 2],
            #[cfg(feature = "deck-engine")]
            keylocks: None,
            keylocked: [false; 2],
            #[cfg(feature = "deck-engine")]
            censor_blocks: [0; 2],
            #[cfg(feature = "deck-engine")]
            settings: None,
            #[cfg(feature = "deck-engine")]
            trim: 1.0,
            #[cfg(feature = "deck-engine")]
            cue_split: false,
            resampler: None,
            native_headphones: false,
            level_knobs: [true; 2],
            levels_raised: [false; 2],
            resample_in: [[0; 4]; RESAMPLE_FRAMES],
            resample_out: [[0; 4]; RESAMPLE_FRAMES],
        }
    }

    /// The deck's settings, when they changed: LOAD LOCK and the jogs to the engine,
    /// the trim to MAIN, the cue mode to the headphones. Once per USB client turn,
    /// outside the fill.
    #[cfg(feature = "deck-engine")]
    pub(crate) fn apply_settings(&mut self) {
        let packed = crate::deck_settings::current_packed();
        if self.settings == Some(packed) {
            return;
        }
        self.settings = Some(packed);
        let settings = crate::deck_settings::current();
        self.engine.apply_settings(&settings);
        self.trim = crate::deck_settings::trim_gain(settings.master_trim);
        self.cue_split = settings.cue_mode == ruzina_settings::CueMode::SplitMono;
    }

    #[cfg(feature = "deck-engine")]
    pub(crate) fn engine(&mut self) -> &mut crate::deck_engine::Engine {
        &mut self.engine
    }

    /// Whether each deck's reader plays Censor's backward audio.
    #[cfg(all(test, feature = "deck-engine"))]
    pub(crate) fn censoring(&self) -> [bool; 2] {
        self.readers.map(|reader| reader.censoring())
    }

    /// A controller event: as [`Mix::control`], except a fader the Web Remote moved, which
    /// counts again only once the physical one reaches it (soft takeover).
    #[cfg(feature = "web-remote")]
    pub(crate) fn controller_control(&mut self, event: &ControlEvent) {
        if self.takeover.admit(event) {
            self.control(event);
        }
    }

    /// A Web Remote event: as [`Mix::control`], and a fader's value is the one the
    /// controller's must reach before it counts again.
    #[cfg(feature = "web-remote")]
    pub(crate) fn web_control(&mut self, event: &ControlEvent) {
        self.takeover.claim(event);
        self.control(event);
    }

    /// The bound controller's profile lets the channel filter work without Smart CFX
    /// (S3CP v4 FILTER_ALWAYS); off with no controller.
    #[cfg(feature = "idf-controller-midi")]
    pub(crate) fn set_channel_filter_always(&mut self, always: bool) {
        self.mixer.set_channel_filter_always(always);
    }

    /// The bound controller's profile mixes its own headphones (S3CP v4
    /// NATIVE_HEADPHONES); off with no controller.
    #[cfg(feature = "idf-controller-midi")]
    pub(crate) fn set_native_headphones(&mut self, native: bool) {
        self.native_headphones = native;
    }

    /// Whether the headphones are split mono (always off without the engine, which
    /// carries the settings).
    const fn cue_split(&self) -> bool {
        #[cfg(feature = "deck-engine")]
        {
            self.cue_split
        }
    }

    /// The headphones' gains the next block renders with.
    #[cfg(all(test, feature = "deck-engine"))]
    pub(crate) fn headphone_gains(&self) -> HeadphoneGains {
        self.render_control([false; 2]).headphones
    }

    #[cfg(test)]
    pub(crate) const fn native_headphones(&self) -> bool {
        self.native_headphones
    }

    /// The headphones' gain on top of the mix: [`HEADPHONE_CEILING`] while the deck sets
    /// their level, full when the controller does, in its own mix or its own hardware.
    /// Before, the S2 MK3's headphones were 12 dB down at its knob's top.
    pub(crate) const fn headphone_ceiling(&self) -> f32 {
        if self.native_headphones || !self.level_knobs[1] {
            1.0
        } else {
            HEADPHONE_CEILING
        }
    }

    /// Master Volume and Headphone Level as the mixer has them.
    #[cfg(test)]
    pub(crate) const fn levels(&self) -> [u16; 2] {
        [self.mixer.master_volume(), self.mixer.headphone_level()]
    }

    /// The mixer's settings, for the Web Remote's status.
    #[cfg(feature = "web-remote")]
    pub(crate) const fn mixer(&self) -> &MixerState {
        &self.mixer
    }

    /// The soak DJ's next event, through the mixer and the deck engine as from a
    /// controller. Returns the gesture that just started, for the log.
    #[cfg(feature = "soak-autoplay")]
    pub(crate) fn exercise(&mut self, now_ms: u32) -> Option<u32> {
        let playing = self.engine.playing();
        if let Some(event) = self.exerciser.next(now_ms, playing) {
            self.control(&event);
        }
        self.exerciser.take_started()
    }

    /// Everything the controller's LEDs show.
    #[cfg(feature = "deck-engine")]
    pub(crate) fn refresh_leds(&self, leds: &mut ruzina_controller_core::ControllerLedFrame) {
        use ruzina_controller_core::{LedState, LedUpdate, SemanticLedId};
        self.engine.refresh_leds(leds);
        let mut set = |led, deck, on| {
            let state = if on { LedState::On } else { LedState::Off };
            leds.set(LedUpdate { led, deck, state });
        };
        for deck in [DeckId::One, DeckId::Two] {
            set(
                SemanticLedId::PFL,
                Some(deck),
                self.mixer.deck(deck).pfl_enabled,
            );
        }
        set(
            SemanticLedId::SMART_CFX,
            None,
            self.mixer.smart_cfx_enabled(),
        );
        set(
            SemanticLedId::SMART_FADER,
            None,
            self.mixer.smart_fader_enabled(),
        );
        set(
            SemanticLedId::MASTER_CUE,
            None,
            self.mixer.master_cue_enabled(),
        );
    }

    /// Moves to the render graph with effects once the SD owner published
    /// their memory, before any track can load. Outside the USB audio fill.
    #[cfg(feature = "deck-engine")]
    pub(crate) fn attach_fx(&mut self) {
        if let Some(storage) = crate::deck_resources::take_fx_storage() {
            self.graph = FixedRateRenderGraph::with_fx(storage).ok();
        }
    }

    /// Allocates the decks' keylocks for Master Tempo, once, outside the USB audio fill.
    #[cfg(feature = "deck-engine")]
    pub(crate) fn attach_keylocks(&mut self) {
        if self.keylocks.is_none() {
            self.keylocks = Some(crate::deck_keylock::Keylock::boxed_pair());
        }
    }

    fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        for (control, reported) in LEVELS.into_iter().zip(self.level_knobs) {
            if reported {
                self.set_level(control, START_LEVEL);
            }
        }
    }

    fn set_level(&mut self, control: SemanticControl, value: u16) {
        self.mixer.handle_control(ControlEvent {
            deck: None,
            control,
            value: ControlValue::Absolute {
                value,
                max: MIXER_CONTROL_MAX,
            },
        });
    }

    /// Which of Master Volume and Headphone Level the bound controller reports a knob
    /// for (both with no controller). A level without one goes full; one set full before
    /// goes back to `START_LEVEL` once a knob reports it again, until the knob moves.
    #[cfg(feature = "idf-controller-midi")]
    pub(crate) fn set_level_knobs(&mut self, reported: [bool; 2]) {
        for (index, control) in LEVELS.into_iter().enumerate() {
            if !reported[index] {
                self.set_level(control, MIXER_CONTROL_MAX);
                self.levels_raised[index] = true;
            } else if self.levels_raised[index] {
                self.set_level(control, START_LEVEL);
                self.levels_raised[index] = false;
            }
        }
        self.level_knobs = reported;
    }

    /// One controller event into the mixer, and into the deck engine with
    /// `deck-engine` (else the Tempo faders set the pitch directly).
    pub(crate) fn control(&mut self, event: &ControlEvent) {
        self.start();
        #[cfg(feature = "deck-engine")]
        self.engine.control(event);
        self.mixer.handle_control(*event);
    }

    /// The render control for this block, built as the native render owner
    /// builds it from the mixer.
    fn render_control(&self, playing: [bool; 2]) -> RenderControl {
        let gains = self.mixer.stage_gains();
        let mut control = RenderControl::idle();
        control.master_gain = gains.master;
        #[cfg(feature = "deck-engine")]
        {
            control.master_gain *= self.trim;
        }
        // A controller that mixes its own headphones gets the cue alone, in either
        // cue mode: it blends in the master itself.
        control.headphones = if self.native_headphones {
            NATIVE_HEADPHONES
        } else if self.cue_split() {
            self.mixer.split_headphone_gains()
        } else {
            self.mixer.headphone_gains()
        };
        #[cfg(feature = "deck-engine")]
        let fx = self.engine.fx_controls();
        for (index, deck) in [DeckId::One, DeckId::Two].into_iter().enumerate() {
            let mixer_deck = self.mixer.deck(deck);
            let rate = self.readers[index].rate();
            // A jog gesture sets its own speed, one frame per output frame.
            let scratching = self.readers[index].scratching();
            // Master Tempo's stretch moves the track at the tempo; the graph then only
            // resamples.
            let keylocked = self.keylocked[index];
            control.decks[index] = RenderDeckControl {
                source_epoch: 1,
                playing: (playing[index] || scratching) && rate != 0,
                stream_generation: 1,
                source_sample_rate_hz: if rate != 0 && !scratching {
                    rate
                } else {
                    RENDER_SAMPLE_RATE_HZ
                },
                pitch_centipercent: if scratching || keylocked {
                    0
                } else {
                    self.pitch[index]
                },
                pre_gain: gains.pre[index],
                post_gain: gains.post[index],
                eq_low: mixer_deck.eq_low,
                eq_mid: mixer_deck.eq_mid,
                eq_high: mixer_deck.eq_high,
                filter_raw: self.mixer.effective_filter_raw(deck),
                filter_enabled: self.mixer.channel_filter_enabled(),
                pfl_enabled: mixer_deck.pfl_enabled,
                ..RenderDeckControl::idle()
            };
            #[cfg(feature = "deck-engine")]
            {
                control.decks[index].fx = fx[index];
            }
        }
        control
    }

    /// Renders the next block; with `deck-engine`, the engine's playback
    /// replaces `playing`.
    #[cfg_attr(feature = "deck-engine", allow(unused_variables))]
    fn render(&mut self, playing: [bool; 2]) {
        let _profile = uac_profile::scope(Stage::Init);
        uac_profile::block();
        // Ordinary source changes take effect at a block boundary.
        // Finish the cached suffix first: both readers have already committed
        // its source frames. Revocation bypasses this delay in fill().
        #[cfg(feature = "deck-engine")]
        let (playing, pitch) = self.engine.transport();
        #[cfg(feature = "deck-engine")]
        {
            self.pitch = pitch;
        }
        if self.graph.is_none() {
            build_graph(&mut self.graph);
        }
        self.render_ready_block(playing);
    }

    // Keep the graph's temporaries off the LOAD commit path. Both share the
    // USB task stack, but the transport finishes before this block is mixed.
    #[inline(never)]
    fn render_ready_block(&mut self, playing: [bool; 2]) {
        let graph = self.graph.as_mut().expect("graph built above");
        uac_profile::stage(Stage::Transport);
        let mut changed = [false; 2];
        for (deck, reader) in self.readers.iter_mut().enumerate() {
            changed[deck] = reader.sync(&RINGS[deck]);
            #[cfg(feature = "deck-engine")]
            {
                changed[deck] |= self.engine_revision[deck] != self.engine.revision()[deck];
            }
            if changed[deck] {
                graph.reset_deck(deck);
            }
        }
        #[cfg(feature = "deck-engine")]
        {
            self.engine_revision = self.engine.revision();
            let master_tempo = self.engine.master_tempo();
            let censor = self.engine.censor();
            for (deck, reader) in self.readers.iter_mut().enumerate() {
                match self.engine.take_loop_command(deck) {
                    Some(crate::deck_engine::LoopCommand::Set(start, end)) => {
                        reader.set_loop(reader.frame_at_ms(start), reader.frame_at_ms(end));
                    }
                    Some(crate::deck_engine::LoopCommand::Clear) => reader.clear_loop(),
                    None => {}
                }
                // The beat sync's phase jump: the nearest, else the nearest the other
                // way, whichever the history or the ring holds.
                if let Some((nearest, other)) = self.engine.take_phase_jump(deck) {
                    let rate = i64::from(reader.rate());
                    let jumped = [nearest, other].into_iter().find(|&ms| {
                        reader.shift(&RINGS[deck], (i64::from(ms) * rate / 1000) as i32)
                    });
                    self.engine.phase_jumped(deck, jumped);
                }
                let scratch = self.engine.take_scratch(deck);
                // A keylock that stops on the same source, as a scratch or Censor takes
                // the deck or Master Tempo goes off, gives back the frames it took but
                // did not play: the reader steps back over them, so nothing is skipped.
                // On a new source (load, seek) it simply starts over.
                let was = self.keylocked[deck];
                if was
                    && !changed[deck]
                    && (scratch.is_some() || censor[deck] || !master_tempo[deck])
                    && let Some(keylocks) = self.keylocks.as_ref()
                {
                    let lag = keylocks[deck].lag();
                    // Given back, those frames are no longer ahead of what is heard,
                    // which is where Censor starts.
                    if reader.shift(&RINGS[deck], -(lag.min(i32::MAX as u32) as i32)) {
                        reader.set_lag(0);
                    }
                }
                match scratch {
                    Some(ticks) => {
                        reader.begin_scratch(playing[deck]);
                        reader.scratch_jog(ticks);
                    }
                    None => reader.end_scratch(playing[deck]),
                }
                reader.set_censor(censor[deck]);
                if censor[deck] {
                    self.censor_blocks[deck] = self.censor_blocks[deck].wrapping_add(1);
                }
                // Master Tempo plays a deck through its keylock, but not while it
                // scratches or Censor plays it backwards.
                let keylocked = master_tempo[deck]
                    && !reader.scratching()
                    && !reader.censoring()
                    && reader.rate() != 0
                    && self.keylocks.is_some();
                if let Some(keylocks) = self.keylocks.as_mut()
                    && (keylocked != was || changed[deck])
                {
                    keylocks[deck].stop();
                }
                self.keylocked[deck] = keylocked;
                // A paused deck keeps its keylock for when it plays on, but renders none.
                #[cfg(feature = "uac-profile")]
                KEYLOCKING[deck].store(
                    keylocked && playing[deck],
                    core::sync::atomic::Ordering::Relaxed,
                );
            }
        }
        uac_profile::stage(Stage::Control);
        let control = self.render_control(playing);
        let graph = self.graph.as_mut().expect("graph built above");
        let readers = &mut self.readers;
        #[cfg(feature = "deck-engine")]
        let (keylocks, keylocked) = (&mut self.keylocks, self.keylocked);
        #[cfg(feature = "deck-engine")]
        let tempo = self
            .pitch
            .map(ruzina_audio_runtime::render::tempo_factor_from_centipercent);
        // For the fill profile: a keylock that starts over in this block, after a load, a
        // seek, a scratch or Master Tempo going on, fills its window from the deck at once.
        #[cfg(feature = "uac-profile")]
        if let Some(keylocks) = keylocks.as_ref() {
            for deck in 0..2 {
                if keylocked[deck] && playing[deck] && !keylocks[deck].running() {
                    KEYLOCK_STARTS.fetch_or(1 << deck, core::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        uac_profile::stage(Stage::Graph);
        let report =
            graph.render_block_frames(control, &mut self.block, MIX_BLOCK_FRAMES, |deck| {
                let reader = &mut readers[deck];
                #[cfg(feature = "deck-engine")]
                if keylocked[deck]
                    && let Some(keylocks) = keylocks.as_mut()
                {
                    return keylocks[deck].next(tempo[deck], || reader.pop(&RINGS[deck]));
                }
                reader.pop(&RINGS[deck])
            });
        uac_profile::stage(Stage::Progress);
        // The deck's position is what is heard, behind what the stretch already took, on
        // the tempo's own line.
        #[cfg(feature = "deck-engine")]
        for (deck, reader) in readers.iter_mut().enumerate() {
            let lag = match keylocks.as_ref() {
                Some(keylocks) if keylocked[deck] => keylocks[deck].heard_lag(),
                _ => 0,
            };
            reader.set_lag(lag);
        }
        for (deck, reader) in readers.iter().enumerate() {
            reader.commit(&RINGS[deck]);
            if playing[deck] {
                RINGS[deck].record_supply(self.pitch[deck]);
            }
            if report.underflow_frames[deck] != 0 && !reader.ended(&RINGS[deck]) {
                self.underruns[deck] = self.underruns[deck].wrapping_add(1);
            }
        }
        self.rendered = self
            .rendered
            .wrapping_add(u32::from(report.rendered_frames));
        self.limited = self.limited.wrapping_add(report.limiter.limited_samples);
        self.position = 0;
        #[cfg(feature = "deck-engine")]
        {
            for (deck, reader) in self.readers.iter_mut().enumerate() {
                if let Some(start) = self.engine.loop_start_ms(deck)
                    && let Some(ms) = reader.take_loop_miss(start)
                {
                    self.engine.seek_loop_start(deck, ms);
                }
            }
            self.engine
                .progress(&self.readers, u32::from(report.rendered_frames));
            crate::deck_view::PEAKS.add(report.channel_peak);
            crate::deck_view::LED_PEAKS.add(report.channel_peak);
            #[cfg(feature = "web-remote")]
            crate::deck_view::WEB_PEAKS.add(report.channel_peak);
        }
    }

    #[cfg(feature = "deck-engine")]
    pub(crate) fn tick(&mut self) {
        self.engine.transport();
    }

    /// Fills one packet of MAIN and headphone frames: at the render rate as
    /// they are, at 44.1 kHz through the resampler, silent at any other rate.
    pub(crate) fn fill(
        &mut self,
        main: &mut [PcmFrame],
        headphones: &mut [PcmFrame],
        device_rate: u32,
        playing: [bool; 2],
    ) {
        let _profile = uac_profile::scope(Stage::Init);
        self.start();
        uac_profile::stage(Stage::Transport);
        #[cfg(feature = "deck-engine")]
        self.tick();
        if crate::media_signal::muted() {
            // Clear in place: constructing a whole 2 KiB RenderOutputBlock
            // temporary here exceeds the USB callback stack-chain budget.
            self.block.main.fill(PcmFrame::default());
            self.block.headphones.fill(PcmFrame::default());
            for pfl in &mut self.block.pfl {
                pfl.fill(PcmFrame::default());
            }
            self.position = MIX_BLOCK_FRAMES;
            self.resampler = None;
            if let Some(graph) = self.graph.as_mut() {
                graph.reset_deck(0);
                graph.reset_deck(1);
            }
            main.fill(PcmFrame::default());
            headphones.fill(PcmFrame::default());
            return;
        }
        uac_profile::stage(Stage::Copy);
        if device_rate == RENDER_SAMPLE_RATE_HZ {
            self.resampler = None;
            for (main, headphones) in main.iter_mut().zip(headphones.iter_mut()) {
                (*main, *headphones) = self.next_frame(playing);
            }
        } else if device_rate != CONVERTED_RATE_HZ
            || !self.fill_resampled(main, headphones, device_rate, playing)
        {
            main.fill(PcmFrame::default());
            headphones.fill(PcmFrame::default());
        }
    }

    /// The next 48 kHz MAIN and headphone frame, rendering a block when the
    /// last one is used up.
    fn next_frame(&mut self, playing: [bool; 2]) -> (PcmFrame, PcmFrame) {
        if self.position >= MIX_BLOCK_FRAMES {
            self.render(playing);
        }
        let main = self.block.main[self.position];
        let monitor = self.block.headphones[self.position];
        self.position += 1;
        // The controller's own level stands in for the ceiling.
        let ceiling = self.headphone_ceiling();
        (
            main,
            PcmFrame {
                left: (f32::from(monitor.left) * ceiling) as i16,
                right: (f32::from(monitor.right) * ceiling) as i16,
            },
        )
    }

    /// One packet at `device_rate` (44.1 kHz): exactly the render frames it
    /// needs, converted. False, and nothing taken, when the rate or the packet
    /// cannot be served.
    fn fill_resampled(
        &mut self,
        main: &mut [PcmFrame],
        headphones: &mut [PcmFrame],
        device_rate: u32,
        playing: [bool; 2],
    ) -> bool {
        let frames = main.len().min(headphones.len());
        if self.resampler.is_none_or(|(rate, _)| rate != device_rate) {
            self.resampler = Resampler::new(RENDER_SAMPLE_RATE_HZ, device_rate)
                .ok()
                .map(|resampler| (device_rate, resampler));
        }
        let Some(needed) = self
            .resampler
            .as_ref()
            .map(|(_, resampler)| resampler.input_needed(frames))
            .filter(|needed| *needed <= RESAMPLE_FRAMES && frames <= RESAMPLE_FRAMES)
        else {
            return false;
        };
        for at in 0..needed {
            let (main, monitor) = self.next_frame(playing);
            self.resample_in[at] = [main.left, main.right, monitor.left, monitor.right];
        }
        let Some((_, resampler)) = self.resampler.as_mut() else {
            return false;
        };
        let produced = resampler.process(&self.resample_in[..needed], &mut self.resample_out);
        if produced != Ok(frames) {
            // Never expected: start the conversion over on the next packet.
            self.resampler = None;
            return false;
        }
        for ((main, headphones), [ml, mr, hl, hr]) in main
            .iter_mut()
            .zip(headphones.iter_mut())
            .zip(self.resample_out.iter().copied())
        {
            *main = PcmFrame {
                left: ml,
                right: mr,
            };
            *headphones = PcmFrame {
                left: hl,
                right: hr,
            };
        }
        true
    }

    /// Rendered frames, underrun blocks per deck, buffered frames and rate
    /// per deck, and limited MAIN samples.
    pub(crate) fn stats(&self) -> [u32; 8] {
        [
            self.rendered,
            self.underruns[0],
            self.underruns[1],
            self.readers[0].buffered(&RINGS[0]),
            self.readers[1].buffered(&RINGS[1]),
            self.readers[0].rate(),
            self.readers[1].rate(),
            self.limited,
        ]
    }
}

/// The graph without effects, for a mix that renders before it has any. The graph is
/// built on the stack before it moves into `slot` (about 1.3 KiB); out of line, that
/// space is taken only on the first block, not in every fill's frame.
#[cold]
#[inline(never)]
fn build_graph(slot: &mut Option<FixedRateRenderGraph<'static>>) {
    *slot = Some(FixedRateRenderGraph::new());
}

struct Shared(UnsafeCell<Mix>);
// SAFETY: only the C USB client task renders, routes controls and reads the
// counters (the MIDI and UAC exports share that task).
unsafe impl Sync for Shared {}
static MIX: Shared = Shared(UnsafeCell::new(Mix::new()));

/// Whether each deck plays through its keylock, for the fill profile: Master Tempo is on
/// and the deck neither scratches nor stands still. The setting alone says less.
#[cfg(feature = "uac-profile")]
pub(crate) static KEYLOCKING: [core::sync::atomic::AtomicBool; 2] =
    [const { core::sync::atomic::AtomicBool::new(false) }; 2];

/// The decks whose keylock started over since the fill profile last asked: bit 0 deck 1,
/// bit 1 deck 2.
#[cfg(feature = "uac-profile")]
static KEYLOCK_STARTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The decks whose keylock started over during the fill just made (bit 0 deck 1, bit 1
/// deck 2), and none from now on. USB client task only, after the fill.
#[cfg(feature = "uac-profile")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_keylock_starts() -> u32 {
    KEYLOCK_STARTS.swap(0, core::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn with<R>(f: impl FnOnce(&mut Mix) -> R) -> R {
    // SAFETY: single caller task (see `Shared`); no reference escapes `f`.
    f(unsafe { &mut *MIX.0.get() })
}

/// Writes the `Mix::stats` counters to `out[0..8]`.
///
/// # Safety
/// `out` must be valid for eight `u32` writes. USB client task only.
#[cfg(feature = "idf-deck-mix")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_mix_stats(out: *mut u32) {
    if out.is_null() {
        return;
    }
    let values = with(|mix| mix.stats());
    // SAFETY: the caller provides eight writable u32 slots.
    unsafe { core::ptr::copy_nonoverlapping(values.as_ptr(), out, values.len()) };
}

/// The deck engine's refused loads since boot. USB client task only.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_engine_refused_loads() -> u32 {
    with(|mix| mix.engine().refused_loads())
}

/// Writes Censor's telemetry to `out[0..10]`, five values a deck: render blocks with
/// Censor held, starts, frames played backwards, history edges reached, and ends forced
/// by the jog or a new source.
///
/// # Safety
/// `out` must be valid for ten `u32` writes. USB client task only.
#[cfg(feature = "idf-deck-engine")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ruzina_legacy_censor_stats(out: *mut u32) {
    if out.is_null() {
        return;
    }
    let values: [u32; 10] = with(|mix| {
        let mut values = [0; 10];
        for deck in 0..2 {
            let reader = mix.readers[deck].censor_stats();
            values[deck * 5] = mix.censor_blocks[deck];
            values[deck * 5 + 1..deck * 5 + 5].copy_from_slice(&reader);
        }
        values
    });
    // SAFETY: the caller provides ten writable u32 slots.
    unsafe { core::ptr::copy_nonoverlapping(values.as_ptr(), out, values.len()) };
}

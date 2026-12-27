//! Where MAIN plays: the controller's MAIN channels or the external DAC (a PCM5102A on
//! I2S, `main/main_dac.c`), as the Settings page chooses (`MainOutput`).
//!
//! - **Clock:** the controller's stream still paces the mix. Each USB audio fill copies
//!   its MAIN frames into the DAC's ring as well, and `main_dac.c`'s own task moves them
//!   on to the I2S DMA; the controller gets silence on its MAIN channels and keeps the
//!   headphones. The FLX4 takes its rate from the deck's own USB frames and the I2S
//!   clock comes from the same crystal, so the two run at one rate; the C side counts
//!   frames it had no room for, and the times its ring ran empty.
//! - **Change:** MAIN fades out over [`FADE_FRAMES`] on the output it leaves, the DAC is
//!   asked to start or stop, and MAIN fades in on the other once that is done; it stays
//!   silent while the DAC starts. The DAC's task starts and stops the stream: the fill
//!   calls nothing from IDF, for its stack has no room for it. The headphones are not
//!   touched.
//! - **No DAC wired:** the PCM5102A cannot be asked whether it is there; with the
//!   external DAC chosen, MAIN streams to its pins either way. Only a DAC that the I2S
//!   driver could not start counts as failed: MAIN is then silent, not sent back to the
//!   controller, until the choice changes.
//! - **From the DAC back to the controller,** the DAC still plays what its buffer holds
//!   while the controller fades in, so both may sound for a moment. Accepted by the owner
//!   (2026-12-27): both are faded, and waiting would leave a gap in MAIN.
//! - **Controllers the DAC does not suit:** one that sets MAIN's level in its own hardware
//!   (the S2 MK3) would leave the DAC at full level with no knob for it, and one that mixes
//!   its own headphones (the Inpulse 500) needs MAIN on its USB channels. MAIN stays on
//!   these whatever the setting ([`dac_suits`]), which is kept for the next controller.
//! - **No controller:** nothing paces the mix, so the DAC plays silence, as the
//!   controller's own MAIN would.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use ruzina_audio_dsp::PcmFrame;
use ruzina_settings::MainOutput;

/// Ten milliseconds at 48 kHz: long enough not to click, short enough not to be heard as
/// a gap.
pub(crate) const FADE_FRAMES: u32 = 480;

/// What the DAC's task made of the last request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DacStatus {
    /// Stopped, or still starting.
    Idle,
    /// Streaming at this rate.
    Running(u32),
    /// The I2S driver failed to start, or stopped taking frames (`main_dac.c`).
    Failed,
}

/// The I2S DAC's driver.
pub(crate) trait Dac {
    /// Asks for the stream at `rate`, or stopped with 0, without waiting. A start fills
    /// the DMA ring with silence and then lifts the hardware mute; a stop mutes first.
    fn request(&mut self, rate: u32);
    fn status(&self) -> DacStatus;
    /// Queues `frames` without waiting.
    fn write(&mut self, frames: &[PcmFrame]);
}

/// What MAIN plays on now, for the Settings page and the Web Remote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MainState {
    Controller,
    ExternalDac,
    /// The external DAC is chosen but its driver failed: MAIN is silent.
    DacFailed,
}

static STATE: AtomicU32 = AtomicU32::new(0);

/// What MAIN plays on now.
pub(crate) fn state() -> MainState {
    match STATE.load(Ordering::Acquire) {
        1 => MainState::ExternalDac,
        2 => MainState::DacFailed,
        _ => MainState::Controller,
    }
}

/// Whether the attached controller leaves MAIN to the external DAC; so without one.
static DAC_SUITS: AtomicBool = AtomicBool::new(true);

/// The controller that attaches, before its audio starts: whether the external DAC suits it.
#[cfg_attr(not(feature = "idf-controller-midi"), allow(dead_code))]
pub(crate) fn set_dac_suits(suits: bool) {
    DAC_SUITS.store(suits, Ordering::Release);
}

/// Whether MAIN may play on the external DAC with the attached controller.
pub(crate) fn dac_suits() -> bool {
    DAC_SUITS.load(Ordering::Acquire)
}

pub(crate) struct MainOut {
    active: MainOutput,
    /// How far in MAIN is faded, 0 (silent) to [`FADE_FRAMES`].
    gain: u32,
    /// The rate asked of the DAC; 0 while it is to be stopped.
    asked: u32,
}

impl MainOut {
    pub(crate) const fn new() -> Self {
        Self {
            active: MainOutput::Controller,
            gain: FADE_FRAMES,
            asked: 0,
        }
    }

    /// [`Self::route`] to the output the settings choose, or to the controller when the DAC
    /// does not suit it. Then nothing more plays on the DAC, not even a fade: MAIN may be
    /// at full level.
    pub(crate) fn route_chosen(
        &mut self,
        main: &mut [PcmFrame],
        chosen: MainOutput,
        suits: bool,
        rate: u32,
        dac: &mut impl Dac,
    ) {
        if suits {
            return self.route(main, chosen, rate, dac);
        }
        if self.active == MainOutput::ExternalDac {
            self.gain = 0;
        }
        self.route(main, MainOutput::Controller, rate, dac);
    }

    /// Routes one packet of MAIN, `main`, at `rate`: fades it toward `wanted`, hands it to
    /// the DAC while that is the output, and leaves the controller silence then.
    pub(crate) fn route(
        &mut self,
        main: &mut [PcmFrame],
        wanted: MainOutput,
        rate: u32,
        dac: &mut impl Dac,
    ) {
        let status = dac.status();
        // The DAC streams at the controller's rate: MAIN may play on it.
        let streaming =
            self.active == MainOutput::ExternalDac && status == DacStatus::Running(rate);
        let target =
            if wanted == self.active && (self.active == MainOutput::Controller || streaming) {
                FADE_FRAMES
            } else {
                0
            };
        for frame in main.iter_mut() {
            if self.gain < target {
                self.gain += 1;
            } else if self.gain > target {
                self.gain -= 1;
            }
            if self.gain < FADE_FRAMES {
                *frame = scaled(*frame, self.gain);
            }
        }
        if self.active == MainOutput::ExternalDac {
            if streaming {
                dac.write(main);
            }
            main.fill(PcmFrame::default());
        }
        if self.gain == 0 {
            if wanted != self.active {
                // Faded out: change over, so MAIN fades in on the other output.
                self.active = wanted;
                self.ask(
                    if wanted == MainOutput::ExternalDac {
                        rate
                    } else {
                        0
                    },
                    dac,
                );
            } else if self.active == MainOutput::ExternalDac && self.asked != rate {
                // A new stream rate (another controller): the DAC starts over at it.
                self.ask(rate, dac);
            }
        }
        STATE.store(
            match (self.active, status) {
                (MainOutput::Controller, _) => 0,
                (MainOutput::ExternalDac, DacStatus::Failed) => 2,
                (MainOutput::ExternalDac, _) => 1,
            },
            Ordering::Release,
        );
    }

    fn ask(&mut self, rate: u32, dac: &mut impl Dac) {
        self.asked = rate;
        dac.request(rate);
    }
}

fn scaled(frame: PcmFrame, gain: u32) -> PcmFrame {
    let scale = |sample: i16| (i32::from(sample) * gain as i32 / FADE_FRAMES as i32) as i16;
    PcmFrame {
        left: scale(frame.left),
        right: scale(frame.right),
    }
}

/// The DAC on the board: `main/main_dac.c`.
#[cfg(all(feature = "idf-controller-audio", not(test)))]
pub(crate) struct BoardDac;

#[cfg(all(feature = "idf-controller-audio", not(test)))]
struct Shared(core::cell::UnsafeCell<MainOut>);
// SAFETY: only the C USB client task fills USB audio, and so routes MAIN.
#[cfg(all(feature = "idf-controller-audio", not(test)))]
unsafe impl Sync for Shared {}
#[cfg(all(feature = "idf-controller-audio", not(test)))]
static OUT: Shared = Shared(core::cell::UnsafeCell::new(MainOut::new()));

/// Routes one packet of MAIN on the board, as the settings choose. USB client task only.
#[cfg(all(feature = "idf-controller-audio", not(test)))]
pub(crate) fn route_board(main: &mut [PcmFrame], rate: u32) {
    let chosen = crate::deck_settings::current().main_output;
    // SAFETY: single caller task (see `Shared`); no reference escapes this call.
    unsafe { &mut *OUT.0.get() }.route_chosen(main, chosen, dac_suits(), rate, &mut BoardDac);
}

#[cfg(all(feature = "idf-controller-audio", not(test)))]
unsafe extern "C" {
    fn ruzina_main_dac_request(rate: u32);
    fn ruzina_main_dac_status() -> i32;
    fn ruzina_main_dac_write(samples: *const i16, frames: u32);
}

#[cfg(all(feature = "idf-controller-audio", not(test)))]
impl Dac for BoardDac {
    fn request(&mut self, rate: u32) {
        // SAFETY: scalar call; it only stores the rate for the DAC's task.
        unsafe { ruzina_main_dac_request(rate) }
    }

    fn status(&self) -> DacStatus {
        // SAFETY: scalar call; an atomic load.
        match unsafe { ruzina_main_dac_status() } {
            rate if rate > 0 => DacStatus::Running(rate as u32),
            0 => DacStatus::Idle,
            _ => DacStatus::Failed,
        }
    }

    fn write(&mut self, frames: &[PcmFrame]) {
        // Interleaved left, right; a packet is at most 49 frames (44.1 kHz rounds up).
        let mut samples = [0i16; 2 * 64];
        for chunk in frames.chunks(64) {
            for (index, frame) in chunk.iter().enumerate() {
                samples[2 * index] = frame.left;
                samples[2 * index + 1] = frame.right;
            }
            // SAFETY: `samples` holds `chunk.len()` interleaved frames for this call.
            unsafe { ruzina_main_dac_write(samples.as_ptr(), chunk.len() as u32) };
        }
    }
}

#[cfg(test)]
mod tests;

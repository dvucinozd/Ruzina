//! Where MAIN plays: the controller's MAIN channels or the external DAC (a PCM5102A on
//! I2S, `main/main_dac.c`), as the Settings page chooses (`MainOutput`).
//!
//! - **Clock:** the controller's stream still paces the mix. Each USB audio fill hands
//!   its MAIN frames to the DAC's DMA ring as well; the controller then gets silence on
//!   its MAIN channels and keeps the headphones. The FLX4 takes its rate from the
//!   deck's own USB frames and the I2S clock comes from the same crystal, so the two run
//!   at one rate; the C side counts frames it had no room for, and silence it sent for
//!   want of frames.
//! - **Change:** MAIN fades out over [`FADE_FRAMES`] on the output it leaves, the DAC
//!   starts or stops in silence, and MAIN fades in on the other. The headphones are not
//!   touched.
//! - **No DAC wired:** the PCM5102A cannot be asked whether it is there; with the
//!   external DAC chosen, MAIN streams to its pins either way. Only a DAC that the I2S
//!   driver could not start counts as failed: MAIN is then silent, not sent back to the
//!   controller, until the choice changes.
//! - **No controller:** nothing paces the mix, so the DAC plays silence, as the
//!   controller's own MAIN would.

use core::sync::atomic::{AtomicU32, Ordering};
use ruzina_audio_dsp::PcmFrame;
use ruzina_settings::MainOutput;

/// Ten milliseconds at 48 kHz: long enough not to click, short enough not to be heard as
/// a gap.
pub(crate) const FADE_FRAMES: u32 = 480;

/// The I2S DAC's driver.
pub(crate) trait Dac {
    /// Starts the stream at `rate` in silence, then lifts the hardware mute; false when
    /// the driver failed.
    fn start(&mut self, rate: u32) -> bool;
    /// Mutes, then stops the stream.
    fn stop(&mut self);
    /// Queues `frames` without waiting.
    fn write(&mut self, frames: &[PcmFrame]);
}

/// What MAIN plays on now, for the Settings page and the Web Remote.
#[cfg_attr(
    not(any(test, feature = "slint-ui", feature = "web-remote")),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MainState {
    Controller,
    ExternalDac,
    /// The external DAC is chosen but its driver failed to start: MAIN is silent.
    DacFailed,
}

static STATE: AtomicU32 = AtomicU32::new(0);

/// What MAIN plays on now.
#[cfg_attr(
    not(any(test, feature = "slint-ui", feature = "web-remote")),
    allow(dead_code)
)]
pub(crate) fn state() -> MainState {
    match STATE.load(Ordering::Acquire) {
        1 => MainState::ExternalDac,
        2 => MainState::DacFailed,
        _ => MainState::Controller,
    }
}

pub(crate) struct MainOut {
    active: MainOutput,
    /// How far in MAIN is faded, 0 (silent) to [`FADE_FRAMES`].
    gain: u32,
    /// The rate the DAC runs at; 0 while it is stopped.
    dac_rate: u32,
    failed: bool,
}

impl MainOut {
    pub(crate) const fn new() -> Self {
        Self {
            active: MainOutput::Controller,
            gain: FADE_FRAMES,
            dac_rate: 0,
            failed: false,
        }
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
        // A new stream rate (another controller): MAIN fades out and the DAC starts over
        // at the new rate.
        let restart =
            self.active == MainOutput::ExternalDac && !self.failed && self.dac_rate != rate;
        let target = if wanted == self.active && !restart {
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
            if !self.failed {
                dac.write(main);
            }
            main.fill(PcmFrame::default());
        }
        // Faded out: change over, so the next packet fades in on the other output.
        if self.gain == 0 && wanted == self.active && restart {
            dac.stop();
            self.start(rate, dac);
        } else if self.gain == 0 && wanted != self.active {
            if self.active == MainOutput::ExternalDac {
                if self.dac_rate != 0 {
                    dac.stop();
                }
                self.dac_rate = 0;
                self.failed = false;
            }
            self.active = wanted;
            if wanted == MainOutput::ExternalDac {
                self.start(rate, dac);
            }
        }
        STATE.store(
            match (self.active, self.failed) {
                (MainOutput::Controller, _) => 0,
                (MainOutput::ExternalDac, false) => 1,
                (MainOutput::ExternalDac, true) => 2,
            },
            Ordering::Release,
        );
    }

    fn start(&mut self, rate: u32, dac: &mut impl Dac) {
        self.failed = !dac.start(rate);
        self.dac_rate = if self.failed { 0 } else { rate };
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
    let wanted = crate::deck_settings::current().main_output;
    // SAFETY: single caller task (see `Shared`); no reference escapes this call.
    unsafe { &mut *OUT.0.get() }.route(main, wanted, rate, &mut BoardDac);
}

#[cfg(all(feature = "idf-controller-audio", not(test)))]
unsafe extern "C" {
    fn ruzina_main_dac_start(rate: u32) -> i32;
    fn ruzina_main_dac_stop();
    fn ruzina_main_dac_write(samples: *const i16, frames: u32);
}

#[cfg(all(feature = "idf-controller-audio", not(test)))]
impl Dac for BoardDac {
    fn start(&mut self, rate: u32) -> bool {
        // SAFETY: scalar call; the driver serializes itself.
        unsafe { ruzina_main_dac_start(rate) == 0 }
    }

    fn stop(&mut self) {
        // SAFETY: as above.
        unsafe { ruzina_main_dac_stop() }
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

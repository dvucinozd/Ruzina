use super::*;

extern crate std;
use std::vec::Vec;

/// The DAC's task, run by hand: a request takes effect at the next [`FakeDac::settle`].
#[derive(Default)]
struct FakeDac {
    fails: bool,
    requests: Vec<u32>,
    pending: Option<u32>,
    status: Option<DacStatus>,
    written: Vec<PcmFrame>,
}

impl FakeDac {
    fn settle(&mut self) {
        if let Some(rate) = self.pending.take() {
            self.status = Some(match rate {
                0 => DacStatus::Idle,
                _ if self.fails => DacStatus::Failed,
                rate => DacStatus::Running(rate),
            });
        }
    }
}

impl Dac for FakeDac {
    fn request(&mut self, rate: u32) {
        self.requests.push(rate);
        self.pending = Some(rate);
        self.status = Some(DacStatus::Idle);
    }

    fn status(&self) -> DacStatus {
        self.status.unwrap_or(DacStatus::Idle)
    }

    fn write(&mut self, frames: &[PcmFrame]) {
        assert!(matches!(self.status, Some(DacStatus::Running(_))));
        self.written.extend_from_slice(frames);
    }
}

/// `state()` is process-wide: one test at a time.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    crate::DECK_TESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const LOUD: PcmFrame = PcmFrame {
    left: 10_000,
    right: -10_000,
};

/// One 1 ms packet at `rate` through `out`, then the DAC's task has its turn; returns what
/// the controller gets.
fn packet(out: &mut MainOut, wanted: MainOutput, rate: u32, dac: &mut FakeDac) -> Vec<PcmFrame> {
    let mut main = std::vec![LOUD; (rate / 1_000) as usize];
    out.route(&mut main, wanted, rate, dac);
    dac.settle();
    main
}

fn silent(frames: &[PcmFrame]) -> bool {
    frames.iter().all(|frame| *frame == PcmFrame::default())
}

#[test]
fn main_stays_on_the_controller_by_default() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    for _ in 0..20 {
        assert!(
            packet(&mut out, MainOutput::Controller, 48_000, &mut dac)
                .iter()
                .all(|frame| *frame == LOUD)
        );
    }
    assert!(dac.requests.is_empty() && dac.written.is_empty());
}

#[test]
fn a_change_fades_out_switches_and_fades_in() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    let packets = FADE_FRAMES as usize / 48;
    // Ten packets fade MAIN out on the controller, to silence, and ask for the DAC.
    let mut controller = Vec::new();
    for _ in 0..packets {
        controller.extend(packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac));
    }
    assert!(
        controller
            .windows(2)
            .all(|pair| pair[1].left <= pair[0].left)
    );
    assert_eq!(controller.last().unwrap().left, 0);
    assert_eq!(dac.requests, [48_000]);
    assert!(dac.written.is_empty());
    // Once the DAC streams, MAIN fades in on it, and the controller's MAIN is silent.
    for _ in 0..packets + 2 {
        assert!(silent(&packet(
            &mut out,
            MainOutput::ExternalDac,
            48_000,
            &mut dac
        )));
    }
    assert_eq!(dac.written[0].left, 10_000 / FADE_FRAMES as i16);
    assert_eq!(*dac.written.last().unwrap(), LOUD);
    assert!(
        dac.written
            .windows(2)
            .all(|pair| pair[1].left >= pair[0].left)
    );
    assert_eq!(state(), MainState::ExternalDac);

    // And back: MAIN fades out on the DAC, the DAC is asked to stop, and the controller
    // fades in.
    let before = dac.written.len();
    for _ in 0..packets {
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    }
    assert_eq!(dac.written.len() - before, FADE_FRAMES as usize);
    assert_eq!(dac.written.last().unwrap().left, 0);
    assert_eq!(dac.requests, [48_000, 0]);
    let back = packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    assert_eq!(back[0].left, 10_000 / FADE_FRAMES as i16);
    assert_eq!(dac.written.len() - before, FADE_FRAMES as usize);
    assert_eq!(state(), MainState::Controller);
}

#[test]
fn a_dac_that_fails_to_start_leaves_main_silent() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac {
        fails: true,
        ..FakeDac::default()
    };
    for _ in 0..40 {
        packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac);
    }
    assert!(silent(&packet(
        &mut out,
        MainOutput::ExternalDac,
        48_000,
        &mut dac
    )));
    assert!(dac.written.is_empty());
    assert_eq!(dac.requests, [48_000], "no retry until the choice changes");
    assert_eq!(state(), MainState::DacFailed);
    // Choosing the controller again brings MAIN back there.
    for _ in 0..40 {
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    }
    assert!(
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac)
            .iter()
            .all(|frame| *frame == LOUD)
    );
    assert_eq!(dac.requests, [48_000, 0]);
}

#[test]
fn the_dac_follows_a_new_stream_rate_in_silence() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    for _ in 0..30 {
        packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac);
    }
    assert_eq!(*dac.written.last().unwrap(), LOUD);
    let mut main = Vec::new();
    for _ in 0..30 {
        main = packet(&mut out, MainOutput::ExternalDac, 44_100, &mut dac);
    }
    assert_eq!(dac.requests, [48_000, 44_100]);
    assert_eq!(*dac.written.last().unwrap(), LOUD);
    assert!(silent(&main));
}

#[test]
fn a_controller_the_dac_does_not_suit_keeps_main_and_the_dac_hears_nothing_of_it() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    for _ in 0..40 {
        packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac);
    }
    assert_eq!(state(), MainState::ExternalDac);
    let before = dac.written.len();
    // The S2 MK3 takes the FLX4's place, with the external DAC still chosen.
    let mut first = std::vec![LOUD; 48];
    out.route_chosen(&mut first, MainOutput::ExternalDac, false, 48_000, &mut dac);
    dac.settle();
    assert!(silent(&first));
    assert!(silent(&dac.written[before..]), "not even a fade");
    assert_eq!(dac.requests, [48_000, 0]);
    let written = dac.written.len();
    let mut last = Vec::new();
    for _ in 0..20 {
        last = std::vec![LOUD; 48];
        out.route_chosen(&mut last, MainOutput::ExternalDac, false, 48_000, &mut dac);
        dac.settle();
    }
    assert!(last.iter().all(|frame| *frame == LOUD));
    assert_eq!(dac.written.len(), written);
    assert_eq!(state(), MainState::Controller);
    // The FLX4 is back: MAIN goes to the DAC again, as chosen.
    for _ in 0..40 {
        let mut main = std::vec![LOUD; 48];
        out.route_chosen(&mut main, MainOutput::ExternalDac, true, 48_000, &mut dac);
        dac.settle();
    }
    assert_eq!(state(), MainState::ExternalDac);
}

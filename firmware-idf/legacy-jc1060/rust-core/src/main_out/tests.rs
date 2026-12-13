use super::*;

extern crate std;
use std::vec::Vec;

#[derive(Default)]
struct FakeDac {
    fails: bool,
    starts: Vec<u32>,
    stops: u32,
    written: Vec<PcmFrame>,
}

impl Dac for FakeDac {
    fn start(&mut self, rate: u32) -> bool {
        self.starts.push(rate);
        !self.fails
    }

    fn stop(&mut self) {
        self.stops += 1;
    }

    fn write(&mut self, frames: &[PcmFrame]) {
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

/// One 1 ms packet at 48 kHz through `out`; returns what the controller gets.
fn packet(out: &mut MainOut, wanted: MainOutput, rate: u32, dac: &mut FakeDac) -> Vec<PcmFrame> {
    let mut main = [LOUD; 48];
    out.route(&mut main, wanted, rate, dac);
    main.to_vec()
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
    assert!(dac.starts.is_empty() && dac.written.is_empty());
}

#[test]
fn a_change_fades_out_switches_and_fades_in() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    let packets = FADE_FRAMES as usize / 48;
    // Ten packets fade MAIN out on the controller, to silence, and start the DAC.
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
    assert_eq!(dac.starts, [48_000]);
    assert!(dac.written.is_empty());
    // Then MAIN fades in on the DAC, and the controller's MAIN is silent.
    for _ in 0..packets + 2 {
        assert!(
            packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac)
                .iter()
                .all(|frame| *frame == PcmFrame::default())
        );
    }
    assert_eq!(dac.written[0].left, 10_000 / FADE_FRAMES as i16);
    assert_eq!(*dac.written.last().unwrap(), LOUD);
    assert!(
        dac.written
            .windows(2)
            .all(|pair| pair[1].left >= pair[0].left)
    );
    assert_eq!(state(), MainState::ExternalDac);

    // And back: the DAC fades out, stops, and the controller fades in.
    let before = dac.written.len();
    for _ in 0..packets {
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    }
    assert_eq!(dac.written.len() - before, FADE_FRAMES as usize);
    assert_eq!(dac.written.last().unwrap().left, 0);
    assert_eq!(dac.stops, 1);
    let back = packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    assert_eq!(back[0].left, 10_000 / FADE_FRAMES as i16);
    assert_eq!(dac.written.len() - before, FADE_FRAMES as usize);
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
    assert!(
        packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac)
            .iter()
            .all(|frame| *frame == PcmFrame::default())
    );
    assert!(dac.written.is_empty());
    assert_eq!(dac.starts.len(), 1, "no retry until the choice changes");
    // Choosing the controller again brings MAIN back there.
    for _ in 0..40 {
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac);
    }
    assert!(
        packet(&mut out, MainOutput::Controller, 48_000, &mut dac)
            .iter()
            .all(|frame| *frame == LOUD)
    );
    assert_eq!(dac.stops, 0, "a DAC that never started is not stopped");
}

#[test]
fn the_dac_follows_a_new_stream_rate_in_silence() {
    let _serial = serial();
    let mut out = MainOut::new();
    let mut dac = FakeDac::default();
    for _ in 0..30 {
        packet(&mut out, MainOutput::ExternalDac, 48_000, &mut dac);
    }
    let mut main = [LOUD; 44];
    for _ in 0..30 {
        main = [LOUD; 44];
        out.route(&mut main, MainOutput::ExternalDac, 44_100, &mut dac);
    }
    assert_eq!(dac.starts, [48_000, 44_100]);
    assert_eq!(dac.stops, 1);
    assert_eq!(*dac.written.last().unwrap(), LOUD);
    assert!(main.iter().all(|frame| *frame == PcmFrame::default()));
}

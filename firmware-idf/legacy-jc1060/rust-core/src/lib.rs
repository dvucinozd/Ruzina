#![no_std]

#[cfg(all(feature = "producer-profile", feature = "uac-profile"))]
compile_error!("Producer profiling and render/IRQ profiling require separate images");

#[cfg(test)]
extern crate std;

/// Tests that drive the process-wide deck rings, commands and controller
/// session take this lock, so they never interleave.
#[cfg(all(test, feature = "controller-midi"))]
static DECK_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(feature = "media-load")]
extern crate alloc;

#[cfg(feature = "media-bridge")]
pub mod media_bridge;

#[cfg(feature = "idf-media-bridge")]
mod idf_media_bridge;

#[cfg(feature = "stick-volume")]
pub mod stick_volume;

#[cfg(feature = "media-load")]
pub mod media_load;

#[cfg(feature = "idf-media-load")]
mod idf_alloc;

#[cfg(all(feature = "idf-slint-ui", not(test)))]
mod slint_ui;

#[cfg(any(test, feature = "idf-slint-ui"))]
mod lane_column;

#[cfg(feature = "controller-midi")]
mod controller_midi;

#[cfg(feature = "controller-audio")]
mod controller_audio;

#[cfg(feature = "controller-audio")]
mod uac_profile;

#[cfg(feature = "deck-play")]
mod deck_play;

#[cfg(feature = "deck-play")]
mod media_signal;

#[cfg(feature = "deck-play")]
mod producer_schedule;

#[cfg(feature = "producer-profile")]
mod producer_profile;

#[cfg(feature = "deck-mix")]
mod deck_mix;

#[cfg(feature = "deck-engine")]
mod deck_keylock;

#[cfg(feature = "deck-engine")]
mod deck_engine;

#[cfg(feature = "deck-engine")]
mod deck_phase;

#[cfg(feature = "deck-engine")]
mod deck_transport;

#[cfg(feature = "deck-engine")]
mod deck_view;

#[cfg(feature = "deck-engine")]
mod deck_resources;

#[cfg(feature = "deck-engine")]
mod deck_settings;

// The external MAIN DAC is chosen on the Settings page: builds with the deck screen.
#[cfg(all(feature = "deck-engine", any(test, feature = "slint-ui")))]
mod main_out;

#[cfg(feature = "deck-engine")]
mod screen_idle;

#[cfg(feature = "deck-engine")]
mod library_view;

#[cfg(feature = "soak-autoplay")]
mod soak_autoplay;

#[cfg(all(feature = "idf-uac-profile", not(test)))]
mod render_bench;

#[cfg(feature = "web-remote")]
mod web_remote;

#[cfg(feature = "web-remote")]
mod deck_network;

#[cfg(feature = "web-remote")]
mod deck_ota;

#[cfg(any(all(feature = "idf-slint-ui", not(test)), feature = "web-remote"))]
mod reset_text;

// This probe reuses the existing HAL-independent product crate. The native
// firmware entry point, esp-hal and esp-rtos are deliberately not linked.
#[unsafe(no_mangle)]
pub extern "C" fn ruzina_legacy_pitch_centipercent(raw: u16) -> i16 {
    ruzina_deck::tempo_centipercent_from_raw(raw, 10)
}

#[cfg(not(test))]
unsafe extern "C" {
    fn abort() -> !;
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // No unwinding across C: IDF owns termination and reset policy.
    unsafe { abort() }
}

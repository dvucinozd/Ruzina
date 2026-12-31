//! Why the deck last restarted (`main/reset_note.c`), for the Settings page and the Web
//! Remote.

#[cfg(not(test))]
mod note {
    unsafe extern "C" {
        pub(super) fn ruzina_reset_text() -> *const core::ffi::c_char;
    }
}

/// Host tests: a start after the power came on.
#[cfg(test)]
mod note {
    pub(super) unsafe fn ruzina_reset_text() -> *const core::ffi::c_char {
        c"POWER ON".as_ptr()
    }
}

/// The whole text: the reason, how long the deck had run, and what its cores ran last.
pub(crate) fn full() -> &'static str {
    // SAFETY: a static, NUL-terminated ASCII buffer, written once before the screen and the
    // Web Remote start.
    let text = unsafe { core::ffi::CStr::from_ptr(note::ruzina_reset_text()) };
    text.to_str().unwrap_or("?")
}

/// The part that fits one line of the Settings page: the reason and how long the deck had
/// run. The Web Remote has the rest.
#[cfg_attr(not(feature = "idf-slint-ui"), allow(dead_code))]
pub(crate) fn short(text: &str) -> &str {
    text.split(", rst ").next().unwrap_or(text)
}

/// Whether the deck was switched on, reset by hand or restarted by its own firmware: any
/// other reason is worth a look.
#[cfg_attr(not(feature = "idf-slint-ui"), allow(dead_code))]
pub(crate) fn expected(text: &str) -> bool {
    ["POWER ON", "RESTART", "RESET PIN"]
        .iter()
        .any(|reason| text.starts_with(reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_page_leaves_out_the_cores() {
        assert_eq!(
            short("WATCHDOG after 796 s, no. 1, rst 07 07, c0 IDLE0 79600, c1 fill 79598"),
            "WATCHDOG after 796 s, no. 1"
        );
        assert_eq!(short(full()), "POWER ON");
    }

    #[test]
    fn watchdogs_and_power_dips_stand_out() {
        assert!(expected(full()));
        assert!(expected("RESTART into new firmware after 40 s, no. 2"));
        assert!(!expected("WATCHDOG after 796 s, no. 1"));
        assert!(!expected("POWER DIP (brownout)"));
        assert!(!expected("CRASH after 12 s, no. 1"));
    }
}

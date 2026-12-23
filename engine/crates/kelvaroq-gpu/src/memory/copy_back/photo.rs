// SPDX-License-Identifier: GPL-3.0-or-later
//! Phone capture is an ordinary readback item. Its render-target access
//! may be newer than the submitted layout inherited by the recording list.
//! See Clancy 8c114b8 (ka1qux/clancy-larp) for the cross-list case.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capture {
    Other,
    Phone,
    LinearPhone,
}

impl Capture {
    pub(crate) fn select(size: [u64; 2], format: u32, flags: u32, linear: bool) -> Self {
        // The square gallery thumbnail is a CPU crop of the same photo.
        // Match the source observed in this title, not arbitrary readbacks.
        if size != [960, 536] || format != 28 || flags & 3 != 1 {
            Self::Other
        } else if linear {
            Self::LinearPhone
        } else {
            Self::Phone
        }
    }

    pub(crate) fn enabled(self) -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        self != Self::Other
            && *ON.get_or_init(|| {
                std::env::var("KELVAROQ_PHONE_CAPTURE")
                    .ok()
                    .is_none_or(|v| v.trim() != "0" && !v.trim().eq_ignore_ascii_case("off"))
            })
    }

    pub(crate) fn drawn_here(self, last: Option<u32>, stated: bool) -> bool {
        const RENDER_TARGET: u32 = 0x4;
        self == Self::LinearPhone && last == Some(RENDER_TARGET) && !stated
    }
}

#[cfg(test)]
mod tests {
    use super::Capture::{self, *};
    #[test]
    fn only_the_camera_image_is_selected() {
        assert_eq!(LinearPhone, Capture::select([960, 536], 28, 1, true));
        assert_eq!(Phone, Capture::select([960, 536], 28, 1, false));
        for size in [[3840, 2160], [960, 540], [536, 536], [864, 536], [0, 0]] {
            assert_eq!(Other, Capture::select(size, 28, 1, true));
        }
        for (format, flags) in [(28, 0), (28, 2), (28, 3), (10, 1), (29, 1)] {
            assert_eq!(Other, Capture::select([960, 536], format, flags, true));
        }
    }
    #[test]
    fn require_local_draw_and_no_explicit_transition() {
        assert!(LinearPhone.drawn_here(Some(4), false));
        assert!(!LinearPhone.drawn_here(Some(4), true));
        assert!(!Phone.drawn_here(Some(4), false));
        assert!(!Other.drawn_here(Some(4), false));
        for use_class in [None, Some(0), Some(8), Some(0xe0), Some(0x400)] {
            assert!(!LinearPhone.drawn_here(use_class, false));
        }
    }
}

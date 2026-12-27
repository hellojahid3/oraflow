use gpui::{Hsla, Pixels, Window, WindowAppearance, px, rgb};

pub const GAP: Pixels = px(12.);
/**
 * Space at both sides of the window. Windows draws the title bar icon this far in.
 */
pub const EDGE: Pixels = px(8.);
pub const RADIUS: Pixels = px(4.);
pub const CONTROL: Pixels = px(32.);
pub const MONO: &str = "Consolas";

#[derive(Clone, Copy)]
pub struct Palette {
    pub back: Hsla,
    pub card: Hsla,
    pub field: Hsla,
    pub track: Hsla,
    pub ink: Hsla,
    pub mute: Hsla,
    pub line: Hsla,
    pub edge: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub soft: Hsla,
    pub bad: Hsla,
    pub on_bad: Hsla,
    pub bad_back: Hsla,
    pub warn_back: Hsla,
    pub good: Hsla,
    pub good_back: Hsla,
    pub output_back: Hsla,
    pub output_ink: Hsla,
}

impl Palette {
    /**
     * The colours that match the current Windows theme.
     */
    pub fn of(window: &Window) -> Self {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let pick = |light: u32, night: u32| rgb(if dark { night } else { light }).into();
        Self {
            back: pick(0xf1f2f0, 0x111413),
            card: pick(0xffffff, 0x1b1f1e),
            field: pick(0xffffff, 0x141817),
            track: pick(0xe7eae8, 0x272d2b),
            ink: pick(0x141918, 0xeef1f0),
            mute: pick(0x57625f, 0xa2adaa),
            line: pick(0xe0e4e2, 0x2d3432),
            edge: pick(0x87928f, 0x68736f),
            accent: pick(0x00707b, 0x4fd0da),
            on_accent: pick(0xffffff, 0x04282c),
            soft: pick(0xe2f3f4, 0x153539),
            bad: pick(0xb01c47, 0xff94ad),
            on_bad: pick(0xffffff, 0x38101b),
            bad_back: pick(0xfdebf0, 0x3b1a25),
            warn_back: pick(0xfdf2d8, 0x362b12),
            good: pick(0x17693a, 0x80d8a1),
            good_back: pick(0xe2f5e9, 0x14321f),
            output_back: pick(0x121817, 0x0a0d0c),
            output_ink: rgb(0xdbe5e2).into(),
        }
    }
}

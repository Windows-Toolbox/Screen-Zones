//! Where a zone lies on a screen – plain arithmetic, no Windows calls.
//!
//! A zone is not stored in pixels but as a description (an aspect ratio or a share of the width, and where it is
//! anchored), so it survives another resolution: 16:9 in the middle of 5120×1440 is 2560×1440 at x = 1280, on a
//! 3440×1440 screen it is the same size at x = 440.

use serde::{Deserialize, Serialize};

/// A rectangle in physical pixels (the program is DPI aware, so Windows' scaling does not count).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
}

/// The zones that come with the program. A new one is a line here, one in `ALL`, one in `rect` and its texts.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Zone {
    /// 16:9 at full height, on the left.
    Left,
    /// 16:9 at full height, in the middle – Rayman's 2560×1440 on 5120×1440.
    #[default]
    Center,
    /// 16:9 at full height, on the right.
    Right,
    /// 21:9 at full height, in the middle.
    Wide,
    LeftHalf,
    RightHalf,
    /// The whole screen (borderless fullscreen).
    Full,
    /// An aspect ratio and an anchor of the entry's own choice (`Custom`).
    Custom,
}

/// An entry's own zone: an aspect ratio as typed on the page ("32:9", "4:3", "1.85:1") and where it lies.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct Custom {
    pub ratio: String,
    pub at: Anchor,
}

impl Default for Custom {
    fn default() -> Self {
        Custom { ratio: "4:3".into(), at: Anchor::Middle }
    }
}

impl Custom {
    /// The typed ratio as width and height – `None` when it is not two positive numbers ("32:9", "32/9", "32x9").
    pub fn parse(&self) -> Option<(f64, f64)> {
        let t = self.ratio.trim().replace(',', ".");
        let (a, b) = t.split_once([':', '/', 'x', '×'])?;
        let (w, h) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
        (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 && w / h < 100.0 && h / w < 100.0).then_some((w, h))
    }
}

impl Zone {
    /// In the order of the page's buttons: the big ones first, then the 16:9 ones, 21:9 last.
    pub const ALL: [Zone; 8] = [Zone::Full, Zone::LeftHalf, Zone::RightHalf, Zone::Left, Zone::Center, Zone::Right, Zone::Wide, Zone::Custom];

    /// The name in settings and texts (`zone.left`).
    pub fn key(self) -> &'static str {
        match self {
            Zone::Left => "left",
            Zone::Center => "center",
            Zone::Right => "right",
            Zone::Wide => "wide",
            Zone::LeftHalf => "left_half",
            Zone::RightHalf => "right_half",
            Zone::Full => "full",
            Zone::Custom => "custom",
        }
    }

    /// Where the zone lies on a screen (`screen`: the monitor's rectangle; `custom`: the entry's own zone, used by
    /// `Zone::Custom` – a ratio that cannot be read counts as 16:9).
    pub fn rect(self, screen: Rect, custom: &Custom) -> Rect {
        match self {
            Zone::Left => aspect(screen, 16.0, 9.0, Anchor::Start),
            Zone::Center => aspect(screen, 16.0, 9.0, Anchor::Middle),
            Zone::Right => aspect(screen, 16.0, 9.0, Anchor::End),
            Zone::Wide => aspect(screen, 21.0, 9.0, Anchor::Middle),
            Zone::Custom => {
                let (w, h) = custom.parse().unwrap_or((16.0, 9.0));
                aspect(screen, w, h, custom.at)
            }
            Zone::LeftHalf => Rect::new(screen.x, screen.y, screen.w / 2, screen.h),
            Zone::RightHalf => Rect::new(screen.x + screen.w - screen.w / 2, screen.y, screen.w / 2, screen.h),
            Zone::Full => screen,
        }
    }
}

/// Where a zone narrower (or lower) than the screen lies: left, middle or right.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Start,
    #[default]
    Middle,
    End,
}

impl Anchor {
    pub const ALL: [Anchor; 3] = [Anchor::Start, Anchor::Middle, Anchor::End];

    pub fn key(self) -> &'static str {
        match self {
            Anchor::Start => "start",
            Anchor::Middle => "middle",
            Anchor::End => "end",
        }
    }
}

/// The largest rectangle of this aspect ratio that fits: full height on a wide screen; on a screen narrower than
/// the ratio, full width and centred vertically (16:9 on 1920×1200 is 1920×1080 at y = 60).
fn aspect(screen: Rect, wide: f64, high: f64, anchor: Anchor) -> Rect {
    let (sw, sh) = (screen.w as f64, screen.h as f64);
    // Rounded down, like whole-number arithmetic; the tiny tolerance keeps 16:9 of 1440 at exactly 2560.
    let (w, h) = if sh * wide / high <= sw + 1e-6 { ((sh * wide / high + 1e-6).floor(), sh) } else { (sw, (sw * high / wide + 1e-6).floor()) };
    let (w, h) = ((w as i32).min(screen.w).max(1), (h as i32).min(screen.h).max(1));
    let x = match anchor {
        Anchor::Start => screen.x,
        Anchor::Middle => screen.x + (screen.w - w) / 2,
        Anchor::End => screen.x + screen.w - w,
    };
    Rect::new(x, screen.y + (screen.h - h) / 2, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(z: Zone, s: Rect) -> Rect {
        z.rect(s, &Custom::default())
    }

    fn custom(ratio: &str, at: Anchor) -> Custom {
        Custom { ratio: ratio.into(), at }
    }

    #[test]
    fn an_ultrawide_screen() {
        let s = Rect::new(0, 0, 5120, 1440);
        assert_eq!(rect(Zone::Left, s), Rect::new(0, 0, 2560, 1440));
        assert_eq!(rect(Zone::Center, s), Rect::new(1280, 0, 2560, 1440));
        assert_eq!(rect(Zone::Right, s), Rect::new(2560, 0, 2560, 1440));
        assert_eq!(rect(Zone::Wide, s), Rect::new(880, 0, 3360, 1440));
        assert_eq!(rect(Zone::LeftHalf, s), Rect::new(0, 0, 2560, 1440));
        assert_eq!(rect(Zone::RightHalf, s), Rect::new(2560, 0, 2560, 1440));
        assert_eq!(rect(Zone::Full, s), s);
    }

    #[test]
    fn other_screens() {
        // 21:9 (3440×1440): 16:9 in the middle.
        assert_eq!(rect(Zone::Center, Rect::new(0, 0, 3440, 1440)), Rect::new(440, 0, 2560, 1440));
        // 16:9 itself: every 16:9 zone is the whole screen.
        let hd = Rect::new(0, 0, 1920, 1080);
        assert_eq!((rect(Zone::Left, hd), rect(Zone::Right, hd)), (hd, hd));
        // Narrower than the ratio: full width, centred vertically.
        assert_eq!(rect(Zone::Center, Rect::new(0, 0, 1920, 1200)), Rect::new(0, 60, 1920, 1080));
        assert_eq!(rect(Zone::Wide, hd), Rect::new(0, 129, 1920, 822));
        // A second monitor left of the first one, and an odd width: the halves still cover it.
        let second = Rect::new(-2561, 0, 2561, 1440);
        assert_eq!(rect(Zone::Right, second), Rect::new(-2560, 0, 2560, 1440));
        assert_eq!(rect(Zone::LeftHalf, second), Rect::new(-2561, 0, 1280, 1440));
        assert_eq!(rect(Zone::RightHalf, second), Rect::new(-1280, 0, 1280, 1440));
    }

    #[test]
    fn names() {
        for z in Zone::ALL {
            assert_eq!(serde_json::to_value(z).unwrap(), z.key());
        }
    }

    #[test]
    fn own_zones() {
        let s = Rect::new(0, 0, 5120, 1440);
        assert_eq!(Zone::Custom.rect(s, &custom("4:3", Anchor::Middle)), Rect::new(1600, 0, 1920, 1440));
        assert_eq!(Zone::Custom.rect(s, &custom(" 4 / 3 ", Anchor::Start)), Rect::new(0, 0, 1920, 1440));
        assert_eq!(Zone::Custom.rect(s, &custom("32x9", Anchor::End)), s);
        assert_eq!(Zone::Custom.rect(s, &custom("1,85:1", Anchor::Middle)), Rect::new(1228, 0, 2664, 1440));
        // Wider than the screen: full width, centred vertically.
        assert_eq!(Zone::Custom.rect(Rect::new(0, 0, 1920, 1080), &custom("32:9", Anchor::Middle)), Rect::new(0, 270, 1920, 540));
        // Not readable: 16:9.
        for bad in ["", "abc", "16", "0:9", "-4:3", "4:0", "1000:1"] {
            assert_eq!(custom(bad, Anchor::Middle).parse(), None, "{bad}");
            assert_eq!(Zone::Custom.rect(s, &custom(bad, Anchor::Middle)), Rect::new(1280, 0, 2560, 1440));
        }
    }
}

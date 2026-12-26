//! Patterns drawn by this program across the keyboard's strips.
//!
//! A pattern is a pure function of time, so it holds no state and never allocates.
use crate::protocol::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    /// Colours chosen strip by strip.
    Paint,
    Rainbow,
    Flow,
    Aurora,
    Ripples,
    Scanner,
    Embers,
    Twinkle,
    Breathing,
}

impl Pattern {
    pub const ALL: [Pattern; 9] = [
        Pattern::Aurora,
        Pattern::Flow,
        Pattern::Ripples,
        Pattern::Scanner,
        Pattern::Embers,
        Pattern::Twinkle,
        Pattern::Breathing,
        Pattern::Rainbow,
        Pattern::Paint,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Pattern::Paint => "Paint",
            Pattern::Rainbow => "Rainbow",
            Pattern::Flow => "Colour flow",
            Pattern::Aurora => "Aurora",
            Pattern::Ripples => "Ripples",
            Pattern::Scanner => "Scanner",
            Pattern::Embers => "Embers",
            Pattern::Twinkle => "Twinkle",
            Pattern::Breathing => "Breathing",
        }
    }

    pub fn animated(self) -> bool {
        self != Pattern::Paint
    }

    /// Whether the pattern uses the chosen colours rather than its own.
    pub fn uses_colors(self) -> bool {
        !matches!(self, Pattern::Paint | Pattern::Rainbow | Pattern::Embers)
    }

    /// Fills `out`, left to right, for time `t` in seconds. `paint` is used only by `Paint`.
    pub fn render(self, t: f64, colors: &[Rgb], paint: &[Rgb], out: &mut [Rgb]) {
        let count = out.len();
        for (i, lamp) in out.iter_mut().enumerate() {
            // Position from 0 at the left to 1 at the right.
            let x = i as f64 / (count.max(2) - 1) as f64;
            *lamp = match self {
                Pattern::Paint => paint.get(i).copied().unwrap_or_default(),
                Pattern::Rainbow => hue(x * 0.8 - t * 0.15),
                Pattern::Flow => sample(colors, x * 0.9 - t * 0.15),
                Pattern::Aurora => aurora(t, x, colors),
                Pattern::Ripples => ripples(t, i, count, colors),
                Pattern::Scanner => scanner(t, i, count, colors),
                Pattern::Embers => embers(t, i),
                Pattern::Twinkle => twinkle(t, i, colors),
                Pattern::Breathing => {
                    let breath = t / 4.0;
                    let level = (1.0 - (breath.fract() * std::f64::consts::TAU).cos()) / 2.0;
                    dim(pick(colors, breath as u64), level.powf(1.5))
                }
            };
        }
    }
}

fn aurora(t: f64, x: f64, colors: &[Rgb]) -> Rgb {
    let drift = (x * 4.0 + t * 0.5).sin() + (x * 7.0 - t * 0.35).sin();
    let curtain = (x * 9.0 + t * 0.9 + (t * 0.3).sin() * 2.0).sin();
    dim(
        sample(colors, drift * 0.2 + t * 0.03),
        0.35 + 0.65 * (curtain * 0.5 + 0.5).powi(2),
    )
}

fn ripples(t: f64, i: usize, count: usize, colors: &[Rgb]) -> Rgb {
    const EVERY: f64 = 1.1;
    const LIFE: f64 = 2.2;
    let newest = (t / EVERY) as u64;
    let mut sum = [0.0; 3];
    for drop in newest.saturating_sub(1)..=newest {
        let age = t - drop as f64 * EVERY;
        let center = noise(drop, 1) * count as f64;
        let edge = ((i as f64 + 0.5 - center).abs() - age * 9.0).abs();
        // Fades in quickly, because appearing at once would look like a flash.
        let fade = (age / 0.2).min(1.0) * (1.0 - age / LIFE).max(0.0);
        let level = (1.0 - edge / 2.5).max(0.0) * fade;
        for (s, c) in sum.iter_mut().zip(pick(colors, drop)) {
            *s += f64::from(c) * level;
        }
    }
    sum.map(|s| s as u8)
}

fn scanner(t: f64, i: usize, count: usize, colors: &[Rgb]) -> Rgb {
    // Slows down at both ends, so turning around looks natural.
    let along = (1.0 - (t * std::f64::consts::TAU / 3.2).cos()) / 2.0;
    let away = (i as f64 - along * count.saturating_sub(1) as f64).abs();
    dim(sample(colors, t * 0.1), (1.0 - away / 4.0).max(0.0).powi(2))
}

fn embers(t: f64, i: usize) -> Rgb {
    let glow = |rate: f64, salt: u64| {
        let time = t * rate;
        let step = time as u64;
        let f = time.fract();
        let f = f * f * (3.0 - 2.0 * f);
        let at = |s| noise(i as u64 * 977 + s, salt);
        at(step) * (1.0 - f) + at(step + 1) * f
    };
    let heat = glow(1.3, 2) * 0.65 + glow(3.1, 3) * 0.35;
    [
        (60.0 + 195.0 * heat) as u8,
        (110.0 * heat * heat) as u8,
        (12.0 * heat.powi(4)) as u8,
    ]
}

fn twinkle(t: f64, i: usize, colors: &[Rgb]) -> Rgb {
    let time = t / 2.6 + noise(i as u64, 4) * 8.0;
    let cycle = time as u64;
    let id = i as u64 * 7919 + cycle;
    // About half the strips sit out each cycle.
    if noise(id, 5) < 0.45 {
        return [0; 3];
    }
    let level = (time.fract() * std::f64::consts::PI).sin().powi(3);
    dim(pick(colors, (noise(id, 6) * 64.0) as u64), level)
}

fn dim(color: Rgb, level: f64) -> Rgb {
    color.map(|c| (f64::from(c) * level.clamp(0.0, 1.0)).round() as u8)
}

fn pick(colors: &[Rgb], n: u64) -> Rgb {
    match colors.len() {
        0 => [255; 3],
        len => colors[(n % len as u64) as usize],
    }
}

/// Blends smoothly around the list of colours; `at` repeats every 1.0.
pub fn sample(colors: &[Rgb], at: f64) -> Rgb {
    let at = at.rem_euclid(1.0) * colors.len() as f64;
    let (a, b) = (pick(colors, at as u64), pick(colors, at as u64 + 1));
    let f = at.fract();
    [0, 1, 2].map(|i| (f64::from(a[i]) * (1.0 - f) + f64::from(b[i]) * f).round() as u8)
}

fn hue(at: f64) -> Rgb {
    let channel = |offset: f64| {
        let d = ((at + offset).rem_euclid(1.0) * 6.0 - 3.0).abs() - 1.0;
        (d.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [channel(0.0), channel(2.0 / 3.0), channel(1.0 / 3.0)]
}

/// The same pseudo-random value from 0 to 1 for the same input (SplitMix64 mixing).
fn noise(n: u64, salt: u64) -> f64 {
    let mut z = (n ^ (salt << 48)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) as f64 / u64::MAX as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: [Rgb; 2] = [[255, 0, 0], [0, 0, 255]];

    fn frame(p: Pattern, t: f64) -> [Rgb; 24] {
        let mut out = [[0; 3]; 24];
        p.render(t, &COLORS, &[[1, 2, 3]; 24], &mut out);
        out
    }

    #[test]
    fn animated_patterns_move_and_light_up() {
        for p in Pattern::ALL {
            let frames: Vec<_> = (0..200).map(|n| frame(p, f64::from(n) * 0.1)).collect();
            let peak = frames.iter().flatten().flatten().max().unwrap();
            assert_eq!(frames.windows(2).any(|w| w[0] != w[1]), p.animated());
            assert!(!p.animated() || *peak > 200, "{p:?} peaks at {peak}");
        }
    }

    #[test]
    fn accepts_any_size_palette_and_time() {
        for p in Pattern::ALL {
            for len in [0, 1, 2, 24, 300] {
                for t in [0.0, 0.5, 1e9] {
                    p.render(t, &[], &[], &mut vec![[0; 3]; len]);
                }
            }
        }
    }

    #[test]
    fn motion_is_smooth() {
        // No strip may jump far within one frame, which would look like flicker.
        for p in Pattern::ALL {
            for n in 0..3000 {
                let t = f64::from(n) / 30.0;
                let (a, b) = (frame(p, t), frame(p, t + 1.0 / 30.0));
                let jump = a.iter().flatten().zip(b.iter().flatten());
                let jump = jump.map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(jump <= 200, "{p:?} jumps by {jump} at {t}");
            }
        }
    }

    #[test]
    fn colours_come_from_the_right_place() {
        assert_eq!(frame(Pattern::Paint, 5.0), [[1, 2, 3]; 24]);
        assert_eq!(sample(&COLORS, 0.0), COLORS[0]);
        assert_eq!(sample(&COLORS, 0.5), COLORS[1]);
        assert_eq!(sample(&COLORS, 0.25), [128, 0, 128]);
        assert_eq!(sample(&COLORS, -1.0), COLORS[0]);
        assert_eq!([hue(0.0), hue(1.0 / 3.0)], [[255, 0, 0], [0, 255, 0]]);
        // The scanner lights only a few strips at once.
        let lit = frame(Pattern::Scanner, 0.7);
        assert!(lit.iter().filter(|c| **c != [0; 3]).count() <= 9);
    }
}

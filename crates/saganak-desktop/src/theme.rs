//! The colour scheme: Material 3 roles built from one accent colour with HSL tones, as in 0.4.0.

#![allow(clippy::unreadable_literal)]

use saganak_domain::settings::ThemeMode;

/// The accents offered in the settings, in order.
pub const ACCENTS: [u32; 8] = [
    0x3D6BFF, 0x00A88F, 0x7C4DFF, 0xE5486B, 0xFF7A2F, 0x2E9E44, 0xD4A300, 0x00A3D9,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const WHITE: Self = Self(255, 255, 255);
    pub const BLACK: Self = Self(0, 0, 0);

    const fn of(hex: u32) -> Self {
        let [_, r, g, b] = hex.to_be_bytes();
        Self(r, g, b)
    }

    #[allow(clippy::many_single_char_names)]
    fn hsl(self) -> (f32, f32, f32) {
        let [r, g, b] = [self.0, self.1, self.2].map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let l = f32::midpoint(max, min);
        if (max - min).abs() < f32::EPSILON {
            return (0.0, 0.0, l);
        }
        let d = max - min;
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let h = if (max - r).abs() < f32::EPSILON {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() < f32::EPSILON {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h * 60.0, s, l)
    }

    #[allow(
        clippy::many_single_char_names,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn from_hsl(h: f32, s: f32, l: f32) -> Self {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let (r, g, b) = match h {
            h if h < 60.0 => (c, x, 0.0),
            h if h < 120.0 => (x, c, 0.0),
            h if h < 180.0 => (0.0, c, x),
            h if h < 240.0 => (0.0, x, c),
            h if h < 300.0 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
        Self(to(r), to(g), to(b))
    }
}

/// The colour roles the interface uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheme {
    pub dark: bool,
    pub primary: Rgb,
    pub on_primary: Rgb,
    pub primary_container: Rgb,
    pub on_primary_container: Rgb,
    pub secondary: Rgb,
    pub on_secondary: Rgb,
    pub secondary_container: Rgb,
    pub on_secondary_container: Rgb,
    pub tertiary: Rgb,
    pub on_tertiary: Rgb,
    pub tertiary_container: Rgb,
    pub on_tertiary_container: Rgb,
    pub error: Rgb,
    pub on_error: Rgb,
    pub error_container: Rgb,
    pub on_error_container: Rgb,
    pub background: Rgb,
    pub on_background: Rgb,
    pub surface: Rgb,
    pub on_surface: Rgb,
    pub surface_variant: Rgb,
    pub on_surface_variant: Rgb,
    pub surface_container_lowest: Rgb,
    pub surface_container_low: Rgb,
    pub surface_container: Rgb,
    pub surface_container_high: Rgb,
    pub surface_container_highest: Rgb,
    pub outline: Rgb,
    pub outline_variant: Rgb,
    pub inverse_surface: Rgb,
    pub inverse_on_surface: Rgb,
    pub inverse_primary: Rgb,
}

pub const fn is_dark(mode: ThemeMode, system_dark: bool) -> bool {
    match mode {
        ThemeMode::System => system_dark,
        ThemeMode::Light => false,
        ThemeMode::Dark | ThemeMode::Amoled => true,
    }
}

pub fn accent(index: u32) -> u32 {
    ACCENTS[usize::try_from(index).unwrap_or(0).min(ACCENTS.len() - 1)]
}

/// The scheme for a theme mode and accent; `system_dark` is what the system asks for.
pub fn scheme(mode: ThemeMode, accent_index: u32, system_dark: bool) -> Scheme {
    let s = seed_scheme(Rgb::of(accent(accent_index)), is_dark(mode, system_dark));
    if mode == ThemeMode::Amoled { amoled(s) } else { s }
}

fn amoled(s: Scheme) -> Scheme {
    Scheme {
        background: Rgb::BLACK,
        surface: Rgb::BLACK,
        surface_container_lowest: Rgb::BLACK,
        surface_container_low: Rgb::of(0x0A0A0A),
        surface_container: Rgb::of(0x101010),
        surface_container_high: Rgb::of(0x161616),
        surface_container_highest: Rgb::of(0x1C1C1C),
        surface_variant: Rgb::of(0x1C1C1C),
        ..s
    }
}

#[allow(clippy::too_many_lines)]
fn luminance(c: Rgb) -> f64 {
    let channel = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
}

/// The WCAG contrast ratio between two colours.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Darkens a tone from `lightness` until text in `text` reads on it at WCAG AA; bright hues such as teal and yellow
/// need a darker tone than their HSL lightness suggests.
fn readable_under(text: Rgb, lightness: f32, tone: impl Fn(f32) -> Rgb) -> Rgb {
    let mut l = lightness;
    while l > 0.05 && contrast(text, tone(l)) < 4.6 {
        l -= 0.01;
    }
    tone(l)
}

pub fn seed_scheme(seed: Rgb, dark: bool) -> Scheme {
    let (h, s, _) = seed.hsl();
    let t = |l: f32, sat: f32, hue: f32| Rgb::from_hsl(hue, sat.clamp(0.0, 1.0), l);
    let (sec, ter) = ((h + 25.0) % 360.0, (h + 70.0) % 360.0);
    let (ss, ts, ns, nvs) = (s * 0.45, s * 0.6, s * 0.10, s * 0.18);
    if dark {
        Scheme {
            dark,
            primary: t(0.78, s, h),
            on_primary: t(0.18, s, h),
            primary_container: readable_under(t(0.90, s, h), 0.28, |l| t(l, s, h)),
            on_primary_container: t(0.90, s, h),
            secondary: t(0.78, ss, sec),
            on_secondary: t(0.18, ss, sec),
            secondary_container: t(0.28, ss, sec),
            on_secondary_container: t(0.90, ss, sec),
            tertiary: t(0.78, ts, ter),
            on_tertiary: t(0.18, ts, ter),
            tertiary_container: t(0.28, ts, ter),
            on_tertiary_container: t(0.90, ts, ter),
            error: Rgb::of(0xF2B8B5),
            on_error: Rgb::of(0x601410),
            error_container: Rgb::of(0x8C1D18),
            on_error_container: Rgb::of(0xF9DEDC),
            background: t(0.07, ns, h),
            on_background: t(0.90, ns, h),
            surface: t(0.07, ns, h),
            on_surface: t(0.90, ns, h),
            surface_variant: t(0.22, nvs, h),
            on_surface_variant: t(0.80, nvs, h),
            surface_container_lowest: t(0.04, ns, h),
            surface_container_low: t(0.09, ns, h),
            surface_container: t(0.11, ns, h),
            surface_container_high: t(0.14, ns, h),
            surface_container_highest: t(0.17, ns, h),
            outline: t(0.58, nvs, h),
            outline_variant: t(0.28, nvs, h),
            inverse_surface: t(0.90, ns, h),
            inverse_on_surface: t(0.15, ns, h),
            inverse_primary: t(0.42, s, h),
        }
    } else {
        Scheme {
            dark,
            primary: readable_under(Rgb::WHITE, 0.42, |l| t(l, s, h)),
            on_primary: Rgb::WHITE,
            primary_container: t(0.90, s, h),
            on_primary_container: t(0.12, s, h),
            secondary: readable_under(Rgb::WHITE, 0.40, |l| t(l, ss, sec)),
            on_secondary: Rgb::WHITE,
            secondary_container: t(0.90, ss, sec),
            on_secondary_container: t(0.12, ss, sec),
            tertiary: readable_under(Rgb::WHITE, 0.40, |l| t(l, ts, ter)),
            on_tertiary: Rgb::WHITE,
            tertiary_container: t(0.90, ts, ter),
            on_tertiary_container: t(0.12, ts, ter),
            error: Rgb::of(0xB3261E),
            on_error: Rgb::WHITE,
            error_container: Rgb::of(0xF9DEDC),
            on_error_container: Rgb::of(0x410E0B),
            background: t(0.985, ns, h),
            on_background: t(0.10, ns, h),
            surface: t(0.985, ns, h),
            on_surface: t(0.10, ns, h),
            surface_variant: t(0.90, nvs, h),
            on_surface_variant: t(0.30, nvs, h),
            surface_container_lowest: Rgb::WHITE,
            surface_container_low: t(0.965, ns, h),
            surface_container: t(0.945, ns, h),
            surface_container_high: t(0.925, ns, h),
            surface_container_highest: t(0.905, ns, h),
            outline: t(0.50, nvs, h),
            outline_variant: t(0.80, nvs, h),
            inverse_surface: t(0.20, ns, h),
            inverse_on_surface: t(0.95, ns, h),
            inverse_primary: t(0.80, s, h),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trips() {
        for hex in ACCENTS {
            let c = Rgb::of(hex);
            let (h, s, l) = c.hsl();
            let back = Rgb::from_hsl(h, s, l);
            assert!(
                (i16::from(back.0) - i16::from(c.0)).abs() <= 1 && (i16::from(back.2) - i16::from(c.2)).abs() <= 1,
                "{c:?} → {back:?}"
            );
        }
    }

    #[test]
    fn text_meets_wcag_aa_in_every_theme_and_accent() {
        let modes = [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Amoled];
        let mut low = Vec::new();
        for mode in modes {
            for accent in 0..u32::try_from(ACCENTS.len()).unwrap_or(0) {
                let s = scheme(mode, accent, false);
                let pairs = [
                    ("on_surface", s.on_surface, s.surface),
                    ("on_surface/container", s.on_surface, s.surface_container),
                    ("on_surface/highest", s.on_surface, s.surface_container_highest),
                    ("on_surface_variant", s.on_surface_variant, s.surface),
                    (
                        "on_surface_variant/container",
                        s.on_surface_variant,
                        s.surface_container,
                    ),
                    ("on_background", s.on_background, s.background),
                    ("on_primary", s.on_primary, s.primary),
                    ("on_primary_container", s.on_primary_container, s.primary_container),
                    (
                        "on_secondary_container",
                        s.on_secondary_container,
                        s.secondary_container,
                    ),
                    ("on_tertiary_container", s.on_tertiary_container, s.tertiary_container),
                    ("on_error_container", s.on_error_container, s.error_container),
                    ("inverse_on_surface", s.inverse_on_surface, s.inverse_surface),
                ];
                for (name, fg, bg) in pairs {
                    let ratio = contrast(fg, bg);
                    if ratio < 4.5 {
                        low.push(format!(
                            "{mode:?} accent {accent}: {name} is {ratio:.2}:1 ({fg:?} on {bg:?})"
                        ));
                    }
                }
            }
        }
        assert!(low.is_empty(), "{}", low.join("\n"));
    }

    #[test]
    fn modes_pick_light_dark_and_black() {
        assert!(!scheme(ThemeMode::Light, 0, true).dark);
        assert!(scheme(ThemeMode::System, 0, true).dark);
        assert_eq!(scheme(ThemeMode::Amoled, 0, false).surface, Rgb::BLACK);
        assert_eq!(scheme(ThemeMode::Light, 0, false).surface_container_lowest, Rgb::WHITE);
        let blue = scheme(ThemeMode::Light, 0, false).primary;
        assert!(blue.2 > blue.0, "the default accent is blue: {blue:?}");
        assert_eq!(accent(99), ACCENTS[7]);
    }
}

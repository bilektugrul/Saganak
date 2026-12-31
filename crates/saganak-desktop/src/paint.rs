//! Puts a colour scheme on a window. The setup program is painted by it too.

use slint::Color;

use crate::Theme;
use crate::theme::{Rgb, Scheme};

fn color(c: Rgb) -> Color {
    Color::from_rgb_u8(c.0, c.1, c.2)
}

/// The colour of a title bar, as Windows writes it.
pub fn caption(scheme: &Scheme) -> u32 {
    let c = scheme.surface;
    u32::from(c.2) << 16 | u32::from(c.1) << 8 | u32::from(c.0)
}

pub fn colors(t: &Theme<'_>, scheme: &Scheme) {
    t.set_dark(scheme.dark);
    t.set_primary(color(scheme.primary));
    t.set_on_primary(color(scheme.on_primary));
    t.set_primary_container(color(scheme.primary_container));
    t.set_on_primary_container(color(scheme.on_primary_container));
    t.set_secondary(color(scheme.secondary));
    t.set_on_secondary(color(scheme.on_secondary));
    t.set_secondary_container(color(scheme.secondary_container));
    t.set_on_secondary_container(color(scheme.on_secondary_container));
    t.set_tertiary(color(scheme.tertiary));
    t.set_on_tertiary(color(scheme.on_tertiary));
    t.set_tertiary_container(color(scheme.tertiary_container));
    t.set_on_tertiary_container(color(scheme.on_tertiary_container));
    t.set_error(color(scheme.error));
    t.set_on_error(color(scheme.on_error));
    t.set_error_container(color(scheme.error_container));
    t.set_on_error_container(color(scheme.on_error_container));
    t.set_background(color(scheme.background));
    t.set_on_background(color(scheme.on_background));
    t.set_surface(color(scheme.surface));
    t.set_on_surface(color(scheme.on_surface));
    t.set_surface_variant(color(scheme.surface_variant));
    t.set_on_surface_variant(color(scheme.on_surface_variant));
    t.set_surface_container_lowest(color(scheme.surface_container_lowest));
    t.set_surface_container_low(color(scheme.surface_container_low));
    t.set_surface_container(color(scheme.surface_container));
    t.set_surface_container_high(color(scheme.surface_container_high));
    t.set_surface_container_highest(color(scheme.surface_container_highest));
    t.set_outline(color(scheme.outline));
    t.set_outline_variant(color(scheme.outline_variant));
    t.set_inverse_surface(color(scheme.inverse_surface));
    t.set_inverse_on_surface(color(scheme.inverse_on_surface));
    t.set_inverse_primary(color(scheme.inverse_primary));
}

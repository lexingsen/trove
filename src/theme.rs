//! Theme layer: a small set of accent presets applied to the component theme.
//!
//! Ophel ships 24 presets in the extension. The desktop edition keeps the same
//! idea — one theme source, colors only through semantic tokens — with a
//! curated set of accents on top of the component light/dark themes.

use gpui_kit::component::{Theme, ThemeMode, ThemeToken};
use gpui_kit::{App, Hsla, WindowAppearance, linear_color_stop, linear_gradient, px, rgb, white};

pub struct Accent {
    #[allow(dead_code)]
    pub name: &'static str,
    pub primary: u32,
    pub hover: u32,
    pub active: u32,
}

pub const ACCENTS: [Accent; 12] = [
    Accent {
        name: "Ophel 蓝",
        primary: 0x4285f4,
        hover: 0x3b78dd,
        active: 0x336cc9,
    },
    Accent {
        name: "翡翠",
        primary: 0x10b981,
        hover: 0x0ea371,
        active: 0x0b8f63,
    },
    Accent {
        name: "紫罗兰",
        primary: 0x8b5cf6,
        hover: 0x7c4ee4,
        active: 0x6d40ce,
    },
    Accent {
        name: "琥珀",
        primary: 0xf59e0b,
        hover: 0xd98b07,
        active: 0xc07a05,
    },
    Accent {
        name: "玫红",
        primary: 0xf43f5e,
        hover: 0xdc3552,
        active: 0xc22c46,
    },
    Accent {
        name: "青碧",
        primary: 0x06b6d4,
        hover: 0x05a2bc,
        active: 0x048ca3,
    },
    Accent {
        name: "天蓝",
        primary: 0x0ea5e9,
        hover: 0x0c92ce,
        active: 0x0a7fb3,
    },
    Accent {
        name: "靛蓝",
        primary: 0x6366f1,
        hover: 0x575ad6,
        active: 0x4b4ebb,
    },
    Accent {
        name: "橙色",
        primary: 0xf97316,
        hover: 0xdd6511,
        active: 0xc1580c,
    },
    Accent {
        name: "青柠",
        primary: 0x84cc16,
        hover: 0x75b512,
        active: 0x669e0d,
    },
    Accent {
        name: "粉色",
        primary: 0xec4899,
        hover: 0xd23f87,
        active: 0xb73574,
    },
    Accent {
        name: "石板",
        primary: 0x64748b,
        hover: 0x58677c,
        active: 0x4c5a6d,
    },
];

pub fn accent(index: usize) -> &'static Accent {
    &ACCENTS[index.min(ACCENTS.len() - 1)]
}

pub fn accent_color(index: usize) -> Hsla {
    rgb(accent(index).primary).into()
}

/// Maps the window's OS appearance to the app's dark flag. Both vibrant
/// variants belong to the same brightness family as their plain counterpart.
pub fn dark_for_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// Surface palettes, layered under the accent choice. Index 0 matches the
/// original Ophel canvas/card treatment.
pub const SURFACES: [&str; 4] = ["默认", "暖纸", "冷灰", "高对比"];

type SurfacePalette = (Hsla, Hsla, Hsla, Hsla, Hsla);

fn surface_palette(dark: bool, index: usize) -> SurfacePalette {
    let hsl = gpui_kit::hsla;
    match index.min(SURFACES.len() - 1) {
        // Warm paper: beige canvas, warm white cards.
        1 => {
            if dark {
                (
                    hsl(28. / 360., 0.18, 0.090, 1.),
                    hsl(28. / 360., 0.14, 0.140, 1.),
                    hsl(28. / 360., 0.15, 0.110, 1.),
                    hsl(28. / 360., 0.13, 0.170, 1.),
                    hsl(28. / 360., 0.12, 0.240, 1.),
                )
            } else {
                (
                    hsl(35. / 360., 0.25, 0.920, 1.),
                    hsl(38. / 360., 0.40, 0.988, 1.),
                    hsl(36. / 360., 0.28, 0.960, 1.),
                    hsl(40. / 360., 0.45, 0.995, 1.),
                    hsl(35. / 360., 0.18, 0.880, 1.),
                )
            }
        }
        // Cool gray: neutral, slightly blue.
        2 => {
            if dark {
                (
                    hsl(215. / 360., 0.12, 0.070, 1.),
                    hsl(215. / 360., 0.10, 0.120, 1.),
                    hsl(215. / 360., 0.10, 0.090, 1.),
                    hsl(215. / 360., 0.09, 0.150, 1.),
                    hsl(215. / 360., 0.08, 0.220, 1.),
                )
            } else {
                (
                    hsl(210. / 360., 0.10, 0.920, 1.),
                    hsl(210. / 360., 0.12, 0.990, 1.),
                    hsl(210. / 360., 0.12, 0.970, 1.),
                    hsl(210. / 360., 0.10, 1.000, 1.),
                    hsl(210. / 360., 0.10, 0.880, 1.),
                )
            }
        }
        // High contrast: deeper rules, brighter cards.
        3 => {
            if dark {
                (
                    hsl(0., 0., 0.030, 1.),
                    hsl(0., 0., 0.085, 1.),
                    hsl(0., 0., 0.055, 1.),
                    hsl(0., 0., 0.120, 1.),
                    hsl(0., 0., 0.280, 1.),
                )
            } else {
                (
                    hsl(220. / 360., 0.15, 0.880, 1.),
                    white(),
                    hsl(220. / 360., 0.15, 0.945, 1.),
                    white(),
                    hsl(220. / 360., 0.18, 0.760, 1.),
                )
            }
        }
        // Default: the original three-surface treatment.
        _ => {
            if dark {
                (
                    hsl(222. / 360., 0.25, 0.070, 1.),
                    hsl(222. / 360., 0.18, 0.125, 1.),
                    hsl(222. / 360., 0.20, 0.095, 1.),
                    hsl(222. / 360., 0.17, 0.150, 1.),
                    hsl(222. / 360., 0.15, 0.205, 1.),
                )
            } else {
                (
                    hsl(220. / 360., 0.20, 0.930, 1.),
                    hsl(220. / 360., 0.40, 0.990, 1.),
                    hsl(220. / 360., 0.30, 0.975, 1.),
                    white(),
                    hsl(220. / 360., 0.22, 0.895, 1.),
                )
            }
        }
    }
}

pub fn apply(cx: &mut App, dark: bool, accent_index: usize, surface_index: usize) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, None, cx);

    let preset = accent(accent_index);
    let (canvas, card, sidebar, popover, border) = surface_palette(dark, surface_index);
    let primary = hex(preset.primary);

    Theme::update(cx, |theme| {
        theme.background = card;
        theme.sidebar = sidebar;
        theme.popover = popover;
        theme.muted = canvas;
        theme.border = border;
        theme.sidebar_border = border;
        theme.primary = primary;
        theme.primary_hover = hex(preset.hover);
        theme.primary_active = hex(preset.active);
        theme.primary_foreground = white();
        theme.ring = primary;
        theme.caret = primary;
        theme.link = primary;
        theme.link_hover = hex(preset.hover);
        theme.link_active = hex(preset.active);
        theme.button_primary = primary;
        theme.button_primary_hover = hex(preset.hover);
        theme.button_primary_active = hex(preset.active);
        theme.button_primary_foreground = white();
        theme.sidebar_primary = primary;
        theme.sidebar_primary_foreground = white();
        theme.selection = primary.opacity(0.24);
        theme.sidebar_accent = primary.opacity(0.12);

        // Liquid-glass controls: every component Button paints a translucent
        // gradient fill with a bright hairline instead of a flat slab. The
        // gradient runs top → bottom so the top edge reads as a highlight.
        let hsl = gpui_kit::hsla;
        let glass_top = if dark {
            white().opacity(0.15)
        } else {
            white().opacity(0.95)
        };
        let glass_bottom = if dark {
            white().opacity(0.04)
        } else {
            white().opacity(0.60)
        };
        let hover_top = if dark {
            white().opacity(0.22)
        } else {
            white().opacity(1.0)
        };
        let hover_bottom = if dark {
            white().opacity(0.09)
        } else {
            white().opacity(0.76)
        };
        let active_top = if dark {
            white().opacity(0.10)
        } else {
            white().opacity(0.88)
        };
        let active_bottom = if dark {
            white().opacity(0.02)
        } else {
            white().opacity(0.55)
        };
        let grad = |from: Hsla, to: Hsla| {
            linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
        };
        let default_fg = theme.button_foreground;
        theme.tokens.button = ThemeToken::new(default_fg, grad(glass_top, glass_bottom));
        theme.tokens.button_hover = ThemeToken::new(default_fg, grad(hover_top, hover_bottom));
        theme.tokens.button_active = ThemeToken::new(default_fg, grad(active_top, active_bottom));

        let primary_token =
            |a: f32, b: f32| ThemeToken::new(white(), grad(primary.opacity(a), primary.opacity(b)));
        theme.tokens.button_primary = primary_token(0.98, 0.72);
        theme.tokens.button_primary_hover = primary_token(1.0, 0.80);
        theme.tokens.button_primary_active = primary_token(0.90, 0.64);

        let danger = theme.danger;
        let danger_token =
            |a: f32, b: f32| ThemeToken::new(white(), grad(danger.opacity(a), danger.opacity(b)));
        theme.tokens.button_danger = danger_token(0.94, 0.70);
        theme.tokens.button_danger_hover = danger_token(0.98, 0.78);
        theme.tokens.button_danger_active = danger_token(0.86, 0.62);

        let success = theme.success;
        let success_token =
            |a: f32, b: f32| ThemeToken::new(white(), grad(success.opacity(a), success.opacity(b)));
        theme.tokens.button_success = success_token(0.94, 0.70);
        theme.tokens.button_success_hover = success_token(0.98, 0.78);
        theme.tokens.button_success_active = success_token(0.86, 0.62);

        let warning = theme.warning;
        let warning_token =
            |a: f32, b: f32| ThemeToken::new(white(), grad(warning.opacity(a), warning.opacity(b)));
        theme.tokens.button_warning = warning_token(0.94, 0.70);
        theme.tokens.button_warning_hover = warning_token(0.98, 0.78);
        theme.tokens.button_warning_active = warning_token(0.86, 0.62);

        let info = theme.info;
        let info_token =
            |a: f32, b: f32| ThemeToken::new(white(), grad(info.opacity(a), info.opacity(b)));
        theme.tokens.button_info = info_token(0.94, 0.70);
        theme.tokens.button_info_hover = info_token(0.98, 0.78);
        theme.tokens.button_info_active = info_token(0.86, 0.62);

        // A bright hairline is what makes the translucent fill read as glass.
        theme.input = if dark {
            white().opacity(0.20)
        } else {
            hsl(220. / 360., 0.20, 0.72, 0.42)
        };
        theme.radius = px(10.);
        theme.shadow = true;
    });
}

/// Used by the swatch row so the preview does not depend on the active mode.
pub fn swatch_color(index: usize) -> Hsla {
    accent_color(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::WindowAppearance;

    #[test]
    fn window_appearance_maps_to_dark_flag() {
        assert!(!dark_for_appearance(WindowAppearance::Light));
        assert!(!dark_for_appearance(WindowAppearance::VibrantLight));
        assert!(dark_for_appearance(WindowAppearance::Dark));
        assert!(dark_for_appearance(WindowAppearance::VibrantDark));
    }

    #[test]
    fn surface_palettes_are_distinct_and_clamped() {
        let default = surface_palette(false, 0);
        let paper = surface_palette(false, 1);
        assert_ne!(default.0, paper.0);
        assert_ne!(default.1, paper.1);
        // Out-of-range indices fall back to the high-contrast preset rather
        // than panicking on an old or hand-edited settings file.
        assert_eq!(
            surface_palette(false, 99).0,
            surface_palette(false, theme_surface_count()).0
        );
    }

    fn theme_surface_count() -> usize {
        SURFACES.len() - 1
    }
}

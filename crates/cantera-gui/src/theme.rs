//! The brand look: palettes from the logo, egui style, fonts. Applied once at
//! startup and again only when the mode changes.

use cantera_world::IssueKind;
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Comfortable,
}

impl Density {
    pub const ALL: [Density; 3] = [Density::Compact, Density::Normal, Density::Comfortable];

    pub fn spacing_multiplier(self) -> f32 {
        match self {
            Density::Compact => 0.82,
            Density::Normal => 1.0,
            Density::Comfortable => 1.20,
        }
    }
}

pub const SCALE_MIN: f32 = 0.80;
pub const SCALE_MAX: f32 = 1.50;
pub const SCALE_STEP: f32 = 0.10;

pub fn clamp_scale(scale: f32) -> f32 {
    if !scale.is_finite() {
        return 1.0;
    }
    scale.clamp(SCALE_MIN, SCALE_MAX)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccentPreset {
    #[default]
    Terracotta,
    Emerald,
    Amber,
    Cobalt,
    Coral,
}

impl AccentPreset {
    pub const ALL: [AccentPreset; 5] = [
        AccentPreset::Terracotta,
        AccentPreset::Emerald,
        AccentPreset::Amber,
        AccentPreset::Cobalt,
        AccentPreset::Coral,
    ];

    pub fn colors(self) -> (Color32, Color32, Color32) {
        match self {
            AccentPreset::Terracotta => (hex(0xd97742), hex(0xe8895a), hex(0x16130f)),
            AccentPreset::Emerald => (hex(0x3eb489), hex(0x4ec99c), hex(0x0f1a15)),
            AccentPreset::Amber => (hex(0xe0a12b), hex(0xf0b23c), hex(0x16130f)),
            AccentPreset::Cobalt => (hex(0x5a9cf8), hex(0x74adfa), hex(0x0b1526)),
            AccentPreset::Coral => (hex(0xe86452), hex(0xf27968), hex(0x16130f)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppearanceConfig {
    pub mode: ThemePreset,
    pub accent: AccentPreset,
    pub ui_scale: f32,
    pub density: Density,
    pub card_opacity: f32,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            mode: ThemePreset::default(),
            accent: AccentPreset::default(),
            ui_scale: 1.0,
            density: Density::default(),
            card_opacity: 0.93,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePreset {
    #[default]
    #[serde(alias = "Dark")]
    WarmDark,
    #[serde(alias = "Light")]
    CreamLight,
    CoolSlate,
    OledBlack,
    SandLight,
}

pub type ThemeMode = ThemePreset;

impl ThemePreset {
    pub const ALL: [ThemePreset; 5] = [
        ThemePreset::WarmDark,
        ThemePreset::CreamLight,
        ThemePreset::CoolSlate,
        ThemePreset::OledBlack,
        ThemePreset::SandLight,
    ];
    #[allow(non_upper_case_globals)]
    pub const Dark: Self = Self::WarmDark;
    #[allow(non_upper_case_globals)]
    pub const Light: Self = Self::CreamLight;

    pub fn is_light(self) -> bool {
        matches!(self, ThemePreset::CreamLight | ThemePreset::SandLight)
    }

    pub fn palette(self) -> Palette {
        self.palette_with(AccentPreset::default(), 0.93)
    }

    pub fn palette_with(self, accent: AccentPreset, card_opacity: f32) -> Palette {
        Palette::from_presets(self, accent, card_opacity)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Level 0: sunken wells, inputs, status bar.
    pub bg_sunken: Color32,
    /// Level 1: docked side/bottom panels.
    pub panel_base: Color32,
    /// Level 2: floating cards, popovers, dialogs.
    pub card_elevated: Color32,
    /// Level 3: 16% tinted accent surface for chips and selected rows.
    pub accent_soft: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub widget: Color32,
    pub widget_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_weak: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    /// Text on an `accent` fill.
    pub accent_text: Color32,
    pub viewport_top: Color32,
    pub viewport_bottom: Color32,
    pub hover_outline: Color32,
    pub selection: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub is_light: bool,
    pub card_opacity: f32,
}

/// Color of a check issue's mark, as `highlight_issues` in AGENTS.md: red for
/// structure and physics, cyan for loose fluid, amber for the rest.
pub fn issue_color(kind: IssueKind, pal: &Palette) -> Color32 {
    match kind {
        IssueKind::LooseFluid => Color32::from_rgb(0x3f, 0xb8, 0xc4),
        IssueKind::Floating | IssueKind::TooNew | IssueKind::BlockedAccess => pal.warning,
        _ => pal.danger,
    }
}

impl Palette {
    pub fn dark() -> Self {
        Self::from_presets(ThemePreset::WarmDark, AccentPreset::Terracotta, 0.93)
    }

    pub fn light() -> Self {
        Self::from_presets(ThemePreset::CreamLight, AccentPreset::Terracotta, 0.93)
    }

    pub fn accent_rgb_norm(&self) -> [f32; 3] {
        [
            self.accent.r() as f32 / 255.0,
            self.accent.g() as f32 / 255.0,
            self.accent.b() as f32 / 255.0,
        ]
    }

    pub fn from_presets(
        theme: ThemePreset,
        accent_preset: AccentPreset,
        card_opacity: f32,
    ) -> Self {
        let (accent, accent_hover, accent_text) = accent_preset.colors();
        let opacity = card_opacity.clamp(0.88, 0.96);
        let (
            bg_sunken,
            panel_base,
            card_elevated,
            widget_hover,
            border,
            text,
            text_weak,
            viewport_top,
            viewport_bottom,
            danger,
            warning,
            is_light,
        ) = match theme {
            ThemePreset::WarmDark => (
                hex(0x16130f),
                hex(0x1e1a16),
                hex(0x2a251f),
                hex(0x342e27),
                hex(0x3a332b),
                hex(0xeae5dc),
                hex(0x9c948a),
                hex(0x2a241e),
                hex(0x121010),
                hex(0xc4553f),
                hex(0xd9a441),
                false,
            ),
            ThemePreset::CreamLight => (
                hex(0xeae5dc),
                hex(0xf3efe8),
                hex(0xfaf7f2),
                hex(0xd8d0c4),
                hex(0xcfc6b8),
                hex(0x1e1a16),
                hex(0x6b6259),
                hex(0xf3efe8),
                hex(0xd9d1c4),
                hex(0xb3412c),
                hex(0xa8731a),
                true,
            ),
            ThemePreset::CoolSlate => (
                hex(0x11161d),
                hex(0x18202a),
                hex(0x222c3a),
                hex(0x2c3849),
                hex(0x334154),
                hex(0xe4eaf2),
                hex(0x93a1b5),
                hex(0x1d2633),
                hex(0x0d1117),
                hex(0xd05c4a),
                hex(0xdca846),
                false,
            ),
            ThemePreset::OledBlack => (
                hex(0x050506),
                hex(0x0e0f12),
                hex(0x181a1f),
                hex(0x23262e),
                hex(0x2c303a),
                hex(0xf0eee9),
                hex(0x989a9f),
                hex(0x121318),
                hex(0x040405),
                hex(0xd05c4a),
                hex(0xe0ad48),
                false,
            ),
            ThemePreset::SandLight => (
                hex(0xe6dccb),
                hex(0xf0e8da),
                hex(0xf8f3ea),
                hex(0xd7cab6),
                hex(0xc8b9a2),
                hex(0x241d15),
                hex(0x695d4e),
                hex(0xf0e8da),
                hex(0xd4c6b0),
                hex(0xb3412c),
                hex(0x9e6c18),
                true,
            ),
        };
        let accent_soft = blend(panel_base, accent, 0.16);
        Self {
            bg_sunken,
            panel_base,
            card_elevated,
            accent_soft,
            bg: bg_sunken,
            panel: panel_base,
            widget: card_elevated,
            widget_hover,
            border,
            text,
            text_weak,
            accent,
            accent_hover,
            accent_text,
            viewport_top,
            viewport_bottom,
            hover_outline: text,
            selection: accent,
            danger,
            warning,
            is_light,
            card_opacity: opacity,
        }
    }
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| ((x as f32) * (1.0 - t) + (y as f32) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

/// Font family for headings and emphasis.
pub const SEMIBOLD: &str = "semibold";
/// Font family for icon glyphs: Phosphor first, then the text fonts.
pub const ICONS: &str = "icons";

/// Inter for text, Phosphor as the icon fallback, and a semibold family that
/// falls back to the same chain.
pub fn font_definitions() -> egui::FontDefinitions {
    use egui::{FontData, FontFamily};
    use std::sync::Arc;

    let mut defs = egui::FontDefinitions::default();
    for (name, bytes) in [
        (
            "Inter-Regular",
            &include_bytes!("../assets/fonts/Inter-Regular.ttf")[..],
        ),
        (
            "Inter-SemiBold",
            &include_bytes!("../assets/fonts/Inter-SemiBold.ttf")[..],
        ),
    ] {
        defs.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    let prop = defs.families.entry(FontFamily::Proportional).or_default();
    prop.insert(0, "Inter-Regular".into());
    egui_phosphor::add_to_fonts(&mut defs, egui_phosphor::Variant::Regular);
    let mut semi = vec!["Inter-SemiBold".to_owned()];
    semi.extend(defs.families[&FontFamily::Proportional].iter().cloned());
    defs.families
        .insert(FontFamily::Name(SEMIBOLD.into()), semi);
    let mut icons = vec!["phosphor".to_owned()];
    icons.extend(defs.families[&FontFamily::Proportional].iter().cloned());
    defs.families.insert(FontFamily::Name(ICONS.into()), icons);
    defs
}

pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Builds the egui style for `mode` at default scale/density.
pub fn apply(ctx: &egui::Context, mode: ThemeMode) {
    apply_appearance(
        ctx,
        AppearanceConfig {
            mode,
            ..AppearanceConfig::default()
        },
    );
}

/// Builds the egui style for `cfg` and makes it current. Called at startup
/// and when appearance changes, never every frame.
pub fn apply_appearance(ctx: &egui::Context, cfg: AppearanceConfig) {
    use egui::{CornerRadius, FontFamily, FontId, Stroke, TextStyle};

    let scale = clamp_scale(cfg.ui_scale);
    let space = scale * cfg.density.spacing_multiplier();
    let p = cfg.mode.palette_with(cfg.accent, cfg.card_opacity);
    let (theme, mut v) = if cfg.mode.is_light() {
        (egui::Theme::Light, egui::Visuals::light())
    } else {
        (egui::Theme::Dark, egui::Visuals::dark())
    };
    v.panel_fill = p.panel;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.widget;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.accent_text);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.window_corner_radius = CornerRadius::same((8.0 * scale).round().clamp(4.0, 24.0) as u8);
    v.menu_corner_radius = CornerRadius::same((6.0 * scale).round().clamp(3.0, 20.0) as u8);
    let w = &mut v.widgets;
    let cr = CornerRadius::same((6.0 * scale).round().clamp(3.0, 20.0) as u8);
    for (state, fill, stroke) in [
        (&mut w.noninteractive, p.panel, p.border),
        (&mut w.inactive, p.widget, p.border),
        (&mut w.hovered, p.widget_hover, p.accent),
        (&mut w.active, p.accent, p.accent),
        (&mut w.open, p.widget_hover, p.border),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke.color = stroke;
        state.corner_radius = cr;
    }
    // egui's `Visuals::strong_text_color()` reads `widgets.active.fg_stroke.color`,
    // so keep it as `p.text` (accent-filled controls set `p.accent_text` explicitly).
    w.active.fg_stroke.color = p.text;

    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |style| {
        style.visuals = v;
        #[cfg(debug_assertions)]
        {
            style.debug.show_unaligned = false;
        }
        style.spacing.item_spacing = egui::vec2(8.0 * space, 6.0 * space);
        style.spacing.button_padding = egui::vec2(10.0 * space, 5.0 * space);
        style.spacing.interact_size = egui::vec2(40.0 * space, 18.0 * space);
        let mut scroll = egui::style::ScrollStyle::floating();
        scroll.bar_width = 6.0 * scale;
        style.spacing.scroll = scroll;
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(16.0 * scale, FontFamily::Name(SEMIBOLD.into())),
            ),
            (
                TextStyle::Body,
                FontId::new(13.5 * scale, FontFamily::Proportional),
            ),
            (
                TextStyle::Button,
                FontId::new(13.5 * scale, FontFamily::Proportional),
            ),
            (
                TextStyle::Small,
                FontId::new(11.5 * scale, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(12.5 * scale, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

/// WCAG contrast ratio between two opaque colors (1 to 21).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    fn luminance(c: Color32) -> f32 {
        let lin = |u: u8| {
            let s = u as f32 / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_black_white_is_21() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.01);
    }

    #[test]
    fn palettes_meet_contrast() {
        for p in [Palette::dark(), Palette::light()] {
            assert!(contrast(p.text, p.bg) >= 4.5, "{p:?}");
            assert!(contrast(p.text, p.panel) >= 4.5, "{p:?}");
            assert!(contrast(p.accent_text, p.accent) >= 4.5, "{p:?}");
            assert!(contrast(p.text_weak, p.panel) >= 3.0, "{p:?}");
        }
    }

    #[test]
    fn icons_family_puts_phosphor_before_inter() {
        // Inter has its own glyphs in the private use area that would
        // shadow Phosphor's (e.g. ARROWS_CLOCKWISE rendered as a dot).
        let defs = font_definitions();
        let icons = &defs.families[&egui::FontFamily::Name(ICONS.into())];
        assert_eq!(icons[0], "phosphor");
        assert!(icons.iter().any(|f| f == "Inter-Regular"));
    }

    #[test]
    fn fonts_have_inter_semibold_and_icons() {
        use egui::FontFamily;
        let defs = font_definitions();
        for name in ["Inter-Regular", "Inter-SemiBold", "phosphor"] {
            assert!(defs.font_data.contains_key(name), "{name}");
        }
        let prop = &defs.families[&FontFamily::Proportional];
        assert_eq!(prop[0], "Inter-Regular");
        assert!(prop.iter().any(|f| f == "phosphor"));
        let semi = &defs.families[&FontFamily::Name(SEMIBOLD.into())];
        assert_eq!(semi[0], "Inter-SemiBold");
        assert!(semi.iter().any(|f| f == "phosphor"));
    }

    #[test]
    fn dark_uses_brand_colors() {
        let p = Palette::dark();
        assert_eq!(p.text, Color32::from_rgb(0xea, 0xe5, 0xdc));
        assert_eq!(p.accent, Color32::from_rgb(0xd9, 0x77, 0x42));
    }

    #[test]
    fn issue_colors_follow_agents_md() {
        use cantera_world::IssueKind;
        for p in [Palette::dark(), Palette::light()] {
            let red = issue_color(IssueKind::BrokenDoor, &p);
            let cyan = issue_color(IssueKind::LooseFluid, &p);
            let amber = issue_color(IssueKind::Floating, &p);
            assert_eq!(red, p.danger);
            assert_eq!(amber, p.warning);
            assert!(red != cyan && cyan != amber && red != amber);
            assert_eq!(issue_color(IssueKind::TooNew, &p), amber);
            assert_eq!(issue_color(IssueKind::BlockedAccess, &p), amber);
            assert_eq!(issue_color(IssueKind::Unsupported, &p), red);
        }
    }

    #[test]
    fn scale_clamps_and_scales_fonts_and_spacing() {
        assert_eq!(clamp_scale(0.2), SCALE_MIN);
        assert_eq!(clamp_scale(3.0), SCALE_MAX);
        assert_eq!(clamp_scale(f32::NAN), 1.0);

        let ctx = egui::Context::default();
        let mut body_sizes = Vec::new();
        let mut spacings = Vec::new();
        for scale in [0.80, 1.0, 1.50] {
            apply_appearance(
                &ctx,
                AppearanceConfig {
                    mode: ThemeMode::Dark,
                    ui_scale: scale,
                    density: Density::Normal,
                    ..AppearanceConfig::default()
                },
            );
            let style = ctx.style_of(egui::Theme::Dark);
            body_sizes.push(style.text_styles[&egui::TextStyle::Body].size);
            spacings.push(style.spacing.item_spacing.x);
        }
        assert!(body_sizes[0] < body_sizes[1] && body_sizes[1] < body_sizes[2]);
        assert!(spacings[0] < spacings[1] && spacings[1] < spacings[2]);
    }

    #[test]
    fn all_25_theme_accent_combinations_meet_wcag() {
        for theme in ThemePreset::ALL {
            for accent in AccentPreset::ALL {
                let p = theme.palette_with(accent, 0.93);
                assert!(
                    contrast(p.text, p.bg_sunken) >= 4.5,
                    "{theme:?} + {accent:?}: text/bg_sunken"
                );
                assert!(
                    contrast(p.text, p.panel_base) >= 4.5,
                    "{theme:?} + {accent:?}: text/panel_base"
                );
                assert!(
                    contrast(p.text, p.card_elevated) >= 4.5,
                    "{theme:?} + {accent:?}: text/card_elevated"
                );
                assert!(
                    contrast(p.accent_text, p.accent) >= 4.5,
                    "{theme:?} + {accent:?}: accent_text/accent"
                );
                assert!(
                    contrast(p.text_weak, p.panel_base) >= 3.0,
                    "{theme:?} + {accent:?}: text_weak/panel_base"
                );
            }
        }
    }

    #[test]
    fn legacy_dark_and_light_serde_strings_deserialize() {
        let d: ThemePreset = serde_json::from_str("\"Dark\"").unwrap();
        let l: ThemePreset = serde_json::from_str("\"Light\"").unwrap();
        assert_eq!(d, ThemePreset::WarmDark);
        assert_eq!(l, ThemePreset::CreamLight);
    }
}

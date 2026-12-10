use glam::Vec3;

/// Decodes an sRGB-encoded 8-bit channel into linear light (0..=1).
pub fn srgb8_to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Encodes a linear channel as sRGB 8-bit, clamping to 0..=1 and rounding.
pub fn linear_to_srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let encoded = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

/// Converts linear sRGB to OKLab `(L, a, b)` (Björn Ottosson's matrices).
pub fn linear_to_oklab(rgb: Vec3) -> Vec3 {
    let l = 0.412_221_47 * rgb.x + 0.536_332_55 * rgb.y + 0.051_445_995 * rgb.z;
    let m = 0.211_903_5 * rgb.x + 0.680_699_5 * rgb.y + 0.107_396_96 * rgb.z;
    let s = 0.088_302_46 * rgb.x + 0.281_718_85 * rgb.y + 0.629_978_7 * rgb.z;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    Vec3::new(
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_linear_roundtrip() {
        for c in 0..=255u8 {
            assert_eq!(linear_to_srgb8(srgb8_to_linear(c)), c);
        }
    }

    #[test]
    fn srgb_128_is_0_2159_linear() {
        assert!((srgb8_to_linear(128) - 0.21586).abs() < 1e-4);
    }

    #[test]
    fn oklab_white() {
        let l = linear_to_oklab(Vec3::ONE);
        assert!((l.x - 1.0).abs() < 1e-3 && l.y.abs() < 1e-3 && l.z.abs() < 1e-3);
    }

    #[test]
    fn oklab_red() {
        let l = linear_to_oklab(Vec3::X);
        assert!(
            (l - Vec3::new(0.62796, 0.22486, 0.12585))
                .abs()
                .max_element()
                < 1e-3
        );
    }
}

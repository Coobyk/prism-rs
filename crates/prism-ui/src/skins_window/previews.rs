//! Skin/cape preview rendering, ported from `legacy/skins_dialog.rs`.
//!
//! The legacy code produced GPUI `RenderImage`s in BGRA, so it swapped R and B.
//! Rune's `Pixels`/`ImageCache::rgba` expect straight-alpha sRGB RGBA, which is
//! exactly what `image::RgbaImage` already holds — no channel swap here.

use prism_core::skins::SkinModel;

/// Unwrap a skin texture into the 16x32 "front" view shown in lists.
pub fn front(texture: &image::RgbaImage, model: SkinModel) -> image::RgbaImage {
    let mut output = image::RgbaImage::new(16, 32);
    let legacy = texture.height() == 32;
    let arm = if model == SkinModel::Slim { 3 } else { 4 };
    let mut part = |sx, sy, w, h, x, y, mirror| {
        let mut region = image::imageops::crop_imm(texture, sx, sy, w, h).to_image();
        if mirror {
            region = image::imageops::flip_horizontal(&region);
        }
        image::imageops::overlay(&mut output, &region, x, y);
    };
    part(8, 8, 8, 8, 4, 0, false);
    part(20, 20, 8, 12, 4, 8, false);
    part(44, 20, arm, 12, (4 - arm) as i64, 8, false);
    part(
        if legacy { 44 } else { 36 },
        if legacy { 20 } else { 52 },
        arm,
        12,
        12,
        8,
        legacy,
    );
    part(4, 20, 4, 12, 4, 20, false);
    part(
        if legacy { 4 } else { 20 },
        if legacy { 20 } else { 52 },
        4,
        12,
        8,
        20,
        legacy,
    );
    if !legacy {
        part(20, 36, 8, 12, 4, 8, false);
        part(44, 36, arm, 12, (4 - arm) as i64, 8, false);
        part(52, 52, arm, 12, 12, 8, false);
        part(4, 36, 4, 12, 4, 20, false);
        part(4, 52, 4, 12, 8, 20, false);
    }
    let has_hat = !legacy || (0..32).any(|y| (32..64).any(|x| texture.get_pixel(x, y)[3] < 128));
    if has_hat {
        part(40, 8, 8, 8, 4, 0, false);
    }
    output
}

/// Unwrap a skin texture into the 16x32 "back" view, with the cape draped over it.
pub fn back(
    texture: &image::RgbaImage,
    model: SkinModel,
    cape: Option<&image::RgbaImage>,
) -> image::RgbaImage {
    let mut output = image::RgbaImage::new(16, 32);
    let legacy = texture.height() == 32;
    let arm = if model == SkinModel::Slim { 3 } else { 4 };
    let mut part = |sx, sy, w, h, x, y, mirror| {
        let mut region = image::imageops::crop_imm(texture, sx, sy, w, h).to_image();
        if mirror {
            region = image::imageops::flip_horizontal(&region);
        }
        image::imageops::overlay(&mut output, &region, x, y);
    };
    part(24, 8, 8, 8, 4, 0, false);
    part(32, 20, 8, 12, 4, 8, false);
    part(
        if legacy { 48 + arm } else { 40 + arm },
        if legacy { 20 } else { 52 },
        arm,
        12,
        (4 - arm) as i64,
        8,
        legacy,
    );
    part(48 + arm, 20, arm, 12, 12, 8, false);
    part(
        if legacy { 12 } else { 28 },
        if legacy { 20 } else { 52 },
        4,
        12,
        4,
        20,
        legacy,
    );
    part(12, 20, 4, 12, 8, 20, false);
    if !legacy {
        part(32, 36, 8, 12, 4, 8, false);
        part(56 + arm, 52, arm, 12, (4 - arm) as i64, 8, false);
        part(48 + arm, 36, arm, 12, 12, 8, false);
        part(12, 52, 4, 12, 4, 20, false);
        part(12, 36, 4, 12, 8, 20, false);
    }
    let has_hat = !legacy || (0..32).any(|y| (32..64).any(|x| texture.get_pixel(x, y)[3] < 128));
    if has_hat {
        part(56, 8, 8, 8, 4, 0, false);
    }
    if let Some(cape) = cape.filter(|c| c.dimensions() == (64, 32)) {
        let outer = image::imageops::crop_imm(cape, 1, 1, 10, 16).to_image();
        image::imageops::overlay(&mut output, &outer, 3, 8);
    }
    output
}

/// Front and back views side by side, scaled up for the detail pane.
pub fn paired_preview(
    texture: &image::RgbaImage,
    model: SkinModel,
    cape: Option<&image::RgbaImage>,
) -> image::RgbaImage {
    let mut output = image::RgbaImage::new(36, 32);
    image::imageops::overlay(&mut output, &front(texture, model), 0, 0);
    image::imageops::overlay(&mut output, &back(texture, model, cape), 20, 0);
    image::imageops::resize(&output, 288, 256, image::imageops::FilterType::Nearest)
}

/// List thumbnail: the front view scaled by `scale` (2 -> 32x64).
pub fn thumb(texture: &image::RgbaImage, model: SkinModel, scale: u32) -> image::RgbaImage {
    image::imageops::resize(
        &front(texture, model),
        16 * scale,
        32 * scale,
        image::imageops::FilterType::Nearest,
    )
}

/// The "no cape" placeholder icon used in the cape picker.
pub fn no_cape_icon() -> image::RgbaImage {
    let mut output = image::RgbaImage::new(20, 32);
    for y in 8..24 {
        for x in 2..18 {
            if x == 2 || x == 17 || y == 8 || y == 23 || x + y == 25 {
                output.put_pixel(x, y, image::Rgba([170, 170, 170, 255]));
            }
        }
    }
    output
}

/// Front-facing cape texture cropped and upscaled for the cape picker (20x32).
pub fn cape_front(texture: &image::RgbaImage) -> Option<image::RgbaImage> {
    if texture.dimensions() != (64, 32) {
        return None;
    }
    Some(image::imageops::resize(
        &image::imageops::crop_imm(texture, 1, 1, 10, 16).to_image(),
        20,
        32,
        image::imageops::FilterType::Nearest,
    ))
}

#[cfg(test)]
mod tests {
    use super::{back, cape_front, front, no_cape_icon, paired_preview};
    use prism_core::skins::SkinModel;

    #[test]
    fn back_faces_cape_placement_and_slim_width() {
        let mut texture = image::RgbaImage::new(64, 64);
        for (sx, sy, w, h, color) in [
            (24, 8, 8, 8, [1, 2, 3, 255]),
            (32, 20, 8, 12, [4, 5, 6, 255]),
            (43, 52, 5, 12, [7, 8, 9, 255]),
            (51, 20, 5, 12, [10, 11, 12, 255]),
            (28, 52, 4, 12, [13, 14, 15, 255]),
            (12, 20, 4, 12, [16, 17, 18, 255]),
        ] {
            for y in sy..sy + h {
                for x in sx..sx + w {
                    texture.put_pixel(x, y, image::Rgba(color));
                }
            }
        }
        let slim = back(&texture, SkinModel::Slim, None);
        let classic = back(&texture, SkinModel::Classic, None);
        assert_eq!(slim.get_pixel(4, 0).0, [1, 2, 3, 255]);
        assert_eq!(slim.get_pixel(4, 8).0, [4, 5, 6, 255]);
        assert_eq!(slim.get_pixel(4, 24).0, [13, 14, 15, 255]);
        assert_eq!(slim.get_pixel(8, 24).0, [16, 17, 18, 255]);
        for x in 0..16 {
            assert_eq!(slim.get_pixel(x, 10)[3] != 0, (1..15).contains(&x));
            assert_eq!(classic.get_pixel(x, 10)[3], 255);
        }
        let solid = image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]));
        for view in [
            front(&solid, SkinModel::Slim),
            back(&solid, SkinModel::Slim, None),
        ] {
            for x in 0..16 {
                assert_eq!(view.get_pixel(x, 10)[3] != 0, (1..15).contains(&x));
            }
        }
        texture.put_pixel(56, 8, image::Rgba([20, 21, 22, 255]));
        texture.put_pixel(32, 36, image::Rgba([23, 24, 25, 255]));
        texture.put_pixel(59, 52, image::Rgba([26, 27, 28, 255]));
        let layered = back(&texture, SkinModel::Slim, None);
        assert_eq!(layered.get_pixel(4, 0).0, [20, 21, 22, 255]);
        assert_eq!(layered.get_pixel(4, 8).0, [23, 24, 25, 255]);
        assert_eq!(layered.get_pixel(1, 8).0, [26, 27, 28, 255]);
        let mut cape = image::RgbaImage::from_pixel(64, 32, image::Rgba([255, 0, 255, 255]));
        for y in 1..17 {
            for x in 1..11 {
                cape.put_pixel(x, y, image::Rgba([30, 31, 32, 255]));
            }
        }
        let capped = back(&texture, SkinModel::Slim, Some(&cape));
        for y in 0..32 {
            for x in 0..16 {
                if (3..13).contains(&x) && (8..24).contains(&y) {
                    assert_eq!(capped.get_pixel(x, y).0, [30, 31, 32, 255]);
                } else {
                    assert_eq!(capped.get_pixel(x, y), layered.get_pixel(x, y));
                }
            }
        }
        assert_eq!(
            back(
                &texture,
                SkinModel::Slim,
                Some(&image::RgbaImage::new(0, 0))
            ),
            layered
        );
        assert!(back(&image::RgbaImage::new(64, 32), SkinModel::Slim, None)
            .pixels()
            .all(|p| p[3] == 0));
        let pair = paired_preview(&texture, SkinModel::Slim, Some(&cape));
        assert_eq!(pair.dimensions(), (288, 256));
        assert_eq!(pair.get_pixel(23 * 8, 8 * 8).0, [30, 31, 32, 255]);
        let icon = no_cape_icon();
        assert_eq!(icon.dimensions(), (20, 32));
        assert_ne!(icon.get_pixel(10, 15)[3], 0);
        assert_eq!(icon.get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn cape_front_crops_and_upscales_without_blending() {
        let mut texture = image::RgbaImage::new(64, 32);
        assert!(cape_front(&texture).unwrap().pixels().all(|p| p[3] == 0));
        texture.put_pixel(1, 1, image::Rgba([1, 2, 3, 255]));
        texture.put_pixel(10, 16, image::Rgba([4, 5, 6, 255]));
        let front = cape_front(&texture).unwrap();
        assert_eq!(front.dimensions(), (20, 32));
        assert_eq!(front.get_pixel(0, 0).0, [1, 2, 3, 255]);
        assert_eq!(front.get_pixel(1, 1).0, [1, 2, 3, 255]);
        assert_eq!(front.get_pixel(19, 31).0, [4, 5, 6, 255]);
        assert!(cape_front(&image::RgbaImage::new(64, 64)).is_none());
        assert!(cape_front(&image::RgbaImage::new(0, 0)).is_none());
    }

    #[test]
    fn skin_front_places_layers_and_slim_arms() {
        let mut texture = image::RgbaImage::new(64, 64);
        texture.put_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        texture.put_pixel(40, 8, image::Rgba([0, 255, 0, 255]));
        texture.put_pixel(44, 20, image::Rgba([0, 0, 255, 255]));
        texture.put_pixel(20, 36, image::Rgba([1, 2, 3, 255]));
        let classic = front(&texture, SkinModel::Classic);
        assert_eq!(classic.dimensions(), (16, 32));
        assert_eq!(classic.get_pixel(4, 0).0, [0, 255, 0, 255]);
        assert_eq!(classic.get_pixel(0, 8).0, [0, 0, 255, 255]);
        assert_eq!(classic.get_pixel(4, 8).0, [1, 2, 3, 255]);
        let slim = front(&texture, SkinModel::Slim);
        assert_eq!(slim.get_pixel(0, 8)[3], 0);
        assert_eq!(slim.get_pixel(1, 8).0, [0, 0, 255, 255]);
    }

    #[test]
    fn skin_legacy_mirrors_limbs_and_empty_texture_is_transparent() {
        let mut texture = image::RgbaImage::new(64, 32);
        assert!(front(&texture, SkinModel::Classic)
            .pixels()
            .all(|p| p[3] == 0));
        texture.put_pixel(44, 20, image::Rgba([1, 2, 3, 255]));
        texture.put_pixel(4, 20, image::Rgba([4, 5, 6, 255]));
        let rendered = front(&texture, SkinModel::Classic);
        assert_eq!(rendered.get_pixel(15, 8).0, [1, 2, 3, 255]);
        assert_eq!(rendered.get_pixel(11, 20).0, [4, 5, 6, 255]);
    }
}

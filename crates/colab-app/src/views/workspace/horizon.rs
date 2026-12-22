// SPDX-License-Identifier: MIT
//! Pixel landscape for the launch screen. Compose once, in BGRA for GPUI.
use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame, Rgba, RgbaImage, imageops};

const HEIGHT: i32 = 128;
const LAKE: i32 = 86;

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = (t.clamp(0., 1.) * 256.) as u32;
    let channel = |shift: u32| {
        let x = (a >> shift) & 255;
        let y = (b >> shift) & 255;
        ((x * (256 - t) + y * t) >> 8) << shift
    };
    channel(0) | channel(8) | channel(16)
}

fn noise(x: i32, y: i32) -> f32 {
    let n = (x as u32).wrapping_mul(0x9e3779b9) ^ (y as u32).wrapping_mul(0x85ebca6b);
    let n = (n ^ (n >> 16)).wrapping_mul(0x7feb352d);
    (n ^ (n >> 15)) as f32 / u32::MAX as f32
}

fn ridge(x: i32, layer: i32) -> f32 {
    [51, 20, 8, 3, 1]
        .into_iter()
        .map(|step| {
            let i = x.div_euclid(step);
            let t = x.rem_euclid(step) as f32 / step as f32;
            let sample = |i| noise(i, 97 * layer + step) - 0.5;
            (sample(i) * (1. - t) + sample(i + 1) * t) * step as f32 * 0.56
        })
        .sum()
}

fn paint(im: &mut RgbaImage, x: i32, y: i32, color: u32) {
    if let Some(p) = im.get_pixel_mut_checked(x as u32, y as u32) {
        let [_, r, g, b] = color.to_be_bytes();
        *p = Rgba([b, g, r, 255]);
    }
}

fn pine(im: &mut RgbaImage, x: i32, base: i32, height: i32, ink: u32) {
    for i in 0..height {
        let y = base - height + i;
        let span = (i as f32 * (0.07 + noise(x, y) * 0.105)) as i32;
        for dx in -span..=span {
            let drop = (dx.abs() as f32 * (0.55 + noise(x + dx, y))) as i32;
            paint(im, x + dx, y + drop, ink);
        }
    }
}

fn lookout(im: &mut RgbaImage, x: i32, y: i32) {
    let ink = 0x211a35;
    for i in 0..36 {
        for sign in [-1, 1] {
            let leg = x + sign * (6 + i / 10);
            paint(im, leg, y + i, ink);
            paint(im, leg + 1, y + i, ink);
            paint(im, x + sign * (i % 15 - 7), y + i, ink);
        }
    }
    for dx in -13i32..=13 {
        for dy in -15..=1 {
            let roof = -16 + dx.abs() / 3;
            let color =
                if dy >= 0 || dy == -4 || (dy > -4 && dx % 4 == 0) || (dy >= roof && dy <= -12) {
                    ink
                } else if dx.abs() <= 9 && dy >= -11 {
                    if dx % 4 == 0 || dy >= -6 {
                        ink
                    } else {
                        0xffca71
                    }
                } else {
                    continue;
                };
            paint(im, x + dx, y + dy, color);
        }
    }
    for dy in -28..-12 {
        paint(im, x + 5, y + dy, ink);
    }
    paint(im, x + 5, y - 29, 0xffefa4);
    for dx in 0..90 {
        let t = dx as f32 / 90.;
        paint(im, x + 12 + dx, y - 3 + (40. * t * (1. - t)) as i32, ink);
    }
}

/// A narrower panorama retains the sun's round shape in compact windows.
pub(super) fn landscape(compact: bool) -> Arc<RenderImage> {
    let width = if compact { 390 } else { 610 };
    let sun = width * 73 / 100;
    let mut im = RgbaImage::new(width as u32, HEIGHT as u32);
    for x in 0..width {
        let dx = (x - sun) as f32;
        for y in 0..HEIGHT {
            let h = y as f32;
            let distance = dx.hypot(h - 54.);
            let sky = if y < 44 {
                mix(0x302554, 0xcf5984, h / 44.)
            } else {
                mix(0xcf5984, 0xffad61, (h - 44.) / 34.)
            };
            let glow = (1. - distance / 106.).max(0.).powi(2);
            let mut color = mix(sky, 0xffb344, glow);
            if distance < 26. {
                color = mix(0xfff7bd, 0xffbd54, (h - 28.) / 52.);
            } else if y < 42 && noise(x, y) > 0.995 {
                color = 0xffdaa7;
            }
            if (23..64).contains(&y) && noise(x / 26, y) > 0.8 && noise(x / 9, y) > 0.3 {
                color = mix(color, 0xffbe94, 0.35);
            }
            if y >= LAKE {
                let depth = (y - LAKE) as f32;
                color = mix(0xf88673, 0x352452, depth / 34. + noise(x / 7, y) * 0.21);
                let ripple = noise(x / 5, y);
                if dx.abs() < 10. + 25. * ripple + depth * 0.45 {
                    color = mix(color, 0xffde78, ripple * (1. - depth / 48.));
                }
            }
            paint(&mut im, x, y, color);
        }
    }
    for (x, y) in [
        (sun - 99, 18),
        (sun + 64, 26),
        (sun - 158, 36),
        (sun - 24, 9),
    ] {
        for i in -2..=2 {
            paint(&mut im, x, y + i, 0xffddbc);
            paint(&mut im, x + i / 2, y, 0xffddbc);
        }
    }
    for (layer, (base, slope, ink, shore)) in [
        (76., 0.27, 0xbe506c, 86),
        (84., 0.29, 0x843c68, 88),
        (97., 0.32, 0x522c5b, 94),
        (112., 0.38, 0x35234c, 104),
        (147., 0.62, 0x201a35, 128),
    ]
    .into_iter()
    .enumerate()
    {
        for x in 0..width {
            let dx = (x - sun).unsigned_abs() as f32;
            let peak = (base - dx.min(190.) * slope + ridge(x, layer as i32)) as i32;
            for y in peak..shore {
                let haze = (y - peak) as f32 / 125.;
                paint(
                    &mut im,
                    x,
                    y,
                    if layer < 3 {
                        mix(ink, 0xff8973, haze)
                    } else {
                        ink
                    },
                );
            }
            if layer >= 2 && peak < shore - 2 {
                let size = (noise(x, peak) * (layer as f32 - 1.).powi(3)) as i32;
                pine(&mut im, x, peak + 3, size + 4, ink);
            }
        }
    }
    let tower = sun + (width - sun) * 54 / 100;
    lookout(&mut im, tower, 60);
    for x in 0..width {
        let hill = 89 + (tower - x) / 2 + ridge(x, 13) as i32 / 3;
        for y in hill..HEIGHT {
            paint(&mut im, x, y, 0x17152b);
        }
        if x > tower + 14 {
            pine(
                &mut im,
                x,
                hill + 3,
                (noise(x, 18).powi(4) * 43.) as i32 + 7,
                0x17152b,
            );
        }
        // Keep the left side quiet behind the heading and notebook actions.
        let shade = (1.32 - x as f32 / width as f32 * 2.05).clamp(0., 0.94);
        for y in 0..HEIGHT {
            let [b, g, r, _] = im.get_pixel(x as u32, y as u32).0;
            let c = mix(u32::from_be_bytes([0, r, g, b]), 0x1c182c, shade);
            paint(&mut im, x, y, c);
        }
    }
    let pixels = imageops::resize(&im, width as u32 * 3, HEIGHT as u32 * 3, imageops::Nearest);
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

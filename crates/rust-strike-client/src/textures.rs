//! Procedural flat-shaded textures in a BattleBit-like style: saturated
//! readable materials (concrete / wood / metal / sand / roof), block grids
//! and panel seams instead of detail. Generated at startup into GPU images —
//! no asset files needed.

use bevy::asset::{Assets, Handle};
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Deterministic hash noise in [0,1).
fn n2(x: i32, y: i32, seed: u32) -> f32 {
    let h = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(2246822519));
    let h = h ^ (h >> 13);
    let h = h.wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xFFFF) as f32 / 65535.0
}

fn smooth_noise(x: f32, y: f32, scale: f32, seed: u32) -> f32 {
    let fx = x / scale;
    let fy = y / scale;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let a = n2(x0, y0, seed);
    let b = n2(x0 + 1, y0, seed);
    let c = n2(x0, y0 + 1, seed);
    let d = n2(x0 + 1, y0 + 1, seed);
    a + (b - a) * sx + (c - a) * sy + (a - b - c + d) * sx * sy
}

pub struct TexSet {
    pub concrete: Handle<Image>,
    pub wood: Handle<Image>,
    pub metal: Handle<Image>,
    pub floor: Handle<Image>,
    pub roof: Handle<Image>,
}

const TEX: u32 = 128;

fn put(img: &mut Image, x: u32, y: u32, rgb: [f32; 3]) {
    let i = ((y * TEX + x) * 4) as usize;
    let px = (rgb[0].clamp(0.0, 1.0) * 255.0) as u8;
    let py = (rgb[1].clamp(0.0, 1.0) * 255.0) as u8;
    let pz = (rgb[2].clamp(0.0, 1.0) * 255.0) as u8;
    if let Some(data) = img.data.as_mut() {
        data[i] = px;
        data[i + 1] = py;
        data[i + 2] = pz;
        data[i + 3] = 255;
    }
}

fn blank() -> Image {
    let mut img = Image::new_fill(
        Extent3d { width: TEX, height: TEX, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    img.sampler = bevy::image::ImageSampler::linear();
    img
}

/// Big-block concrete: gray base, block grid with darker seams, speckle.
fn concrete(seed: u32) -> Image {
    let mut img = blank();
    let base = [0.62, 0.635, 0.65];
    let block = 32.0; // px per block
    for y in 0..TEX {
        for x in 0..TEX {
            let bx = (x as f32 % block) as i32;
            let by = ((y as f32 + ((x as f32 / block).floor() * 16.0)) % block) as i32;
            let seam = bx == 0 || by == 0;
            let mut c = base;
            // per-block tint variation (staggered rows)
            let row = ((y as f32 + (x as f32 / block).floor() * 16.0) / block).floor() as i32;
            let bidx = (x as f32 / block).floor() as i32 + row * 7;
            let var = 0.94 + n2(bidx, row, seed) * 0.1;
            c = [c[0] * var, c[1] * var, c[2] * var];
            // speckle
            let sp = smooth_noise(x as f32, y as f32, 4.0, seed ^ 0xA1);
            let sp = (sp - 0.5) * 0.06;
            c = [c[0] + sp, c[1] + sp, c[2] + sp];
            if seam {
                c = [c[0] * 0.78, c[1] * 0.78, c[2] * 0.78];
            }
            put(&mut img, x, y, c);
        }
    }
    img
}

/// Warm wood planks: vertical boards, knots, edge highlight.
fn wood(seed: u32) -> Image {
    let mut img = blank();
    let base = [0.76, 0.55, 0.31];
    let plank = 21.0;
    for y in 0..TEX {
        for x in 0..TEX {
            let px = (x as f32 % plank) as i32;
            let pidx = (x as f32 / plank).floor() as i32;
            let var = 0.9 + n2(pidx, 3, seed) * 0.18;
            let mut c = [base[0] * var, base[1] * var, base[2] * var];
            // grain
            let g = smooth_noise(x as f32, y as f32 * 2.0, 9.0, seed ^ 0x33);
            let g = (g - 0.5) * 0.08;
            c = [c[0] + g, c[1] + g * 0.9, c[2] + g * 0.7];
            // knots: a few darker blobs
            let kx = pidx as f32 * plank + plank * 0.5;
            let ky = n2(pidx, 77, seed) * TEX as f32;
            let d = ((x as f32 - kx).powi(2) + (y as f32 - ky).powi(2)).sqrt();
            if d < 4.0 {
                let k = 0.7 + d / 4.0 * 0.3;
                c = [c[0] * k, c[1] * k, c[2] * k];
            }
            if px == 0 || px == 1 {
                c = [c[0] * 0.72, c[1] * 0.72, c[2] * 0.72];
            }
            if px == plank as i32 - 1 {
                c = [c[0] * 1.12, c[1] * 1.1, c[2] * 1.05];
            }
            put(&mut img, x, y, c);
        }
    }
    img
}

/// Cold metal: blue-gray panels, horizontal seams, rivets.
fn metal(seed: u32) -> Image {
    let mut img = blank();
    let base = [0.58, 0.64, 0.70];
    let panel = 42.0;
    for y in 0..TEX {
        for x in 0..TEX {
            let py = (y as f32 % panel) as i32;
            let pidx = (y as f32 / panel).floor() as i32;
            let var = 0.94 + n2(pidx, 11, seed) * 0.1;
            let mut c = [base[0] * var, base[1] * var, base[2] * var];
            // brushed streaks
            let s = (n2(x as i32, pidx, seed ^ 0x5C) - 0.5) * 0.05;
            c = [c[0] + s, c[1] + s, c[2] + s];
            if py == 0 || py == 1 {
                c = [c[0] * 0.75, c[1] * 0.75, c[2] * 0.75];
            }
            if py == panel as i32 - 1 {
                c = [c[0] * 1.1, c[1] * 1.1, c[2] * 1.08];
            }
            // rivets near seams
            if (6..=9).contains(&py) && (x as i32 % 16) == 4 {
                c = [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8];
            }
            put(&mut img, x, y, c);
        }
    }
    img
}

/// Sandy floor: warm tiles, sparse pebbles.
fn floor(seed: u32) -> Image {
    let mut img = blank();
    let base = [0.72, 0.66, 0.53];
    let tile = 64.0;
    for y in 0..TEX {
        for x in 0..TEX {
            let tx = (x as f32 % tile) as i32;
            let ty = (y as f32 % tile) as i32;
            let idx = ((x as f32 / tile).floor() as i32) * 3 + (y as f32 / tile).floor() as i32;
            let var = 0.93 + n2(idx, 5, seed) * 0.12;
            let mut c = [base[0] * var, base[1] * var, base[2] * var];
            let g = smooth_noise(x as f32, y as f32, 6.0, seed ^ 0x77);
            let g = (g - 0.5) * 0.07;
            c = [c[0] + g, c[1] + g, c[2] + g];
            if tx == 0 || ty == 0 {
                c = [c[0] * 0.85, c[1] * 0.85, c[2] * 0.85];
            }
            // pebbles
            let p = n2(x as i32 / 3, y as i32 / 3, seed ^ 0x99);
            if p > 0.93 {
                c = [c[0] * 0.88, c[1] * 0.87, c[2] * 0.85];
            }
            put(&mut img, x, y, c);
        }
    }
    img
}

/// Roof: dark corrugated sheets.
fn roof(seed: u32) -> Image {
    let mut img = blank();
    let base = [0.42, 0.45, 0.48];
    for y in 0..TEX {
        for x in 0..TEX {
            let wave = ((x as f32 / 8.0).sin() * 0.5 + 0.5) * 0.12;
            let mut c = [base[0] + wave, base[1] + wave, base[2] + wave];
            let g = (n2(x as i32, y as i32 / 2, seed) - 0.5) * 0.04;
            c = [c[0] + g, c[1] + g, c[2] + g];
            if y % 64 == 0 {
                c = [c[0] * 0.8, c[1] * 0.8, c[2] * 0.8];
            }
            put(&mut img, x, y, c);
        }
    }
    img
}

/// Generate the full BattleBit-style texture set.
pub fn build(images: &mut Assets<Image>) -> TexSet {
    TexSet {
        concrete: images.add(concrete(1)),
        wood: images.add(wood(2)),
        metal: images.add(metal(3)),
        floor: images.add(floor(4)),
        roof: images.add(roof(5)),
    }
}

/// World-space size of one texture tile (Hammer units).
pub const TILE_UNITS: f32 = 96.0;

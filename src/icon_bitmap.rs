//! Pure-Rust procedural RGBA & Windows ICO generator for the YouTube Music icon.
//!
//! Zero external dependencies so it can be shared between runtime icon loading
//! (`src/icon.rs`) and offline `.ico` generation (`examples/gen_ico.rs`).

/// Generates an RGBA8 bitmap of size `size x size` representing the YouTube Music icon.
pub fn generate_icon_rgba(size: u32) -> Vec<u8> {
    assert!(size > 0, "icon size must be positive");

    const SAMPLES: u32 = 4;
    let total_samples = (SAMPLES * SAMPLES) as f32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];

    // Normalized coordinate space: [-1.0, 1.0] in both axes.
    let outer_radius = 0.94_f32;
    let ring_outer = 0.62_f32;
    let ring_inner = 0.52_f32;

    // Play triangle vertices (optically centered slightly to the right).
    let tri_a = (-0.17_f32, -0.30_f32);
    let tri_b = (-0.17_f32, 0.30_f32);
    let tri_c = (0.35_f32, 0.0_f32);

    // Base YouTube Music red (#FF0033) with a subtle vertical depth sheen.
    for y in 0..size {
        for x in 0..size {
            let mut r_acc = 0.0_f32;
            let mut g_acc = 0.0_f32;
            let mut b_acc = 0.0_f32;
            let mut a_acc = 0.0_f32;

            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let fx = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let fy = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let nx = fx * 2.0 - 1.0;
                    let ny = fy * 2.0 - 1.0;

                    let dist = (nx * nx + ny * ny).sqrt();
                    if dist <= outer_radius {
                        let in_ring = dist >= ring_inner && dist <= ring_outer;
                        let in_triangle = point_in_triangle((nx, ny), tri_a, tri_b, tri_c);

                        if in_ring || in_triangle {
                            r_acc += 255.0;
                            g_acc += 255.0;
                            b_acc += 255.0;
                            a_acc += 255.0;
                        } else {
                            // Subtle top-to-bottom gradient around YouTube Music red (#FF1744 -> #D50028)
                            let t = (ny * 0.5 + 0.5).clamp(0.0, 1.0);
                            let red = 255.0 - t * 28.0;
                            let green = 12.0 * (1.0 - t);
                            let blue = 48.0 - t * 14.0;
                            r_acc += red;
                            g_acc += green;
                            b_acc += blue;
                            a_acc += 255.0;
                        }
                    }
                }
            }

            let idx = ((y * size + x) * 4) as usize;
            let alpha = (a_acc / total_samples).round().clamp(0.0, 255.0) as u8;
            if alpha > 0 {
                // Convert premultiplied accumulator back to straight RGBA.
                let inv_alpha = 255.0 / (a_acc / total_samples);
                rgba[idx] = ((r_acc / total_samples) * inv_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                rgba[idx + 1] = ((g_acc / total_samples) * inv_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                rgba[idx + 2] = ((b_acc / total_samples) * inv_alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                rgba[idx + 3] = alpha;
            }
        }
    }

    rgba
}

/// Encodes one or more square icon sizes (1..=256) into a valid multi-resolution
/// Windows `.ico` file using 32-bit BGRA DIB entries + 1-bpp AND masks.
#[allow(dead_code)]
pub fn encode_ico(sizes: &[u32]) -> Vec<u8> {
    assert!(!sizes.is_empty(), "ICO must contain at least one size");

    let mut images: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
    for &size in sizes {
        assert!(
            (1..=256).contains(&size),
            "ICO dimensions must be in 1..=256, got {size}"
        );
        let rgba = generate_icon_rgba(size);
        let dib = encode_ico_dib_entry(size, &rgba);
        images.push((size, dib));
    }

    let count = images.len() as u16;
    let mut out = Vec::new();

    // ICONDIR header (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    out.extend_from_slice(&count.to_le_bytes());

    let mut data_offset = 6u32 + (images.len() as u32) * 16;

    // ICONDIRENTRY table (16 bytes per image)
    for (size, dib) in &images {
        let dim_byte = if *size == 256 { 0u8 } else { *size as u8 };
        out.push(dim_byte); // width
        out.push(dim_byte); // height
        out.push(0); // color palette count
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // color planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        out.extend_from_slice(&data_offset.to_le_bytes());
        data_offset += dib.len() as u32;
    }

    // Image DIB payloads
    for (_, dib) in images {
        out.extend_from_slice(&dib);
    }

    out
}

#[allow(dead_code)]
fn encode_ico_dib_entry(size: u32, rgba: &[u8]) -> Vec<u8> {
    let xor_len = (size * size * 4) as usize;
    let mask_row_bytes = size.div_ceil(32) as usize * 4;
    let and_len = mask_row_bytes * size as usize;

    let mut dib = Vec::with_capacity(40 + xor_len + and_len);

    // BITMAPINFOHEADER (40 bytes)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // XOR bitmap: bottom-up BGRA
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let a = rgba[idx + 3];
            dib.push(b);
            dib.push(g);
            dib.push(r);
            dib.push(a);
        }
    }

    // AND mask: bottom-up 1bpp, padded to 32-bit boundary per row (1 = transparent)
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_row_bytes];
        for x in 0..size {
            let alpha = rgba[((y * size + x) * 4 + 3) as usize];
            if alpha == 0 {
                row[(x / 8) as usize] |= 1u8 << (7 - (x % 8));
            }
        }
        dib.extend_from_slice(&row);
    }

    dib
}

fn point_in_triangle(p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let d1 = edge_sign(p, a, b);
    let d2 = edge_sign(p, b, c);
    let d3 = edge_sign(p, c, a);

    let has_neg = (d1 < 0.0) || (d2 < 0.0) || (d3 < 0.0);
    let has_pos = (d1 > 0.0) || (d2 > 0.0) || (d3 > 0.0);

    !(has_neg && has_pos)
}

#[inline]
fn edge_sign(p1: (f32, f32), p2: (f32, f32), p3: (f32, f32)) -> f32 {
    (p1.0 - p3.0) * (p2.1 - p3.1) - (p2.0 - p3.0) * (p1.1 - p3.1)
}

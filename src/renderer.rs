use crate::config::FitMode;
use image::imageops::{self, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::path::Path;

/// Cap loaded texture size on the longest edge (supports native 4K displays without upscaling
/// while preventing 24MP+ photos from wasting VRAM or startup time).
const MAX_TEXTURE_EDGE: u32 = 4096;
/// Cap working resolution when pre-blurring (blurred images have no detail above 1600px).
const MAX_BLUR_EDGE: u32 = 1600;

/// Premultiplied 32-bit BGRA texture uploaded once to Direct2D (`DXGI_FORMAT_B8G8R8A8_UNORM`).
#[derive(Debug, Clone)]
pub struct PreparedImage {
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub pbgra: Vec<u8>,
}

impl PreparedImage {
    pub fn load_and_prepare(
        path: &Path,
        blur_radius: u32,
        generation: u64,
    ) -> Result<Self, String> {
        let reader = ImageReader::open(path)
            .map_err(|e| format!("could not open image {}: {e}", path.display()))?
            .with_guessed_format()
            .map_err(|e| format!("could not detect format for {}: {e}", path.display()))?;

        let mut decoder = reader
            .into_decoder()
            .map_err(|e| format!("could not initialize decoder for {}: {e}", path.display()))?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);

        let mut dynamic = DynamicImage::from_decoder(decoder)
            .map_err(|e| format!("could not decode image {}: {e}", path.display()))?;
        dynamic.apply_orientation(orientation);

        let mut source = dynamic.to_rgba8();
        if source.width() == 0 || source.height() == 0 {
            return Err(format!("image {} has zero dimensions", path.display()));
        }

        let max_edge = if blur_radius > 0 {
            MAX_BLUR_EDGE
        } else {
            MAX_TEXTURE_EDGE
        };

        let longest = source.width().max(source.height());
        let mut effective_blur = blur_radius;
        if longest > max_edge {
            let scale = max_edge as f64 / longest as f64;
            let new_w = ((source.width() as f64 * scale).round() as u32).max(1);
            let new_h = ((source.height() as f64 * scale).round() as u32).max(1);
            source = downsample_antialiased(&source, new_w, new_h);
            if blur_radius > 0 {
                effective_blur = ((blur_radius as f64 * scale).round() as u32).max(1);
            }
        }

        let width = source.width();
        let height = source.height();
        // Premultiply alpha BEFORE blurring so transparent pixels never bleed dark or colored halos.
        let mut pbgra = rgba_to_premultiplied_bgra(&source);
        if effective_blur > 0 {
            box_blur_3pass(&mut pbgra, width as usize, height as usize, effective_blur);
        }

        Ok(Self {
            generation,
            width,
            height,
            pbgra,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawLayout {
    pub src: RectF,
    pub dst: RectF,
}

/// Computes Direct2D source and destination rectangles for GPU `DrawBitmap`.
pub fn compute_draw_layout(
    img_w: f32,
    img_h: f32,
    target_w: f32,
    target_h: f32,
    mode: FitMode,
) -> DrawLayout {
    let iw = img_w.max(1.0);
    let ih = img_h.max(1.0);
    let tw = target_w.max(1.0);
    let th = target_h.max(1.0);

    let full_src = RectF {
        left: 0.0,
        top: 0.0,
        right: iw,
        bottom: ih,
    };
    let full_dst = RectF {
        left: 0.0,
        top: 0.0,
        right: tw,
        bottom: th,
    };

    match mode {
        FitMode::Fill => DrawLayout {
            src: full_src,
            dst: full_dst,
        },
        FitMode::Cover => {
            let src_aspect = iw / ih;
            let dst_aspect = tw / th;
            let src = if src_aspect > dst_aspect {
                let crop_w = (ih * dst_aspect).clamp(1.0, iw);
                let x = (iw - crop_w) * 0.5;
                RectF {
                    left: x,
                    top: 0.0,
                    right: x + crop_w,
                    bottom: ih,
                }
            } else {
                let crop_h = (iw / dst_aspect).clamp(1.0, ih);
                let y = (ih - crop_h) * 0.5;
                RectF {
                    left: 0.0,
                    top: y,
                    right: iw,
                    bottom: y + crop_h,
                }
            };
            DrawLayout { src, dst: full_dst }
        }
        FitMode::Contain => {
            let scale = (tw / iw).min(th / ih);
            let draw_w = (iw * scale).clamp(1.0, tw);
            let draw_h = (ih * scale).clamp(1.0, th);
            let x = (tw - draw_w) * 0.5;
            let y = (th - draw_h) * 0.5;
            DrawLayout {
                src: full_src,
                dst: RectF {
                    left: x,
                    top: y,
                    right: x + draw_w,
                    bottom: y + draw_h,
                },
            }
        }
        FitMode::Center => {
            let copy_w = iw.min(tw);
            let copy_h = ih.min(th);
            let sx = (iw - copy_w) * 0.5;
            let sy = (ih - copy_h) * 0.5;
            let dx = (tw - copy_w) * 0.5;
            let dy = (th - copy_h) * 0.5;
            DrawLayout {
                src: RectF {
                    left: sx,
                    top: sy,
                    right: sx + copy_w,
                    bottom: sy + copy_h,
                },
                dst: RectF {
                    left: dx,
                    top: dy,
                    right: dx + copy_w,
                    bottom: dy + copy_h,
                },
            }
        }
    }
}

/// Antialiased triangle-filtered resizer (kernel scales with downscale ratio to prevent aliasing).
fn downsample_antialiased(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    imageops::resize(src, dst_w.max(1), dst_h.max(1), FilterType::Triangle)
}

fn rgba_to_premultiplied_bgra(img: &RgbaImage) -> Vec<u8> {
    let raw = img.as_raw();
    let mut out = vec![0u8; raw.len()];
    for (src, dst) in raw
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 255 {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        } else if a == 0 {
            dst[0] = 0;
            dst[1] = 0;
            dst[2] = 0;
            dst[3] = 0;
        } else {
            let a16 = a as u16;
            dst[0] = ((src[2] as u16 * a16 + 127) / 255) as u8;
            dst[1] = ((src[1] as u16 * a16 + 127) / 255) as u8;
            dst[2] = ((src[0] as u16 * a16 + 127) / 255) as u8;
            dst[3] = a;
        }
    }
    out
}

fn box_blur_3pass(buf: &mut [u8], w: usize, h: usize, radius: u32) {
    let r = radius as usize;
    if w <= 1 || h <= 1 || r == 0 || buf.len() < w * h * 4 {
        return;
    }

    let mut scratch = vec![0u8; w * h * 4];

    for _ in 0..3 {
        box_blur_horizontal(buf, &mut scratch, w, h, r);
        box_blur_vertical(&scratch, buf, w, h, r);
    }
}

fn box_blur_horizontal(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let diameter = (2 * r + 1) as u32;
    let last_x = w - 1;

    for y in 0..h {
        let row = y * w * 4;
        let mut acc = [0u32; 4];

        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, last_x as isize) as usize;
            let idx = row + sx * 4;
            for c in 0..4 {
                acc[c] += src[idx + c] as u32;
            }
        }

        for x in 0..w {
            let out_idx = row + x * 4;
            for c in 0..4 {
                dst[out_idx + c] = ((acc[c] + diameter / 2) / diameter) as u8;
            }

            let remove_x = (x as isize - r as isize).clamp(0, last_x as isize) as usize;
            let add_x = (x as isize + r as isize + 1).clamp(0, last_x as isize) as usize;
            let rem_idx = row + remove_x * 4;
            let add_idx = row + add_x * 4;
            for c in 0..4 {
                acc[c] = acc[c] + src[add_idx + c] as u32 - src[rem_idx + c] as u32;
            }
        }
    }
}

fn box_blur_vertical(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let diameter = (2 * r + 1) as u32;
    let last_y = h - 1;
    let stride = w * 4;

    for x in 0..w {
        let col = x * 4;
        let mut acc = [0u32; 4];

        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, last_y as isize) as usize;
            let idx = sy * stride + col;
            for c in 0..4 {
                acc[c] += src[idx + c] as u32;
            }
        }

        for y in 0..h {
            let out_idx = y * stride + col;
            for c in 0..4 {
                dst[out_idx + c] = ((acc[c] + diameter / 2) / diameter) as u8;
            }

            let remove_y = (y as isize - r as isize).clamp(0, last_y as isize) as usize;
            let add_y = (y as isize + r as isize + 1).clamp(0, last_y as isize) as usize;
            let rem_idx = remove_y * stride + col;
            let add_idx = add_y * stride + col;
            for c in 0..4 {
                acc[c] = acc[c] + src[add_idx + c] as u32 - src[rem_idx + c] as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_layout_crops_centered_aspect() {
        let layout = compute_draw_layout(200.0, 100.0, 100.0, 100.0, FitMode::Cover);
        assert_eq!(
            layout.src,
            RectF {
                left: 50.0,
                top: 0.0,
                right: 150.0,
                bottom: 100.0
            }
        );
        assert_eq!(
            layout.dst,
            RectF {
                left: 0.0,
                top: 0.0,
                right: 100.0,
                bottom: 100.0
            }
        );
    }

    #[test]
    fn contain_layout_centers_letterboxed_dest() {
        let layout = compute_draw_layout(200.0, 100.0, 100.0, 100.0, FitMode::Contain);
        assert_eq!(
            layout.dst,
            RectF {
                left: 0.0,
                top: 25.0,
                right: 100.0,
                bottom: 75.0
            }
        );
    }

    #[test]
    fn center_layout_clips_or_pads_1_to_1() {
        let layout = compute_draw_layout(300.0, 100.0, 200.0, 200.0, FitMode::Center);
        assert_eq!(
            layout.src,
            RectF {
                left: 50.0,
                top: 0.0,
                right: 250.0,
                bottom: 100.0
            }
        );
        assert_eq!(
            layout.dst,
            RectF {
                left: 0.0,
                top: 50.0,
                right: 200.0,
                bottom: 150.0
            }
        );
    }

    #[test]
    fn antialiased_downsample_preserves_solid_color() {
        let src = RgbaImage::from_pixel(16, 10, image::Rgba([30, 120, 210, 255]));
        let resized = downsample_antialiased(&src, 7, 5);
        assert_eq!(resized.width(), 7);
        assert_eq!(resized.height(), 5);
        assert_eq!(resized.get_pixel(3, 2).0, [30, 120, 210, 255]);
    }

    #[test]
    fn premultiplied_bgra_swaps_channels_and_premultiplies_alpha() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([200, 100, 50, 255]));
        img.put_pixel(1, 0, image::Rgba([200, 100, 50, 128]));

        let pbgra = rgba_to_premultiplied_bgra(&img);
        assert_eq!(&pbgra[0..4], &[50, 100, 200, 255]);
        assert!((pbgra[4] as i32 - 25).abs() <= 1);
        assert!((pbgra[5] as i32 - 50).abs() <= 1);
        assert!((pbgra[6] as i32 - 100).abs() <= 1);
        assert_eq!(pbgra[7], 128);
    }

    #[test]
    fn blur_preserves_uniform_and_smooths_edge() {
        let uniform = RgbaImage::from_pixel(16, 16, image::Rgba([40, 120, 200, 255]));
        let mut uniform_bgra = rgba_to_premultiplied_bgra(&uniform);
        box_blur_3pass(&mut uniform_bgra, 16, 16, 3);
        let center = (8 * 16 + 8) * 4;
        assert_eq!(&uniform_bgra[center..center + 4], &[200, 120, 40, 255]);

        let mut split = RgbaImage::new(20, 10);
        for y in 0..10 {
            for x in 0..20 {
                let v = if x < 10 { 0 } else { 255 };
                split.put_pixel(x, y, image::Rgba([v, v, v, 255]));
            }
        }
        let mut split_bgra = rgba_to_premultiplied_bgra(&split);
        box_blur_3pass(&mut split_bgra, 20, 10, 3);
        let mid = split_bgra[(5 * 20 + 10) * 4];
        assert!(
            mid > 60 && mid < 200,
            "expected smoothed boundary, got {mid}"
        );
    }

    #[test]
    fn premultiplied_blur_prevents_transparent_color_bleed() {
        // Left half: opaque red; Right half: fully transparent bright green.
        // Blurring in premultiplied BGRA must never bleed green into the edge.
        let mut img = RgbaImage::new(20, 10);
        for y in 0..10 {
            for x in 0..20 {
                if x < 10 {
                    img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
                } else {
                    img.put_pixel(x, y, image::Rgba([0, 255, 0, 0]));
                }
            }
        }

        let mut pbgra = rgba_to_premultiplied_bgra(&img);
        box_blur_3pass(&mut pbgra, 20, 10, 3);

        for px in pbgra.as_chunks::<4>().0 {
            assert_eq!(px[0], 0, "unexpected blue channel bleed");
            assert_eq!(px[1], 0, "unexpected green halo from transparent pixels");
            // In premultiplied space, red must equal alpha everywhere here.
            assert_eq!(px[2], px[3], "premultiplied red should match alpha");
        }
    }
}

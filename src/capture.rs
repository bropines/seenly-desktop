use crate::config::{apply_dictionaries, Dictionary, ScreenRegion};
use chrome_lens_ocr::Page;
use image::{imageops, Rgba, RgbaImage};

#[derive(Clone, Debug)]
pub struct OverlayBlock {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub line_count: usize,
    pub text: String,
}

pub struct CollageSlice {
    pub collage_y: u32,
    pub collage_h: u32,
    pub orig_x: u32,
    pub orig_y: u32,
    pub orig_w: u32,
    pub orig_h: u32,
}

pub struct CollagePayload {
    pub png_bytes: Vec<u8>,
    pub collage_w: u32,
    pub collage_h: u32,
    pub full_w: u32,
    pub full_h: u32,
    pub slices: Vec<CollageSlice>,
}

#[cfg(windows)]
pub unsafe fn capture_screen_rgba() -> Result<(RgbaImage, u32, u32), String> {
    use image::ImageBuffer;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    let width = GetSystemMetrics(SM_CXSCREEN);
    let height = GetSystemMetrics(SM_CYSCREEN);
    if width <= 0 || height <= 0 {
        return Err("Некорректное разрешение экрана".into());
    }

    let hdc_screen = GetDC(HWND::default());
    if hdc_screen.is_invalid() {
        return Err("GetDC failed".into());
    }
    let hdc_mem = CreateCompatibleDC(hdc_screen);
    let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
    let old = SelectObject(hdc_mem, hbm);

    let ok = BitBlt(hdc_mem, 0, 0, width, height, hdc_screen, 0, 0, SRCCOPY);
    SelectObject(hdc_mem, old);

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    if ok.is_ok() {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;

        GetDIBits(
            hdc_mem,
            hbm,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
    }

    let _ = DeleteObject(hbm);
    let _ = DeleteDC(hdc_mem);
    ReleaseDC(HWND::default(), hdc_screen);

    if ok.is_err() {
        return Err("BitBlt failed".into());
    }

    for chunk in pixels.chunks_exact_mut(4) {
        chunk.swap(0, 2);
        chunk[3] = 255;
    }

    let img: RgbaImage = ImageBuffer::from_raw(width as u32, height as u32, pixels)
        .ok_or_else(|| "ImageBuffer failed".to_string())?;
    Ok((img, width as u32, height as u32))
}

#[cfg(not(windows))]
pub unsafe fn capture_screen_rgba() -> Result<(RgbaImage, u32, u32), String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("xcap error: {e}"))?;
    let primary = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| "Монитор не найден".to_string())?;
    let img = primary
        .capture_image()
        .map_err(|e| format!("Ошибка захвата экрана: {e}"))?;
    let w = img.width();
    let h = img.height();
    Ok((img, w, h))
}

pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut png_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png_bytes);
    img.write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png_bytes)
}

pub fn build_regions_collage(
    full: &RgbaImage,
    full_w: u32,
    full_h: u32,
    regions: &[ScreenRegion],
) -> Result<CollagePayload, String> {
    const PAD: u32 = 20;
    let mut valid_crops: Vec<(u32, u32, u32, u32, RgbaImage)> = Vec::new();
    let mut max_w = 0u32;
    let mut total_h = PAD;

    for r in regions {
        if !r.enabled || r.w <= 4 || r.h <= 4 {
            continue;
        }
        let x = (r.x.max(0) as u32).min(full_w.saturating_sub(1));
        let y = (r.y.max(0) as u32).min(full_h.saturating_sub(1));
        let w = (r.w as u32).min(full_w - x);
        let h = (r.h as u32).min(full_h - y);
        if w <= 4 || h <= 4 {
            continue;
        }
        let sub = imageops::crop_imm(full, x, y, w, h).to_image();
        max_w = max_w.max(w);
        total_h += h + PAD;
        valid_crops.push((x, y, w, h, sub));
    }

    if valid_crops.is_empty() {
        return Err("Нет активных мини-областей".into());
    }

    let collage_w = max_w + PAD * 2;
    let mut canvas = RgbaImage::from_pixel(collage_w, total_h, Rgba([14, 16, 22, 255]));
    let mut slices = Vec::with_capacity(valid_crops.len());
    let mut cur_y = PAD;

    for (ox, oy, ow, oh, crop) in valid_crops {
        imageops::overlay(&mut canvas, &crop, PAD as i64, cur_y as i64);
        slices.push(CollageSlice {
            collage_y: cur_y,
            collage_h: oh,
            orig_x: ox,
            orig_y: oy,
            orig_w: ow,
            orig_h: oh,
        });
        cur_y += oh + PAD;
    }

    let png_bytes = encode_png(&canvas)?;
    Ok(CollagePayload {
        png_bytes,
        collage_w,
        collage_h: total_h,
        full_w,
        full_h,
        slices,
    })
}

fn has_letters(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic())
}

pub fn map_page_to_blocks(
    page: &Page,
    collage: Option<&CollagePayload>,
    dicts: &[Dictionary],
) -> Vec<OverlayBlock> {
    let mut out = Vec::new();
    for p in &page.paragraphs {
        let Some(tr) = &p.translation else {
            continue;
        };
        let text = apply_dictionaries(tr.text.trim(), dicts);
        if text.is_empty() || !has_letters(&text) {
            continue;
        }

        let mut min_x = 1.0_f32;
        let mut min_y = 1.0_f32;
        let mut max_x = 0.0_f32;
        let mut max_y = 0.0_f32;
        let mut valid = false;

        for line in &p.lines {
            if let Some(g) = &line.geometry {
                valid = true;
                min_x = min_x.min(g.center_x - g.width * 0.5);
                min_y = min_y.min(g.center_y - g.height * 0.5);
                max_x = max_x.max(g.center_x + g.width * 0.5);
                max_y = max_y.max(g.center_y + g.height * 0.5);
            }
        }
        if !valid {
            if let Some(g) = &p.geometry {
                min_x = g.center_x - g.width * 0.5;
                min_y = g.center_y - g.height * 0.5;
                max_x = g.center_x + g.width * 0.5;
                max_y = g.center_y + g.height * 0.5;
                valid = true;
            }
        }
        if !valid {
            continue;
        }

        let (x, y, w, h) = if let Some(col) = collage {
            const PAD: f32 = 20.0;
            let cx = ((min_x + max_x) * 0.5) * col.collage_w as f32;
            let cy = ((min_y + max_y) * 0.5) * col.collage_h as f32;

            let matched = col.slices.iter().find(|s| {
                cy >= (s.collage_y as f32 - 8.0) && cy <= (s.collage_y + s.collage_h) as f32 + 8.0
            });
            let Some(s) = matched else {
                continue;
            };

            let px_x = (min_x * col.collage_w as f32 - PAD).max(0.0);
            let px_y = (min_y * col.collage_h as f32 - s.collage_y as f32).max(0.0);
            let px_w = ((max_x - min_x) * col.collage_w as f32).clamp(20.0, s.orig_w as f32);
            let px_h = ((max_y - min_y) * col.collage_h as f32).clamp(14.0, s.orig_h as f32);

            let _ = cx;
            (
                (s.orig_x as f32 + px_x) / col.full_w as f32,
                (s.orig_y as f32 + px_y) / col.full_h as f32,
                px_w / col.full_w as f32,
                px_h / col.full_h as f32,
            )
        } else {
            let x = min_x.clamp(0.0, 0.99);
            let y = min_y.clamp(0.0, 0.99);
            let w = (max_x - min_x).max(0.01).min(1.0 - x);
            let h = (max_y - min_y).max(0.01).min(1.0 - y);
            (x, y, w, h)
        };

        out.push(OverlayBlock {
            x,
            y,
            w,
            h,
            line_count: p.lines.len().max(1),
            text,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrome_lens_ocr::{CoordinateType, GeometryData, Line, Paragraph, Translation};

    #[test]
    fn test_collage_build_and_coordinate_mapping() {
        let full = RgbaImage::new(1920, 1080);
        let regions = vec![
            ScreenRegion {
                name: "r1".into(),
                enabled: true,
                x: 100,
                y: 800,
                w: 800,
                h: 120,
            },
            ScreenRegion {
                name: "disabled".into(),
                enabled: false,
                x: 0,
                y: 0,
                w: 200,
                h: 200,
            },
            ScreenRegion {
                name: "r2".into(),
                enabled: true,
                x: 200,
                y: 100,
                w: 400,
                h: 80,
            },
        ];

        let col = build_regions_collage(&full, 1920, 1080, &regions).unwrap();
        assert_eq!(col.slices.len(), 2);
        assert_eq!(col.collage_w, 840);
        assert_eq!(col.collage_h, 20 + 120 + 20 + 80 + 20);

        // Paragraph centered inside slice 2 (orig_y=100, collage_y=160, h=80)
        let cy_norm = (160.0 + 40.0) / col.collage_h as f32;
        let cx_norm = (20.0 + 100.0) / col.collage_w as f32;
        let w_norm = 100.0 / col.collage_w as f32;
        let h_norm = 20.0 / col.collage_h as f32;

        let page = Page {
            full_text: String::new(),
            language: None,
            translation: None,
            image_width: col.collage_w as i32,
            image_height: col.collage_h as i32,
            paragraphs: vec![Paragraph {
                text: "Hello".into(),
                language: None,
                lines: vec![Line {
                    text: "Hello".into(),
                    words: vec![],
                    geometry: Some(GeometryData {
                        center_x: cx_norm,
                        center_y: cy_norm,
                        width: w_norm,
                        height: h_norm,
                        rotation_z: 0.0,
                        angle_deg: 0.0,
                        coordinate_type: CoordinateType::Normalized,
                    }),
                    translation: Some("Привет".into()),
                }],
                geometry: None,
                translation: Some(Translation {
                    text: "Привет".into(),
                    source_language: None,
                    target_language: None,
                }),
            }],
        };

        let blocks = map_page_to_blocks(&page, Some(&col), &[]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "Привет");
        assert!((blocks[0].x * 1920.0 - 250.0).abs() < 2.0);
        assert!((blocks[0].y * 1080.0 - 130.0).abs() < 2.0);
    }
}

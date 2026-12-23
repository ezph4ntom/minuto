//! Draws a widget with Direct2D and puts it on its layered window. Everything is released afterwards.

use crate::measure::Shown;
use crate::skin::{self, Align, Calendar, Color, Font, Meter, Skin, Text};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{HSTRING, Result, w};

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `opacity` fades the whole widget, from 0 to 255.
pub fn draw(hwnd: HWND, at: POINT, skin: &Skin, shown: &[Shown], opacity: u8) -> Result<()> {
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: skin.width,
                biHeight: -skin.height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut std::ptr::null_mut(), None, 0)?;
        let old = SelectObject(dc, bitmap.into());

        let result = paint(dc, skin, shown).and_then(|()| {
            let size = SIZE { cx: skin.width, cy: skin.height };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: opacity,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let origin = POINT::default();
            let (at, size, origin, blend) = (Some(&at as _), Some(&size as _), Some(&origin as _), Some(&blend as _));
            UpdateLayeredWindow(hwnd, None, at, size, Some(dc), origin, COLORREF(0), blend, ULW_ALPHA)
        });

        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        result
    }
}

unsafe fn paint(dc: HDC, skin: &Skin, shown: &[Shown]) -> Result<()> {
    unsafe {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, // no GPU driver in the process
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0, // one unit is one physical pixel
            dpiY: 96.0,
            ..Default::default()
        })?;
        target.BindDC(dc, &RECT { left: 0, top: 0, right: skin.width, bottom: skin.height })?;
        target.BeginDraw();
        target.Clear(None);
        let pen = Pen { target: &target, dwrite: &dwrite };
        for (meter, shown) in skin.meters.iter().zip(shown) {
            match (meter, shown) {
                (Meter::Image { area, color }, _) => pen.rectangle(*area, color, 0.0)?,
                (Meter::Bar { area: [x, y, w, h], color, back, .. }, Shown::Fill(fill)) => {
                    pen.rectangle([*x, *y, *w, *h], back, h / 2.0)?;
                    if *fill > 0.0 {
                        pen.rectangle([*x, *y, w * fill, *h], color, (h / 2.0).min(w * fill / 2.0))?;
                    }
                }
                (Meter::Text(t), Shown::Text(text)) if t.glass => pen.glass(&d2d, t, text)?,
                (Meter::Text(t), Shown::Text(text)) => {
                    let format = pen.format(&t.font)?;
                    pen.write(&format, &t.font, t.font.color, (t.x, t.y), t.align, t.matrix, text)?;
                }
                (Meter::Calendar(c), &Shown::Month { year, month, today, weekday }) => {
                    pen.calendar(c, year, month, today, weekday)?
                }
                _ => {}
            }
        }
        target.EndDraw(None, None)
    }
}

struct Pen<'a> {
    target: &'a ID2D1DCRenderTarget,
    dwrite: &'a IDWriteFactory,
}

impl Pen<'_> {
    unsafe fn brush(&self, &[r, g, b, a]: &Color) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None) }
    }

    unsafe fn rectangle(&self, [x, y, w, h]: [f32; 4], color: &Color, radius: f32) -> Result<()> {
        unsafe {
            let rect = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h };
            let brush = self.brush(color)?;
            if radius > 0.0 {
                self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius }, &brush);
            } else {
                self.target.FillRectangle(&rect, &brush);
            }
            Ok(())
        }
    }

    unsafe fn format(&self, font: &Font) -> Result<IDWriteTextFormat> {
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(&font.face),
                None,
                DWRITE_FONT_WEIGHT(font.weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size * 96.0 / 72.0, // points to pixels
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok(format)
        }
    }

    /// Writes `text` with its left edge, centre or right edge at x, and its middle at y.
    #[allow(clippy::too_many_arguments)]
    unsafe fn write(
        &self,
        format: &IDWriteTextFormat,
        font: &Font,
        color: Color,
        (x, y): (f32, f32),
        align: Align,
        matrix: [f32; 6],
        text: &str,
    ) -> Result<()> {
        unsafe {
            format.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            let text: Vec<u16> = text.encode_utf16().collect();
            // A box of zero width, so the text starts, is centred or ends at its origin.
            let layout = self.dwrite.CreateTextLayout(&text, format, 0.0, 0.0)?;
            let mut size = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut size)?;

            // Centred text sits in a box of whole pixels. All text is drawn slightly above its middle.
            // Both rules were measured against a reference image of the clock's two texts.
            let em = font.size * 96.0 / 72.0;
            let (width, height) = (size.width.ceil(), size.height.ceil());
            let x = if align == Align::Center { x - (width / 2.0).floor() + width / 2.0 } else { x };
            let y = y - (height / 2.0).floor() - (em * 0.058).round();

            let mode = if font.antialias { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE } else { D2D1_TEXT_ANTIALIAS_MODE_ALIASED };
            self.target.SetTextAntialiasMode(mode);
            // Move the text to (x, y), then apply the matrix. Same layout as Matrix3x2.
            let [a, b, c, d, dx, dy] = matrix;
            let placed = [a, b, c, d, x * a + y * c + dx, x * b + y * d + dy];
            self.target.SetTransform(&placed as *const [f32; 6] as *const _);
            let brush = self.brush(&color)?;
            self.target.DrawTextLayout(Default::default(), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            self.target.SetTransform(&IDENTITY as *const [f32; 6] as *const _);
            Ok(())
        }
    }

    /// Writes see-through text with a bright edge, like glass. The colour's opacity is the glass's.
    /// It is drawn from the outlines of the letters, with the middle of its digits exactly at y.
    unsafe fn glass(&self, d2d: &ID2D1Factory, t: &Text, text: &str) -> Result<()> {
        unsafe {
            let face = self.face(&t.font)?;
            let mut design = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut design);
            let em = t.font.size * 96.0 / 72.0;
            let scale = em / design.designUnitsPerEm as f32;

            // The digit 0 is added to measure how tall digits are.
            let chars: Vec<u32> = text.chars().chain(['0']).map(|c| c as u32).collect();
            let mut glyphs = vec![0u16; chars.len()];
            face.GetGlyphIndices(chars.as_ptr(), chars.len() as u32, glyphs.as_mut_ptr())?;
            let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); chars.len()];
            face.GetDesignGlyphMetrics(glyphs.as_ptr(), glyphs.len() as u32, metrics.as_mut_ptr(), false)?;
            // The top and bottom of the ink, upwards from the baseline.
            let ink = |m: &DWRITE_GLYPH_METRICS| {
                let bottom = m.verticalOriginY - m.advanceHeight as i32 + m.bottomSideBearing;
                ((m.verticalOriginY - m.topSideBearing) as f32 * scale, bottom as f32 * scale)
            };
            let middle = |m| (ink(m).0 + ink(m).1) / 2.0;
            let zero = metrics.pop().unwrap_or_default();
            let advances: Vec<f32> = metrics.iter().map(|m| m.advanceWidth as f32 * scale).collect();
            // A colon sits on the baseline, so it is raised to the middle of the digits.
            let raise = |(c, m): (&u32, _)| if *c == ':' as u32 { middle(&zero) - middle(m) } else { 0.0 };
            let offsets: Vec<DWRITE_GLYPH_OFFSET> = (chars.iter().zip(&metrics))
                .map(|pair| DWRITE_GLYPH_OFFSET { advanceOffset: 0.0, ascenderOffset: raise(pair) })
                .collect();

            let letters = d2d.CreatePathGeometry()?;
            let sink = letters.Open()?;
            let (advance, offset) = (Some(advances.as_ptr()), Some(offsets.as_ptr()));
            face.GetGlyphRunOutline(em, glyphs.as_ptr(), advance, offset, metrics.len() as u32, false, false, &sink)?;
            sink.Close()?;
            // Some fonts build a letter from overlapping parts. Only the outer edge must show.
            let shape = d2d.CreatePathGeometry()?;
            let sink = shape.Open()?;
            letters.Outline(None, 0.05, &sink)?;
            sink.Close()?;

            let width: f32 = advances.iter().sum();
            let x = match t.align {
                Align::Left => t.x,
                Align::Center => t.x - width / 2.0,
                Align::Right => t.x - width,
            };
            let y = t.y + middle(&zero);
            let [a, b, c, d, dx, dy] = t.matrix;
            let placed = [a, b, c, d, x * a + y * c + dx, x * b + y * d + dy];
            self.target.SetTransform(&placed as *const [f32; 6] as *const _);
            let (top, bottom) = ink(&zero);
            let [red, green, blue, alpha] = t.font.color;
            let shade = |[r, g, b]: [f32; 3], stops: [(f32, f32); 3]| {
                let stops = stops.map(|(position, a)| D2D1_GRADIENT_STOP { position, color: D2D1_COLOR_F { r, g, b, a } });
                let stops = self.target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let mut line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();
                (line.startPoint.Y, line.endPoint.Y) = (-top, -bottom);
                self.target.CreateLinearGradientBrush(&line, None, &stops)
            };
            // The more solid the glass, the more even it is.
            let part = |k: f32| alpha * (k + (1.0 - k) * alpha);
            let body = shade([red, green, blue], [(0.0, part(1.0)), (0.55, part(0.6)), (1.0, part(0.8))])?;
            self.target.FillGeometry(&shape, &body, None);
            if alpha < 1.0 {
                // Light from the top left. What a shifted copy of the letters leaves uncovered is a lit
                // edge that gets thinner as it turns away: bright on that side, weaker on the other.
                let light = [red, green, blue].map(|c| c + (1.0 - c) * 0.7);
                for (shift, bright) in [(0.034, 0.07), (0.018, 0.10), (0.007, 0.85), (-0.018, 0.06), (-0.006, 0.5)] {
                    let moved = [1.0, 0.0, 0.0, 1.0, em * shift * 0.8, em * shift];
                    let edge = d2d.CreatePathGeometry()?;
                    let sink = edge.Open()?;
                    let moved = Some(&moved as *const [f32; 6] as *const _);
                    shape.CombineWithGeometry(&shape, D2D1_COMBINE_MODE_EXCLUDE, moved, 0.1, &sink)?;
                    sink.Close()?;
                    let brush = shade(light, [(0.0, bright), (0.5, bright * 0.8), (1.0, bright)])?;
                    self.target.FillGeometry(&edge, &brush, None);
                }
                // A faint line all around keeps the shape readable where no light falls.
                let line = shade(light, [(0.0, 0.3), (0.5, 0.2), (1.0, 0.3)])?;
                self.target.DrawGeometry(&shape, &line, 1.0, None);
            }
            self.target.SetTransform(&IDENTITY as *const [f32; 6] as *const _);
            Ok(())
        }
    }

    /// The font's outlines, or those of Segoe UI if it is not installed.
    unsafe fn face(&self, font: &Font) -> Result<IDWriteFontFace> {
        unsafe {
            let mut fonts = None;
            self.dwrite.GetSystemFontCollection(&mut fonts, false)?;
            let fonts = fonts.ok_or_else(windows::core::Error::empty)?;
            let (mut index, mut exists) = (0, Default::default());
            fonts.FindFamilyName(&HSTRING::from(&font.face), &mut index, &mut exists)?;
            if !exists.as_bool() {
                fonts.FindFamilyName(w!("Segoe UI"), &mut index, &mut exists)?;
            }
            let weight = DWRITE_FONT_WEIGHT(font.weight);
            let family = fonts.GetFontFamily(index)?;
            family.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)?.CreateFontFace()
        }
    }

    /// A row of day names, then the days of the month in weeks, with today on a disc.
    unsafe fn calendar(&self, c: &Calendar, year: i64, month: i64, today: i64, weekday: i64) -> Result<()> {
        unsafe {
            let format = self.format(&c.font)?;
            let (w, h) = c.cell;
            let centre = |cell: i64| (c.x + ((cell % 7) as f32 + 0.5) * w, c.y + ((cell / 7) as f32 + 0.5) * h);
            let [r, g, b, a] = c.font.color;
            for (i, name) in c.days.iter().enumerate() {
                self.write(&format, &c.font, [r, g, b, a * 0.6], centre(i as i64), Align::Center, IDENTITY, name)?;
            }
            let first = (weekday - (today - 1) - c.week_start as i64).rem_euclid(7); // column of the 1st
            for day in 1..=skin::days_in_month(year, month) {
                let (x, y) = centre(7 + first + day - 1);
                let mut color = c.font.color;
                if day == today {
                    let radius = w.min(h) * 0.46;
                    let mut disc = D2D1_ELLIPSE { radiusX: radius, radiusY: radius, ..Default::default() };
                    (disc.point.X, disc.point.Y) = (x, y);
                    self.target.FillEllipse(&disc, &self.brush(&c.today)?);
                    color = c.today_text;
                }
                self.write(&format, &c.font, color, (x, y), Align::Center, IDENTITY, &day.to_string())?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::set;

    /// The pixels of the glass clock at 20:08, as premultiplied blue, green, red and alpha.
    fn clock(choices: &[(&str, &str)]) -> (Skin, Vec<u8>) {
        let mut file = include_str!("../example/Minuto/Relogio/Vidro.ini").to_string();
        for (key, value) in choices {
            file = set(&file, "Variables", key, value);
        }
        let skin = Skin::parse(file.as_bytes()).unwrap();
        let shown = [Shown::Nothing, Shown::Text("Tue Dec 22".into()), Shown::Text("20:08".into())];
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (skin.width, -skin.height);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        unsafe {
            let (dc, mut bits) = (CreateCompatibleDC(None), std::ptr::null_mut());
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bitmap.into());
            paint(dc, &skin, &shown).unwrap();
            let pixels = std::slice::from_raw_parts(bits as *const u8, (skin.width * skin.height * 4) as usize).to_vec();
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            (skin, pixels)
        }
    }
    //DUMP
    #[test]
    fn every_choice_fits() {
        let menu = clock(&[]).0.menu;
        let options = |name: &str| menu.iter().find(|c| c.name == name).unwrap().options.clone();
        for (_, font) in options("Font") {
            for (_, size) in options("Size") {
                let (skin, pixels) = clock(&[("Font", &font), ("Size", &size), ("Weight", "700")]);
                let (w, h) = (skin.width as usize, skin.height as usize);
                // Around the drawing there is only the background, which is nearly invisible.
                let empty = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3] <= 2;
                assert!((0..h).all(|y| empty(3, y) && empty(w - 4, y)), "{font} {size}: too wide");
                assert!((0..w).all(|x| empty(x, 3) && empty(x, h - 4)), "{font} {size}: too tall");
            }
        }
    }

    #[test]
    fn solid_is_solid() {
        let most = |glass| clock(&[("Glass", glass)]).1.chunks(4).filter(|p| p[3] == 255).count();
        assert!(most("255") > 10_000 && most("60") < 1_000);
    }
}

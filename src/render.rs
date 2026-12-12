//! Draws a widget with Direct2D and puts it on its layered window. Everything is released afterwards.

use crate::measure::Shown;
use crate::skin::{self, Align, Calendar, Color, Font, Meter, Skin};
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

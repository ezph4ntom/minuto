//! Draws the skin with Direct2D and puts it on the layered window. Everything is released afterwards.

use crate::skin::{Color, Meter, Skin, Text};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{HSTRING, Result, w};

pub fn draw(hwnd: HWND, at: POINT, skin: &Skin, texts: &[String]) -> Result<()> {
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

        let result = paint(dc, skin, texts).and_then(|()| {
            let size = SIZE { cx: skin.width, cy: skin.height };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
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

unsafe fn paint(dc: HDC, skin: &Skin, texts: &[String]) -> Result<()> {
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
        let mut texts = texts.iter();
        for meter in &skin.meters {
            match meter {
                Meter::Image { w, h, color } => {
                    let area = D2D_RECT_F { left: 0.0, top: 0.0, right: *w, bottom: *h };
                    target.FillRectangle(&area, &brush(&target, color)?);
                }
                Meter::Text(t) => write(&target, &dwrite, t, texts.next().map_or("", |s| s))?,
            }
        }
        target.EndDraw(None, None)
    }
}

unsafe fn write(target: &ID2D1DCRenderTarget, dwrite: &IDWriteFactory, t: &Text, text: &str) -> Result<()> {
    unsafe {
        let em = t.size * 96.0 / 72.0; // points to pixels
        let format = dwrite.CreateTextFormat(
            &HSTRING::from(&t.font),
            None,
            DWRITE_FONT_WEIGHT(t.weight),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            em,
            w!("en-us"),
        )?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        // A box of zero width, so the text is centred on its origin.
        let layout = dwrite.CreateTextLayout(&text, &format, 0.0, 0.0)?;
        let mut size = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut size)?;

        // The text is centred in a box of whole pixels and drawn slightly above its middle.
        // Both rules were measured against a reference image of the two example texts.
        let (width, height) = (size.width.ceil(), size.height.ceil());
        let x = t.x - (width / 2.0).floor() + width / 2.0;
        let y = t.y - (height / 2.0).floor() - (em * 0.058).round();

        let mode = if t.antialias { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE } else { D2D1_TEXT_ANTIALIAS_MODE_ALIASED };
        target.SetTextAntialiasMode(mode);
        // Move the text to (x, y), then apply the skin's matrix. Same layout as Matrix3x2.
        let [a, b, c, d, dx, dy] = t.matrix;
        let placed = [a, b, c, d, x * a + y * c + dx, x * b + y * d + dy];
        target.SetTransform(&placed as *const [f32; 6] as *const _);
        let brush = brush(target, &t.color)?;
        target.DrawTextLayout(Default::default(), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        target.SetTransform(&[1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0] as *const [f32; 6] as *const _);
        Ok(())
    }
}

unsafe fn brush(target: &ID2D1DCRenderTarget, &[r, g, b, a]: &Color) -> Result<ID2D1SolidColorBrush> {
    unsafe { target.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None) }
}

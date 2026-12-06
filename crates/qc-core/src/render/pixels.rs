//! `CpuImage` ↔ tiny-skia 픽스맵 사이의 다리.
//!
//! X11 표면 코드에 같이 있었는데, Windows 쪽 편집기도 똑같이 필요해서
//! 떼어 냈다. 순수한 바이트 변환이라 플랫폼과 아무 상관이 없다.

use tiny_skia::{Pixmap, PremultipliedColorU8};

use crate::image::CpuImage;
/// 캡처 이미지를 tiny-skia 픽스맵으로. 캡처 결과는 알파가 전부 255라
/// 알파 곱셈 변환이 사실상 항등이다 — 그래서 그냥 옮겨 담으면 된다.
pub fn image_to_pixmap(image: &CpuImage) -> Option<Pixmap> {
    let mut p = Pixmap::new(image.width, image.height)?;
    let dst = p.pixels_mut();
    for y in 0..image.height as usize {
        let row = image.row(y as u32);
        for x in 0..image.width as usize {
            let i = x * 4;
            let (r, g, b, a) = (row[i], row[i + 1], row[i + 2], row[i + 3]);
            dst[y * image.width as usize + x] = premultiply(r, g, b, a);
        }
    }
    Some(p)
}

/// 반대 방향. 편집 결과를 내보낼 때 쓴다. 알파 곱셈을 되돌린다.
pub fn pixmap_to_image(p: &Pixmap) -> CpuImage {
    let mut img = CpuImage::new(p.width(), p.height());
    let src = p.pixels();
    for y in 0..p.height() as usize {
        let row = img.row_mut(y as u32);
        for x in 0..p.width() as usize {
            let px = src[y * p.width() as usize + x];
            let a = px.alpha();
            let d = x * 4;
            if a == 0 {
                row[d] = 0;
                row[d + 1] = 0;
                row[d + 2] = 0;
                row[d + 3] = 0;
            } else if a == 255 {
                row[d] = px.red();
                row[d + 1] = px.green();
                row[d + 2] = px.blue();
                row[d + 3] = 255;
            } else {
                let un = |c: u8| ((c as u32 * 255) / a as u32).min(255) as u8;
                row[d] = un(px.red());
                row[d + 1] = un(px.green());
                row[d + 2] = un(px.blue());
                row[d + 3] = a;
            }
        }
    }
    img
}

#[inline]
pub fn premultiply(r: u8, g: u8, b: u8, a: u8) -> PremultipliedColorU8 {
    if a == 255 {
        return PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
    }
    let m = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
    PremultipliedColorU8::from_rgba(m(r), m(g), m(b), a)
        .unwrap_or_else(|| PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap())
}

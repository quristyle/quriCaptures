//! 이미지를 굽고 되읽는다. Windows 판의 WIC 자리.
//!
//! `image` 크레이트에 PNG/JPEG/BMP/WebP만 켜 두었다. 전부 순수 Rust 구현이라
//! libpng·libjpeg 같은 시스템 라이브러리를 끌어오지 않는다 — 단일 바이너리로
//! 배포하려는 목표가 여기서도 유지된다.

use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder as _};

use crate::image::CpuImage;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg,
    Bmp,
    WebP,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Bmp => "bmp",
            ImageFormat::WebP => "webp",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Bmp => "image/bmp",
            ImageFormat::WebP => "image/webp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ImageFormat::Png => "PNG",
            ImageFormat::Jpeg => "JPEG",
            ImageFormat::Bmp => "BMP",
            ImageFormat::WebP => "WebP",
        }
    }

    pub fn parse(text: &str) -> Option<ImageFormat> {
        match text.trim().to_ascii_lowercase().as_str() {
            "png" => Some(ImageFormat::Png),
            "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
            "bmp" => Some(ImageFormat::Bmp),
            "webp" => Some(ImageFormat::WebP),
            _ => None,
        }
    }

    pub fn all() -> &'static [ImageFormat] {
        &[ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Bmp, ImageFormat::WebP]
    }

    /// 알파 채널을 보존하는 형식인지. JPEG만 못 한다.
    pub fn keeps_alpha(self) -> bool {
        !matches!(self, ImageFormat::Jpeg)
    }
}

/// 메모리로 굽는다. 돌려주는 바이트가 그대로 파일 내용이자 클립보드 내용이다.
pub fn encode(image: &CpuImage, format: ImageFormat, jpeg_quality: u8) -> Result<Vec<u8>, String> {
    if !image.is_valid() {
        return Err("빈 이미지는 저장할 수 없습니다".into());
    }
    // 인코더들은 전부 빈틈 없는 버퍼를 전제한다.
    let mut tight;
    let src: &CpuImage = if image.stride == image.width * 4 {
        image
    } else {
        tight = image.clone();
        tight.compact();
        &tight
    };

    let mut out = Vec::with_capacity((src.width as usize) * (src.height as usize));
    match format {
        ImageFormat::Png => {
            // 기본(Adaptive 필터 + Default 압축)이 화면 캡처에 잘 맞는다.
            // Best로 올리면 1920×1080 한 장에 수백 ms가 더 드는데 파일은
            // 몇 %밖에 안 줄어든다 — 캡처 직후 경로에서는 손해다.
            let encoder = PngEncoder::new_with_quality(
                &mut out,
                CompressionType::Default,
                FilterType::Adaptive,
            );
            encoder
                .write_image(&src.pixels, src.width, src.height, ExtendedColorType::Rgba8)
                .map_err(|e| format!("PNG 인코딩 실패: {e}"))?;
        }
        ImageFormat::Jpeg => {
            // JPEG는 알파가 없다. 흰 바탕에 합성해 내린다 — 투명한 자리가
            // 검게 나오면 캡처 실패처럼 보이기 때문이다.
            let rgb = to_rgb_on_white(src);
            let mut encoder = JpegEncoder::new_with_quality(&mut out, jpeg_quality.clamp(1, 100));
            encoder
                .encode(&rgb, src.width, src.height, ExtendedColorType::Rgb8)
                .map_err(|e| format!("JPEG 인코딩 실패: {e}"))?;
        }
        ImageFormat::Bmp => {
            let mut cursor = Cursor::new(&mut out);
            let mut encoder = image::codecs::bmp::BmpEncoder::new(&mut cursor);
            encoder
                .encode(&src.pixels, src.width, src.height, ExtendedColorType::Rgba8)
                .map_err(|e| format!("BMP 인코딩 실패: {e}"))?;
        }
        ImageFormat::WebP => {
            // image 크레이트의 WebP는 무손실 인코딩만 한다. 화면 캡처는
            // 글자와 평면색이 많아 무손실이 오히려 유리하다.
            let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            encoder
                .write_image(&src.pixels, src.width, src.height, ExtendedColorType::Rgba8)
                .map_err(|e| format!("WebP 인코딩 실패: {e}"))?;
        }
    }
    Ok(out)
}

/// 파일로 굽는다. 중간에 끊겨 반쪽짜리 파일이 남지 않도록 임시 이름으로 쓴
/// 다음 제자리에 옮긴다 — `rename`은 같은 파일시스템 안에서 원자적이다.
pub fn encode_to_file(
    image: &CpuImage,
    path: &Path,
    format: ImageFormat,
    jpeg_quality: u8,
) -> Result<(), String> {
    let bytes = encode(image, format, jpeg_quality)?;
    write_atomic(path, &bytes)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        crate::common::paths::ensure_dir(parent)
            .map_err(|e| format!("폴더를 만들지 못했습니다 ({}): {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!(
        "{}.part",
        path.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    {
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("파일을 만들지 못했습니다 ({}): {e}", tmp.display()))?;
        f.write_all(bytes).map_err(|e| format!("쓰기 실패: {e}"))?;
        f.sync_all().map_err(|e| format!("디스크에 반영하지 못했습니다: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("파일 이름을 정리하지 못했습니다: {e}")
    })
}

/// 파일을 읽어 RGBA 이미지로. 히스토리가 캐시 PNG를 되읽을 때 쓴다.
pub fn decode_file(path: &Path) -> Result<CpuImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("읽지 못했습니다 ({}): {e}", path.display()))?;
    decode(&bytes)
}

pub fn decode(bytes: &[u8]) -> Result<CpuImage, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("이미지를 해석하지 못했습니다: {e}"))?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(CpuImage { pixels: rgba.into_raw(), width, height, stride: width * 4 })
}

fn to_rgb_on_white(src: &CpuImage) -> Vec<u8> {
    let mut out = Vec::with_capacity((src.width as usize) * (src.height as usize) * 3);
    for y in 0..src.height {
        for px in src.row(y).chunks_exact(4) {
            let a = px[3] as u32;
            if a == 255 {
                out.extend_from_slice(&px[..3]);
            } else {
                let blend = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                out.push(blend(px[0]));
                out.push(blend(px[1]));
                out.push(blend(px[2]));
            }
        }
    }
    out
}

/// 긴 변이 `max_side`를 넘지 않게 줄인다. 히스토리 썸네일용.
///
/// 상자 평균(box filter)으로 내린다. 축소에서는 이게 가장 싸면서도
/// 최근접보다 훨씬 덜 거칠다 — 썸네일에서 글자가 뭉개지는 정도가 다르다.
pub fn downscale(src: &CpuImage, max_side: u32) -> CpuImage {
    let long = src.width.max(src.height);
    if long <= max_side || long == 0 {
        let mut copy = src.clone();
        copy.compact();
        return copy;
    }
    let scale = max_side as f64 / long as f64;
    let dw = ((src.width as f64 * scale).round() as u32).max(1);
    let dh = ((src.height as f64 * scale).round() as u32).max(1);
    let mut out = CpuImage::new(dw, dh);
    for dy in 0..dh {
        let y0 = (dy as u64 * src.height as u64 / dh as u64) as u32;
        let y1 = (((dy + 1) as u64 * src.height as u64 / dh as u64) as u32).max(y0 + 1).min(src.height);
        for dx in 0..dw {
            let x0 = (dx as u64 * src.width as u64 / dw as u64) as u32;
            let x1 = (((dx + 1) as u64 * src.width as u64 / dw as u64) as u32).max(x0 + 1).min(src.width);
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = src.row(y);
                for x in x0..x1 {
                    let i = (x as usize) * 4;
                    r += row[i] as u32;
                    g += row[i + 1] as u32;
                    b += row[i + 2] as u32;
                    a += row[i + 3] as u32;
                    n += 1;
                }
            }
            let n = n.max(1);
            let d = out.row_mut(dy);
            let i = (dx as usize) * 4;
            d[i] = (r / n) as u8;
            d[i + 1] = (g / n) as u8;
            d[i + 2] = (b / n) as u8;
            d[i + 3] = (a / n) as u8;
        }
    }
    out
}

/// 경로의 확장자로 형식을 짐작한다. 모르는 확장자면 `None`.
pub fn decode_format_hint(path: &Path) -> Option<ImageFormat> {
    path.extension().and_then(|e| e.to_str()).and_then(ImageFormat::parse)
}

//! Windows OCR — WinRT `Windows.Media.Ocr` (OS 기본 내장).
//!
//! Windows 10/11 에 기본으로 들어 있는 OCR 엔진(캡처 도구·PowerToys
//! Text Extractor 와 같은 엔진)을 그대로 쓴다. 별도 설치가 필요 없다.
//!
//! 사용자 프로필 언어로 먼저 열고, OCR 언어 팩이 없으면 설치된 언어 중
//! 한국어(`ko`) → 영어(`en`) → 첫 번째 언어 순으로 고른다. 시스템에
//! Windows OCR 언어 팩이 하나도 없으면 PATH 의 `tesseract` 를 한 번 더
//! 찾아보고, 둘 다 없으면 설치 방법을 안내한다.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

use crate::image::CpuImage;
use crate::io::{image_encoder, ImageFormat};
use crate::{qc_debug, qc_warn};

use super::{normalize_text, prepare_image};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn available() -> bool {
    let _ro = RoGuard::init();
    if open_winrt_engine().is_ok() {
        return true;
    }
    tesseract_available()
}

pub fn recognize(image: &CpuImage) -> Result<String, String> {
    let _ro = RoGuard::init();
    match recognize_winrt(image) {
        Ok(text) => Ok(text),
        Err(winrt_err) => {
            qc_warn!("Windows OCR 실패 ({winrt_err}) — tesseract 폴백 확인");
            if tesseract_available() {
                recognize_tesseract(image)
            } else {
                Err(winrt_err)
            }
        }
    }
}

fn recognize_winrt(image: &CpuImage) -> Result<String, String> {
    let engine = open_winrt_engine()?;
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(4096).min(4096);
    let prepared = prepare_image(image, max_dim);

    // WinRT OcrEngine 은 BGRA8(Premultiplied) 을 변환 없이 바로 읽는다.
    // prepare_image 가 이미 불투명(alpha=255)으로 만들었으므로 채널만 뒤집는다.
    let mut bgra = Vec::with_capacity((prepared.width as usize) * (prepared.height as usize) * 4);
    for y in 0..prepared.height {
        for px in prepared.row(y).chunks_exact(4) {
            bgra.push(px[2]);
            bgra.push(px[1]);
            bgra.push(px[0]);
            bgra.push(255);
        }
    }

    let writer = DataWriter::new().map_err(|e| format!("이미지 버퍼를 만들지 못했습니다: {e}"))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|e| format!("이미지 바이트를 쓰지 못했습니다: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("이미지 버퍼를 떼지 못했습니다: {e}"))?;

    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        prepared.width as i32,
        prepared.height as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|e| format!("비트맵을 만들지 못했습니다: {e}"))?;

    qc_debug!(
        "Windows OCR 시작: {}×{} (원본 {}×{})",
        prepared.width,
        prepared.height,
        image.width,
        image.height
    );

    let op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("텍스트 인식을 시작하지 못했습니다: {e}"))?;
    let result = op
        .get()
        .map_err(|e| format!("텍스트 인식이 실패했습니다: {e}"))?;

    let lines = result
        .Lines()
        .map_err(|e| format!("인식 결과를 읽지 못했습니다: {e}"))?;

    let mut out_lines = Vec::new();
    for line in lines {
        if let Ok(text) = line.Text() {
            out_lines.push(text.to_string());
        }
    }
    Ok(normalize_text(&out_lines.join("\n")))
}

fn open_winrt_engine() -> Result<OcrEngine, String> {
    if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
        return Ok(engine);
    }

    let langs = OcrEngine::AvailableRecognizerLanguages().map_err(|e| {
        format!(
            "Windows OCR 엔진을 열지 못했습니다: {e}\n\
             [설정 → 시간 및 언어 → 언어 및 지역]에서 한국어 또는 영어 언어 팩의 \
             광학 문자 인식(OCR)을 설치해 주세요."
        )
    })?;

    let mut ko_lang = None;
    let mut en_lang = None;
    let mut first_lang = None;

    for lang in langs {
        let tag = lang
            .LanguageTag()
            .map(|t| t.to_string().to_ascii_lowercase())
            .unwrap_or_default();
        if first_lang.is_none() {
            first_lang = Some(lang.clone());
        }
        if ko_lang.is_none() && tag.starts_with("ko") {
            ko_lang = Some(lang.clone());
        } else if en_lang.is_none() && tag.starts_with("en") {
            en_lang = Some(lang.clone());
        }
    }

    let chosen = ko_lang.or(en_lang).or(first_lang).ok_or_else(|| {
        "설치된 Windows OCR 언어 팩이 없습니다.\n\
         [설정 → 시간 및 언어 → 언어 및 지역]에서 언어 옵션의 \
         광학 문자 인식(OCR) 기능을 설치해 주세요."
            .to_string()
    })?;

    OcrEngine::TryCreateFromLanguage(&chosen)
        .map_err(|e| format!("Windows OCR 엔진을 초기화하지 못했습니다: {e}"))
}

/// 작업 스레드에서 WinRT 아파트를 안전하게 열고 닫는다.
struct RoGuard {
    ours: bool,
}

impl RoGuard {
    fn init() -> Self {
        const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
        let ours = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => true,
            Err(e) if e.code().0 == RPC_E_CHANGED_MODE => false,
            Err(_) => false,
        };
        RoGuard { ours }
    }
}

impl Drop for RoGuard {
    fn drop(&mut self) {
        if self.ours {
            unsafe {
                RoUninitialize();
            }
        }
    }
}

fn tesseract_available() -> bool {
    Command::new("tesseract")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn recognize_tesseract(image: &CpuImage) -> Result<String, String> {
    let prepared = prepare_image(image, 4096);
    let png = image_encoder::encode(&prepared, ImageFormat::Png, 90)?;

    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "quricapture-ocr-{}-{seq}.png",
        std::process::id()
    ));
    std::fs::write(&path, &png)
        .map_err(|e| format!("임시 이미지를 쓰지 못했습니다: {e}"))?;

    let out = Command::new("tesseract")
        .arg(&path)
        .arg("stdout")
        .arg("--psm")
        .arg("3")
        .stdin(Stdio::null())
        .output();
    let _ = std::fs::remove_file(&path);

    let out = out.map_err(|e| format!("tesseract 를 실행하지 못했습니다: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("텍스트 추출이 실패했습니다: {}", stderr.trim()));
    }
    Ok(normalize_text(&String::from_utf8_lossy(&out.stdout)))
}

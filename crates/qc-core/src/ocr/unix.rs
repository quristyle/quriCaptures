//! 유닉스(Ubuntu) OCR — `tesseract` CLI.
//!
//! 대화상자(`zenity`)·네트워크(`curl`/`wget`)와 같은 방식이다. 실행 파일에
//! C 라이브러리를 링크하지 않고 런타임에 `tesseract` 를 부른다.
//!
//! 설치된 언어 목록(`tesseract --list-langs`)을 보고 `kor+eng` → `kor` →
//! `eng` 순으로 고른다. 한국어 환경에서 영문·숫자가 섞여 나오는 캡처가
//! 대부분이라 둘 다 있으면 `kor+eng` 를 기본으로 쓴다.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::image::CpuImage;
use crate::io::{image_encoder, ImageFormat};
use crate::{qc_debug, qc_warn};

use super::{normalize_text, prepare_image};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn available() -> bool {
    Command::new("tesseract")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn recognize(image: &CpuImage) -> Result<String, String> {
    let prepared = prepare_image(image, 4096);
    let png = image_encoder::encode(&prepared, ImageFormat::Png, 90)?;

    let tmp = TempFile::new("png")?;
    std::fs::write(&tmp.path, &png)
        .map_err(|e| format!("임시 이미지를 쓰지 못했습니다: {e}"))?;

    let lang = detect_languages();
    qc_debug!(
        "tesseract OCR 시작: {}×{} (원본 {}×{}, 언어={})",
        prepared.width,
        prepared.height,
        image.width,
        image.height,
        lang.as_deref().unwrap_or("기본")
    );

    let mut cmd = Command::new("tesseract");
    cmd.arg(&tmp.path).arg("stdout");
    if let Some(ref l) = lang {
        cmd.arg("-l").arg(l);
    }
    cmd.arg("--psm").arg("3");
    cmd.stdin(Stdio::null());

    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(
                "텍스트 추출 도구(tesseract)가 설치되어 있지 않습니다.\n\
                 터미널에서 다음 명령으로 설치해 주세요:\n\
                 sudo apt install tesseract-ocr tesseract-ocr-kor"
                    .into(),
            );
        }
        Err(e) => return Err(format!("tesseract 를 실행하지 못했습니다: {e}")),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        qc_warn!("tesseract 오류: {}", stderr.trim());
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("텍스트 추출이 실패했습니다 (종료 코드 {:?})", output.status.code())
        } else {
            format!("텍스트 추출이 실패했습니다:\n{detail}")
        });
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    Ok(normalize_text(&raw))
}

/// 설치된 tesseract 언어 목록을 읽어 가장 알맞은 `-l` 인자를 고른다.
fn detect_languages() -> Option<String> {
    let out = Command::new("tesseract")
        .arg("--list-langs")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    // tesseract 는 버전에 따라 목록을 stdout 또는 stderr 로 낸다.
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    select_language_from_list(&combined)
}

fn select_language_from_list(output: &str) -> Option<String> {
    let mut has_kor = false;
    let mut has_eng = false;
    let mut first_other: Option<String> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with("List of available")
            || line.contains(' ')
            || line.contains(':')
            || line == "osd"
        {
            continue;
        }
        match line {
            "kor" => has_kor = true,
            "eng" => has_eng = true,
            other => {
                if first_other.is_none() {
                    first_other = Some(other.to_string());
                }
            }
        }
    }

    match (has_kor, has_eng) {
        (true, true) => Some("kor+eng".into()),
        (true, false) => Some("kor".into()),
        (false, true) => Some("eng".into()),
        (false, false) => first_other,
    }
}

/// 끝나면 반드시 지워지는 임시 파일. 중간에 오류가 나도 `/tmp` 에 남지 않는다.
struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn new(ext: &str) -> Result<Self, String> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("quricapture-ocr-{pid}-{seq}.{ext}"));
        Ok(TempFile { path })
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::select_language_from_list;

    #[test]
    fn 한국어와_영어가_모두_있으면_함께_쓴다() {
        let list = "List of available languages in \"/usr/share/tesseract-ocr/5/tessdata/\" (3):\neng\nkor\nosd\n";
        assert_eq!(select_language_from_list(list).as_deref(), Some("kor+eng"));
    }

    #[test]
    fn 영어만_있으면_영어만_쓴다() {
        let list = "List of available languages (2):\neng\nosd\n";
        assert_eq!(select_language_from_list(list).as_deref(), Some("eng"));
    }

    #[test]
    fn osd만_있으면_언어를_지정하지_않는다() {
        let list = "List of available languages (1):\nosd\n";
        assert_eq!(select_language_from_list(list), None);
    }
}

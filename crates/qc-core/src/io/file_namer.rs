//! 파일 이름 짓기. Windows 판의 FileNamer와 같은 토큰을 쓴다.
//!
//! 토큰: `{date}` `{time}` `{datetime}` `{seq}` `{width}` `{height}`
//! 같은 이름이 이미 있으면 `_2`, `_3` … 을 붙여 피한다.

use std::path::{Path, PathBuf};

use crate::common::logger::local_datetime;
use crate::common::paths;

use super::ImageFormat;

/// 템플릿을 풀어 파일명(확장자 제외)을 만든다.
pub fn expand_template(template: &str, width: u32, height: u32, seq: u32) -> String {
    let (y, mo, d, h, mi, s) = local_datetime();
    let date = format!("{y:04}{mo:02}{d:02}");
    let time = format!("{h:02}{mi:02}{s:02}");

    let mut out = String::with_capacity(template.len() + 24);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('}') else {
            // 닫히지 않은 중괄호. 글자 그대로 둔다.
            out.push_str(after);
            rest = "";
            break;
        };
        let token = &after[1..end];
        match token {
            "date" => out.push_str(&date),
            "time" => out.push_str(&time),
            "datetime" => {
                out.push_str(&date);
                out.push('_');
                out.push_str(&time);
            }
            "seq" => out.push_str(&format!("{seq:03}")),
            "width" => out.push_str(&width.to_string()),
            "height" => out.push_str(&height.to_string()),
            other => {
                // 모르는 토큰은 그대로 남긴다. 오타를 조용히 삼키면 왜
                // 이름이 이상한지 알 수 없다.
                out.push('{');
                out.push_str(other);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);

    if out.trim().is_empty() {
        format!("quriCapture_{date}_{time}")
    } else {
        out
    }
}

/// 저장할 전체 경로를 만든다. 폴더가 없으면 만든다.
///
/// 이름이 겹치면 `_2`부터 올려 가며 비어 있는 자리를 찾는다. 1초 안에 여러
/// 장을 찍으면 `{time}`이 같아지므로 실제로 자주 일어난다.
pub fn build_capture_path(
    directory: &Path,
    template: &str,
    format: ImageFormat,
    width: u32,
    height: u32,
) -> Result<PathBuf, String> {
    paths::ensure_dir(directory)
        .map_err(|e| format!("저장 폴더를 만들지 못했습니다 ({}): {e}", directory.display()))?;

    let ext = format.extension();
    for seq in 1..=9999u32 {
        let stem = expand_template(template, width, height, seq);
        let name = paths::sanitize_filename(&stem);
        let mut candidate = directory.join(&name);
        candidate.set_extension(ext);
        if !candidate.exists() {
            return Ok(candidate);
        }
        // {seq}가 템플릿에 없으면 위 이름이 매번 같다. 그때는 꼬리에 붙인다.
        if !template.contains("{seq}") {
            let mut c2 = directory.join(paths::sanitize_filename(&format!("{stem}_{}", seq + 1)));
            c2.set_extension(ext);
            if !c2.exists() {
                return Ok(c2);
            }
        }
    }
    Err("같은 이름의 파일이 너무 많습니다 (9999개 초과)".into())
}

/// 사용자가 "다른 이름으로 저장"에서 고른 경로를 다듬는다. 확장자가 없거나
/// 형식과 어긋나면 맞춰 준다.
pub fn normalize_save_path(path: &Path, format: ImageFormat) -> PathBuf {
    let want = format.extension();
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case(want) => path.to_path_buf(),
        // jpg/jpeg처럼 같은 형식의 다른 철자는 그대로 둔다.
        Some(ext)
            if format == ImageFormat::Jpeg
                && (ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg")) =>
        {
            path.to_path_buf()
        }
        _ => path.with_extension(want),
    }
}

/// 경로의 확장자로 형식을 짐작한다. "다른 이름으로 저장"에서 사용자가
/// `.jpg`를 직접 적었으면 그 뜻을 따른다.
pub fn format_from_path(path: &Path) -> Option<ImageFormat> {
    path.extension().and_then(|e| e.to_str()).and_then(ImageFormat::parse)
}

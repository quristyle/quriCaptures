//! 파일·폴더 고르기 대화상자.
//!
//! GTK를 링크하지 않으므로 대화상자를 직접 띄울 수 없다. 대신 데스크톱이
//! 들고 있는 도우미 프로그램을 부른다 — 우분투에는 `zenity`가 기본으로
//! 깔려 있고, 그것이 안쪽에서 xdg-desktop-portal을 거치므로 **사용자가
//! 평소에 보는 그 파일 선택 창**이 그대로 뜬다. 우리가 흉내 낸 창보다
//! 낫다.
//!
//! 셋 다 없으면 `None`을 돌려준다. 부르는 쪽은 그때 글자로 직접 입력하는
//! 길을 열어 두어야 한다 — 대화상자가 없다고 저장 경로를 못 바꾸면 곤란하다.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::qc_warn;

fn helper() -> Option<&'static str> {
    for c in ["zenity", "qarma", "yad", "kdialog"] {
        if which(c) {
            return Some(c);
        }
    }
    None
}

fn which(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|p| p.join(name).is_file())
        })
        .unwrap_or(false)
}

/// 대화상자를 띄울 수 있는지. 설정 창이 버튼을 흐리게 할지 정하는 데 쓴다.
pub fn available() -> bool {
    helper().is_some()
}

fn run(args: &[&str], tool: &str) -> Option<String> {
    let out = Command::new(tool).args(args).output().ok()?;
    if !out.status.success() {
        return None; // 사용자가 취소했다
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 폴더 하나 고르기.
pub fn pick_directory(title: &str, start: &Path) -> Option<PathBuf> {
    let tool = helper()?;
    let start_arg = format!("{}/", start.display());
    let picked = match tool {
        "kdialog" => run(&["--getexistingdirectory", &start_arg, "--title", title], tool),
        _ => run(
            &["--file-selection", "--directory", "--title", title, "--filename", &start_arg],
            tool,
        ),
    }?;
    Some(PathBuf::from(picked))
}

/// 저장할 파일 이름 고르기.
pub fn save_file(title: &str, suggested: &Path, filter_label: &str, pattern: &str) -> Option<PathBuf> {
    let tool = helper()?;
    let suggested_s = suggested.display().to_string();
    let picked = match tool {
        "kdialog" => run(&["--getsavefilename", &suggested_s, pattern, "--title", title], tool),
        _ => {
            let filter = format!("{filter_label} | {pattern}");
            run(
                &[
                    "--file-selection",
                    "--save",
                    "--confirm-overwrite",
                    "--title",
                    title,
                    "--filename",
                    &suggested_s,
                    "--file-filter",
                    &filter,
                ],
                tool,
            )
        }
    }?;
    Some(PathBuf::from(picked))
}

/// 간단한 알림 대화상자. 편집 창의 저장 실패처럼 **반드시 보여야 하는**
/// 자리에서만 쓴다 (편집 창에는 트레이 알림이 없고, 이걸 막으면 저장된
/// 줄 알고 창을 닫아 편집 내용을 잃는다).
pub fn message(title: &str, text: &str, error: bool) {
    let Some(tool) = helper() else {
        qc_warn!("대화상자를 띄울 수 없습니다 — {title}: {text}");
        return;
    };
    let args: Vec<&str> = match tool {
        "kdialog" => vec![if error { "--error" } else { "--msgbox" }, text, "--title", title],
        _ => vec![
            if error { "--error" } else { "--info" },
            "--title",
            title,
            "--text",
            text,
        ],
    };
    let _ = Command::new(tool)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// 예/아니오. 편집 창에서 "저장하지 않고 닫을까요?"에 쓴다.
pub fn confirm(title: &str, text: &str) -> bool {
    let Some(tool) = helper() else { return true };
    let args: Vec<&str> = match tool {
        "kdialog" => vec!["--yesno", text, "--title", title],
        _ => vec!["--question", "--title", title, "--text", text],
    };
    Command::new(tool)
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(true)
}

/// 폴더를 파일 관리자로 연다.
pub fn open_path(path: &Path) {
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

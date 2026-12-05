//! 파일·메시지 대화상자.
//!
//! 유닉스에서는 `zenity`를 부르고(그쪽이 안쪽에서 xdg-desktop-portal을
//! 거치므로 사용자가 평소 보던 창이 그대로 뜬다), Windows에서는 OS가
//! 쥐고 있는 공용 대화상자를 쓴다.
//!
//! 둘 다 없거나 사용자가 취소하면 `None`이다. 부르는 쪽은 그때 글자로
//! 직접 입력하는 길을 열어 두어야 한다 — 대화상자가 없다고 저장 경로를
//! 못 바꾸면 곤란하다.

use std::path::{Path, PathBuf};

#[cfg(unix)]
pub use qc_core::io::dialogs::{available, confirm, message, open_path, pick_directory, save_file};

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OPENFILENAMEW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_YESNO,
    };

    pub fn available() -> bool {
        true // OS에 들어 있다
    }

    /// 저장할 파일 이름 고르기.
    ///
    /// `filter`는 "PNG\0*.png\0\0" 모양의 널로 끊은 목록이어야 한다 —
    /// 30년 된 규약이고 바뀌지 않았다.
    pub fn save_file(
        title: &str,
        suggested: &Path,
        filter_label: &str,
        pattern: &str,
    ) -> Option<PathBuf> {
        let mut name: Vec<u16> = suggested
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        name.resize(1024, 0);

        let dir: Vec<u16> = suggested
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let mut filter: Vec<u16> = Vec::new();
        filter.extend(filter_label.encode_utf16());
        filter.push(0);
        filter.extend(pattern.encode_utf16());
        filter.push(0);
        filter.push(0);

        let title_w = HSTRING::from(title);

        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: windows::core::PWSTR(name.as_mut_ptr()),
            nMaxFile: name.len() as u32,
            lpstrInitialDir: PCWSTR(dir.as_ptr()),
            lpstrTitle: PCWSTR(title_w.as_ptr()),
            Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
            ..Default::default()
        };

        let ok = unsafe { GetSaveFileNameW(&mut ofn) };
        if !ok.as_bool() {
            return None;
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Some(PathBuf::from(String::from_utf16_lossy(&name[..end])))
    }

    /// 폴더 고르기. 공용 대화상자에 폴더 전용 모드가 따로 있지만 COM을
    /// 끌어와야 해서, 설정 창에서만 쓰는 이 기능은 생략한다 — 부르는 쪽이
    /// 글자 입력으로 떨어진다.
    pub fn pick_directory(_title: &str, _start: &Path) -> Option<PathBuf> {
        None
    }

    pub fn message(title: &str, text: &str, error: bool) {
        let t = HSTRING::from(title);
        let b = HSTRING::from(text);
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(b.as_ptr()),
                PCWSTR(t.as_ptr()),
                MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION },
            );
        }
    }

    pub fn confirm(title: &str, text: &str) -> bool {
        let t = HSTRING::from(title);
        let b = HSTRING::from(text);
        let r = unsafe {
            MessageBoxW(None, PCWSTR(b.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONINFORMATION)
        };
        r == IDYES
    }

    pub fn open_path(path: &Path) {
        // 탐색기로 연다. ShellExecute 대신 explorer.exe를 부르면 COM
        // 초기화가 필요 없다.
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
}

#[cfg(windows)]
pub use imp::{available, confirm, message, open_path, pick_directory, save_file};

/// 저장 경로를 고르되, 대화상자가 없으면 제안한 경로를 그대로 쓴다.
///
/// 두 OS에서 같은 자리를 다르게 쓰지 않도록 편집기는 이쪽만 부른다.
pub fn save_file_or(suggested: &Path, title: &str, label: &str, pattern: &str) -> Option<PathBuf> {
    if available() {
        save_file(title, suggested, label, pattern)
    } else {
        Some(suggested.to_path_buf())
    }
}

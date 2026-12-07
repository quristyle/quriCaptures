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
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OPENFILENAMEW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, ShellExecuteW,
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_YESNO, SW_SHOWNORMAL,
    };

    /// 대화상자를 매달 창.
    ///
    /// 주인 없이 띄우면 **부른 창 뒤로 숨는다.** 실제로 그랬다 — 설정창에서
    /// 「찾아보기…」를 눌렀더니 폴더 고르기 창이 설정창 뒤에서 열려, 겉보기엔
    /// 아무 일도 안 일어난 것 같았다. 주인을 주면 OS 가 앞에 세워 주고, 그
    /// 창을 누르지 못하게 막아 준다.
    ///
    /// 대화상자는 언제나 **지금 쓰고 있는 창**에서 부르므로 `GetActiveWindow`
    /// 면 충분하다. 창마다 핸들을 들고 다니게 하면 두 OS 가 함께 쓰는 이
    /// 창구에 Windows 전용 인자가 하나 끼어든다.
    /// 활성 창이 없으면 `GetActiveWindow` 가 널 핸들을 주는데, 그것이 곧
    /// "주인 없음" 이라 따로 가릴 것이 없다.
    fn owner() -> windows::Win32::Foundation::HWND {
        unsafe { GetActiveWindow() }
    }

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
            // 주인을 비워 두면 부른 창 뒤로 숨는다 — `owner()` 머리말 참고.
            hwndOwner: owner(),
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

    /// 폴더 고르기.
    ///
    /// 한때 `None` 만 돌려주는 빈 껍데기였다. "COM 을 끌어와야 해서 생략"
    /// 이라고 적어 뒀는데, 그 사이 설정 창이 `available()` 하나로
    /// 「찾아보기…」 단추를 그릴지 말지를 정하게 됐다. 그래서 Windows 에서
    /// 단추는 멀쩡히 보이는데 눌러도 아무 일이 없었다 — 없는 것보다 나쁘다.
    ///
    /// `GetOpenFileName` 에는 폴더 모드가 없다. 폴더를 고르려면 Vista 의
    /// `IFileOpenDialog` 에 `FOS_PICKFOLDERS` 를 켜는 길뿐이고, 그건 COM
    /// 객체다. 그래서 결국 끌어왔다.
    pub fn pick_directory(title: &str, start: &Path) -> Option<PathBuf> {
        // 이 스레드에 아파트가 없으면 연다. 돌려받는 값이 셋이다:
        //   S_OK            우리가 열었다 — 닫을 책임도 우리 것
        //   S_FALSE         이미 열려 있고 횟수만 올랐다 — 역시 닫아야 짝이 맞다
        //   RPC_E_CHANGED_MODE  다른 모델로 이미 열려 있다 — 횟수가 오르지
        //                   않았으니 **닫으면 남의 것을 닫는다**
        const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let ours = hr.0 != RPC_E_CHANGED_MODE;

        let picked = unsafe { pick_folder_com(title, start) };

        if ours {
            unsafe { CoUninitialize() };
        }
        picked
    }

    /// 위에서 아파트를 맞춰 준 뒤에만 부른다. 중간에 새는 길이 없도록
    /// 대화상자 쪽 일만 여기 모아 뒀다 — `CoUninitialize` 가 부르는 쪽에
    /// 하나만 있게 하려는 것이다.
    unsafe fn pick_folder_com(title: &str, start: &Path) -> Option<PathBuf> {
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;

        // 기존 옵션을 읽어 **더한다**. 통째로 덮어쓰면 셸이 기본으로 켜 두는
        // 것들(최근 자리 기억 같은)이 같이 꺼진다.
        if let Ok(opts) = dlg.GetOptions() {
            let _ = dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        } else {
            let _ = dlg.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        }
        let _ = dlg.SetTitle(&HSTRING::from(title));

        // 시작 자리. 없는 경로면 셸이 거절하는데, 그건 실패가 아니다 —
        // 그냥 셸이 기억하는 자리에서 열린다.
        if let Ok(item) =
            SHCreateItemFromParsingName::<&HSTRING, Option<&IBindCtx>, IShellItem>(
                &HSTRING::from(start.as_os_str()),
                None,
            )
        {
            let _ = dlg.SetFolder(&item);
        }

        // 취소하면 `HRESULT_FROM_WIN32(ERROR_CANCELLED)` 로 **오류처럼** 온다.
        // 가려낼 것 없이 둘 다 "고르지 않았다" 로 친다.
        dlg.Show(owner()).ok()?;

        let item = dlg.GetResult().ok()?;
        let wide = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = wide.to_string().ok();
        // 셸이 할당한 메모리다. 우리가 돌려줘야 한다.
        CoTaskMemFree(Some(wide.0 as *const core::ffi::c_void));
        Some(PathBuf::from(text?))
    }

    pub fn message(title: &str, text: &str, error: bool) {
        let t = HSTRING::from(title);
        let b = HSTRING::from(text);
        unsafe {
            MessageBoxW(
                owner(),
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
            MessageBoxW(owner(), PCWSTR(b.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONINFORMATION)
        };
        r == IDYES
    }

    /// 폴더·파일·주소를 OS 의 기본 프로그램으로 연다.
    ///
    /// 한때 `explorer.exe` 를 부르는 한 줄이었다. "COM 초기화가 필요 없다"
    /// 가 이유였는데, **프로토콜 주소에서 조용히 실패한다.** 설정 창의
    /// 「편지 쓰기」가 그랬다 — `mailto:` 의 기본 프로그램이 스토어 앱
    /// (AppX)이면 탐색기가 그 활성화를 넘기지 못하고 아무 일도 안 한다.
    /// `https://` 는 멀쩡히 열려서 더 헷갈렸다.
    ///
    /// `ShellExecuteW` 가 바로 그 "기본 프로그램으로 열기"다. 파일·폴더·
    /// http·mailto 를 가리지 않고, 스토어 앱 핸들러도 제대로 깨운다.
    ///
    /// **다른 실마리에서 부른다.** 스토어 앱을 깨우는 데 한두 박자 걸리는데
    /// 그동안 창이 멎으면 눌러도 반응이 없는 것처럼 보인다. COM 아파트도
    /// 그 실마리 안에서 열고 닫아 UI 실마리를 건드리지 않는다.
    pub fn open_path(path: &Path) {
        let target = HSTRING::from(path.as_os_str());
        let fallback = path.to_path_buf();
        std::thread::spawn(move || unsafe {
            const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ours = hr.0 != RPC_E_CHANGED_MODE;

            // 돌려주는 값이 32 보다 커야 성공이다. 창은 매달지 않는다 —
            // 다른 실마리에서 남의 창을 주인으로 주면 엉킨다.
            let r = ShellExecuteW(
                None,
                w!("open"),
                &target,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            let ok = r.0 as usize > 32;

            if ours {
                CoUninitialize();
            }
            if !ok {
                // 마지막 길. 파일·폴더는 이쪽으로도 열린다.
                let _ = std::process::Command::new("explorer.exe").arg(&fallback).spawn();
            }
        });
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

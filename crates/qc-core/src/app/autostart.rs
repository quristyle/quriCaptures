//! 로그인할 때 자동 실행.
//!
//! 두 OS 가 같은 일을 전혀 다른 자리에 적는다.
//!
//! | | 어디에 |
//! |---|---|
//! | 우분투 | `~/.config/autostart/quriCapture.desktop` |
//! | Windows | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
//!
//! 리눅스 쪽은 데스크톱 환경이 로그인 직후 그 폴더의 `.desktop` 을 전부
//! 실행하는 규약이고, GNOME·KDE·XFCE 가 모두 따르므로 데스크톱별로 나눌
//! 필요가 없다. Windows 쪽은 레지스트리 값 하나다.
//!
//! **HKCU 를 쓴다** — HKLM 은 관리자 권한이 필요하고, 그랬다가는 설정 창에서
//! 체크 하나 누를 때마다 UAC 가 뜬다. 어느 쪽이든 "이 사용자가 로그인할 때"
//! 라는 뜻이라 의미도 맞다.
//!
//! ## 등록되는 것은 워치독이다
//!
//! 캡처를 직접 등록하면 로그인 직후에는 떠 있지만 한 번 넘어진 뒤로는 그
//! 세션 내내 없는 상태가 된다. 워치독을 등록해 두면 워치독이 캡처를 띄우고
//! 죽을 때마다 다시 띄우므로 "항상 상주" 가 실제로 지켜진다. 두 OS 에서
//! 같은 판단이다.

use crate::common::paths;
use crate::{qc_info, qc_warn};

use super::watchdog;

/// 등록되는 것은 캡처 본체가 아니라 **워치독**이다 (머리말).
fn target_exe() -> std::path::PathBuf {
    paths::sibling_path(watchdog::WATCHDOG_BIN)
}

// ---------------------------------------------------------------------------
// 우분투 — ~/.config/autostart/quriCapture.desktop
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn desktop_entry() -> String {
    let exec = target_exe();
    // Exec= 값에 공백이 든 경로가 올 수 있다. 데스크톱 규약은 따옴표를
    // 허용하므로 통째로 감싼다.
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=quriCapture\n\
         Name[ko]=quriCapture 화면 캡처\n\
         Comment=Lightweight screen capture, resident in the tray\n\
         Comment[ko]=트레이에 상주하는 가벼운 화면 캡처\n\
         Exec=\"{}\"\n\
         Icon=quriCapture\n\
         Terminal=false\n\
         Categories=Graphics;Utility;\n\
         X-GNOME-Autostart-enabled=true\n\
         StartupNotify=false\n",
        exec.display()
    )
}

#[cfg(unix)]
pub fn is_enabled() -> bool {
    paths::autostart_desktop_path().is_file()
}

#[cfg(unix)]
pub fn set_enabled(on: bool) -> Result<(), String> {
    let path = paths::autostart_desktop_path();
    if on {
        if let Some(parent) = path.parent() {
            paths::ensure_dir(parent)
                .map_err(|e| format!("자동 실행 폴더를 만들지 못했습니다: {e}"))?;
        }
        std::fs::write(&path, desktop_entry())
            .map_err(|e| format!("자동 실행 등록에 실패했습니다: {e}"))?;
        qc_info!("자동 실행 등록 {}", path.display());
    } else if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|e| format!("자동 실행 해제에 실패했습니다: {e}"))?;
        qc_info!("자동 실행 해제 {}", path.display());
    }
    Ok(())
}

/// 등록된 내용이 지금 실행 파일 자리와 맞는지 보고, 어긋나면 고쳐 쓴다.
///
/// 프로그램을 다른 폴더로 옮기면 예전 경로가 그대로 남아 로그인할 때 아무
/// 일도 일어나지 않는다. 증상이 "자동 실행이 조용히 안 된다"라 알아차리기
/// 어려워서, 뜰 때마다 한 번씩 맞춰 둔다.
///
/// 예전 판이 캡처 본체를 등록해 두었다면 여기서 워치독으로 바뀐다.
#[cfg(unix)]
pub fn refresh_if_stale() {
    let path = paths::autostart_desktop_path();
    if !path.is_file() {
        return;
    }
    let want = desktop_entry();
    match std::fs::read_to_string(&path) {
        Ok(current) if current == want => {}
        Ok(_) => {
            if std::fs::write(&path, &want).is_ok() {
                qc_info!("자동 실행 등록을 지금 실행 파일 자리로 고쳤습니다 ({})", path.display());
            } else {
                qc_warn!("자동 실행 등록을 고치지 못했습니다 ({})", path.display());
            }
        }
        Err(e) => qc_warn!("자동 실행 등록을 읽지 못했습니다: {e}"),
    }
}

/// 애플리케이션 메뉴에 올리는 `.desktop`. 설치 스크립트가 쓴다.
#[cfg(unix)]
pub fn application_entry(exec_path: &str, icon_path: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=quriCapture\n\
         Name[ko]=quriCapture 화면 캡처\n\
         GenericName=Screen Capture\n\
         GenericName[ko]=화면 캡처\n\
         Comment=Lightweight screen capture with annotation\n\
         Comment[ko]=주석까지 되는 가벼운 화면 캡처\n\
         Exec=\"{exec_path}\"\n\
         Icon={icon_path}\n\
         Terminal=false\n\
         Categories=Graphics;Utility;\n\
         Keywords=screenshot;capture;screen;캡처;스크린샷;\n\
         StartupNotify=false\n"
    )
}

// ---------------------------------------------------------------------------
// Windows — HKCU\Software\Microsoft\Windows\CurrentVersion\Run
// ---------------------------------------------------------------------------

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "quriCapture";

/// 레지스트리에 적는 값. **따옴표로 감싼다** — `C:\Program Files\…` 처럼
/// 공백이 든 경로를 감싸지 않으면 Windows 가 첫 공백에서 잘라 읽는다.
#[cfg(windows)]
fn run_command() -> String {
    format!("\"{}\"", target_exe().display())
}

#[cfg(windows)]
pub fn is_enabled() -> bool {
    read_run_value().is_some()
}

#[cfg(windows)]
pub fn set_enabled(on: bool) -> Result<(), String> {
    if on {
        write_run_value(&run_command())?;
        qc_info!("자동 실행 등록 HKCU\\{RUN_KEY}\\{RUN_VALUE}");
    } else {
        delete_run_value()?;
        qc_info!("자동 실행 해제 HKCU\\{RUN_KEY}\\{RUN_VALUE}");
    }
    Ok(())
}

/// 등록된 경로가 지금 실행 파일 자리와 맞는지 보고, 어긋나면 고쳐 쓴다.
/// 우분투 쪽과 같은 이유다 — 폴더를 옮기면 조용히 안 뜨게 된다.
#[cfg(windows)]
pub fn refresh_if_stale() {
    let Some(current) = read_run_value() else { return };
    let want = run_command();
    if current == want {
        return;
    }
    match write_run_value(&want) {
        Ok(()) => qc_info!("자동 실행 등록을 지금 실행 파일 자리로 고쳤습니다"),
        Err(e) => qc_warn!("자동 실행 등록을 고치지 못했습니다: {e}"),
    }
}

#[cfg(windows)]
fn read_run_value() -> Option<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let sub = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(RUN_VALUE);
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;

    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut len),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    // `len` 은 바이트 수이고 끝의 널까지 센다.
    let chars = (len as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars.min(buf.len())]))
}

#[cfg(windows)]
fn write_run_value(value: &str) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let sub = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(RUN_VALUE);
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut key = HKEY::default();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("레지스트리 키를 열지 못했습니다 (코드 {})", rc.0));
        }
        let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
        let rc = RegSetValueExW(key, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
        if rc != ERROR_SUCCESS {
            return Err(format!("자동 실행 등록에 실패했습니다 (코드 {})", rc.0));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn delete_run_value() -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    };

    let sub = HSTRING::from(RUN_KEY);
    let name = HSTRING::from(RUN_VALUE);

    unsafe {
        let mut key = HKEY::default();
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), 0, KEY_SET_VALUE, &mut key);
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(()); // 키가 없으면 이미 꺼진 것이다
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("레지스트리 키를 열지 못했습니다 (코드 {})", rc.0));
        }
        let rc = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        let _ = RegCloseKey(key);
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("자동 실행 해제에 실패했습니다 (코드 {})", rc.0));
        }
    }
    Ok(())
}

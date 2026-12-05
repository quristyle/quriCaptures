//! 로그인할 때 자동 실행.
//!
//! Windows 판은 `HKCU\...\Run`에 값 하나를 넣었다. 리눅스에서 같은 자리는
//! `~/.config/autostart/quriCapture.desktop`이다. 데스크톱 환경이 로그인
//! 직후 이 폴더의 `.desktop`을 전부 실행한다 — GNOME·KDE·XFCE가 모두 같은
//! 규약을 따르므로 데스크톱별로 나눌 필요가 없다.
//!
//! 등록되는 것은 캡처 본체가 아니라 **워치독**이다. 캡처를 직접 등록하면
//! 로그인 직후에는 떠 있지만 한 번 넘어진 뒤로는 그 세션 내내 없는 상태가
//! 된다. 워치독을 등록해 두면 워치독이 캡처를 띄우고 죽을 때마다 다시
//! 띄우므로 "항상 상주"가 실제로 지켜진다. Windows 판과 같은 판단이다.

use crate::common::paths;
use crate::{qc_info, qc_warn};

use super::watchdog;

fn desktop_entry() -> String {
    let exec = paths::sibling_path(watchdog::WATCHDOG_BIN);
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

pub fn is_enabled() -> bool {
    paths::autostart_desktop_path().is_file()
}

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

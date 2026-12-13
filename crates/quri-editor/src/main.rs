//! quriEditor — 주석 편집 창 프로세스.
//!
//! 직접 실행할 일은 없다. `quriCapture`가 필요할 때 띄우고 유닉스 소켓으로
//! 이미지를 넘긴다. 뜬 뒤로는 캡처 쪽과 독립이라, 캡처 프로세스가 어떻게
//! 끝나든 편집하던 그림은 그대로 남는다.

// 창 없이 뜬다. 이 줄이 없으면 트레이 아이콘을 띄울 때마다 검은 콘솔 창이
// 번쩍인다. 대신 터미널에서 `--version` 같은 것을 칠 때 글이 갈 곳이 없어지므로
// `console::attach_if_cli()` 가 부모의 콘솔을 빌린다 (`qc_core::common::console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod canvas;
mod colorpicker;
mod document;
mod icons;
mod host;
mod ocr_panel;
mod window;

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use qc_core::app::watchdog::{self, InstanceLock};
use qc_core::common::logger::Logger;

/// 로그아웃할 때 세션 관리자가 SIGTERM을 보낸다. 그 자리에서 죽으면 아직
/// 안 쓴 저장이 사라지므로, 깃발을 올리고 메인 루프가 평소대로 끝나게 한다.
static TERMINATE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_editor_signal(_sig: libc::c_int) {
    TERMINATE.store(true, Ordering::SeqCst);
    qc_core::common::wake_from_signal_handler();
}

pub fn terminating() -> bool {
    TERMINATE.load(Ordering::SeqCst)
}

fn main() -> ExitCode {
    qc_core::common::console::attach_if_cli();
    Logger::init("editor");
    qc_core::common::install_panic_hook("editor");

    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--help" | "-h" => {
                println!(
                    "quriEditor — quriCapture의 주석 편집 창\n\n\
                     직접 실행할 일은 없습니다. quriCapture가 캡처를 넘길 때 띄웁니다.\n\
                     소켓: {}\n\n\
                     개발용:\n  --pick    색 선택기만 따로 띄운다\n",
                    qc_core::ipc::transport::address(qc_core::ipc::Endpoint::Editor)
                );
                return ExitCode::SUCCESS;
            }
            // 색 선택기만 따로 띄워 본다. 캡처를 거치지 않고 확인하는 길이
            // 없으면, 고칠 때마다 화면을 찍어 편집 창을 열어야 한다.
            "--pick" => return preview_picker(),
            "--version" | "-V" => {
                println!("quriEditor {}", qc_core::APP_VERSION);
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    // 로그온 세션마다 하나씩이다. 두 개가 뜨면 캡처가 어느 쪽에 넘길지
    // 알 수 없고, 탭이 두 창으로 갈린다.
    let Some(_lock) = InstanceLock::acquire(watchdog::Instance::Editor) else {
        eprintln!("quriEditor가 이미 떠 있습니다.");
        return ExitCode::SUCCESS;
    };

    // 소켓 상대가 먼저 끊었을 때 프로세스가 죽지 않게 한다. Windows에는
    // 대응하는 신호가 없다 — 명명 파이프가 끊기면 쓰기가 오류를 돌려줄
    // 뿐이고, 종료는 창 메시지와 IPC의 --quit으로 들어온다.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(sig, on_editor_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }

    match host::Host::new() {
        Ok(mut host) => {
            host.run();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("편집 창을 시작하지 못했습니다: {e}");
            qc_core::qc_error!("시작 실패: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 색 선택기를 단독으로 띄운다. 고른 색을 표준 출력으로 알려 준다.
fn preview_picker() -> ExitCode {
    let mut ui = match qc_ui::Ui::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("창 시스템에 연결하지 못했습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Some(fonts) = qc_core::render::FontSet::load() else {
        eprintln!("글꼴을 찾지 못했습니다");
        return ExitCode::FAILURE;
    };
    let (settings, _) = qc_core::app::settings::Settings::load();
    let initial = settings
        .palette_colors()
        .first()
        .copied()
        .unwrap_or(qc_core::render::theme::swatches()[0]);
    let recent = settings.recent_colors_parsed();
    match colorpicker::run(&mut ui, &fonts, initial, &recent, (200, 200)) {
        Some(c) => {
            println!("{}", qc_core::render::color::to_hex(c));
            ExitCode::SUCCESS
        }
        None => {
            println!("(취소)");
            ExitCode::SUCCESS
        }
    }
}

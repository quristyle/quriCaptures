//! quriCapture — 트레이에 상주하는 화면 캡처 본체.
//!
//! 실행하면 트레이 아이콘으로 들어간다. 설정 파일이 없으면 기본값으로
//! 동작하므로 설치나 준비 과정은 없다.
//!
//! ## 두 번 실행하면
//!
//! 이미 떠 있으면 **새로 뜨지 않고 그 프로세스에 시킨다.** 런처에서 한 번
//! 더 눌렀을 때 트레이 아이콘이 두 개가 되면 곤란하고, 명령줄 옵션을 들고
//! 실행하면 그것이 곧 "지금 떠 있는 녀석에게 캡처를 시키는" 길이 된다.
//! 데스크톱 단축키에서 `quriCapture --region`으로 부를 수 있게 한 것도
//! 이 때문이다 — `XGrabKey`가 막히는 조합은 그쪽으로 우회할 수 있다.

// 창 없이 뜬다. 이 줄이 없으면 트레이 아이콘을 띄울 때마다 검은 콘솔 창이
// 번쩍인다. 대신 터미널에서 `--version` 같은 것을 칠 때 글이 갈 곳이 없어지므로
// `console::attach_if_cli()` 가 부모의 콘솔을 빌린다 (`qc_core::common::console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod editor_client;
mod history;
mod menu;
mod overlay;
mod pin;
mod popup;
mod settings_window;

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use qc_core::app::update;
use qc_core::app::watchdog::{self, InstanceLock};
use qc_core::common::logger::Logger;
use qc_core::ipc::{client, Endpoint, MsgType};
use qc_core::{qc_info, qc_warn};

const USAGE: &str = "\
quriCapture — 트레이에 상주하는 가벼운 화면 캡처

사용법:
  quriCapture                 트레이에 상주한다 (이미 떠 있으면 아무 일도 없다)
  quriCapture --region        지금 떠 있는 녀석에게 영역 선택을 시킨다
  quriCapture --monitor       커서가 있는 모니터 전체
  quriCapture --window        활성 창
  quriCapture --repeat        직전 영역 다시
  quriCapture --settings      설정 창을 연다
  quriCapture --history       최근 캡처 목록을 연다
  quriCapture --quit          끝낸다 (워치독도 같이 끝난다)

  quriCapture --enable-autostart   로그인할 때 자동 실행을 켠다 (설치 스크립트가 쓴다)
  quriCapture --disable-autostart  그것을 끈다

옵션:
  --no-watchdog               워치독을 띄우지 않는다 (디버깅용)
  --restarted                 워치독이 다시 띄운 것이다 (워치독이 붙인다)
  --version                   판 번호
  --help                      이 도움말

설정 파일   실행 파일 옆 config.json이 있으면 그것(포터블), 없으면
            ~/.config/quriCapture/config.json
로그        ~/.local/state/quriCapture/quriCapture.log
";

/// 신호를 받았는지. 신호 처리기 안에서는 할 수 있는 일이 거의 없으므로
/// 깃발만 올리고 메인 루프가 보게 한다.
static TERMINATE: AtomicBool = AtomicBool::new(false);

/// 종료 신호를 받았는지.
///
/// 메인 루프 말고도 봐야 하는 곳이 있다. 선택 오버레이와 팝업 메뉴는
/// **자기 루프를 돌며 입력을 잡는다.** 그 동안 깃발을 보지 않으면
/// 로그아웃이나 `systemctl stop` 이 사용자가 고를 때까지 밀린다.
pub fn terminating() -> bool {
    TERMINATE.load(Ordering::SeqCst)
}

#[cfg(unix)]
extern "C" fn on_signal(_sig: libc::c_int) {
    TERMINATE.store(true, Ordering::SeqCst);
    // 메인 루프는 poll에서 자고 있다. 깃발만 올리면 다음에 무슨 일이
    // 생길 때까지 — 로그아웃 중이라면 영영 — 깨어나지 않는다.
    // 신호 처리기에서 부를 수 있는 몇 안 되는 함수가 write(2)이고,
    // 깨우기 파이프가 바로 그것을 위해 있다.
    qc_core::common::wake_from_signal_handler();
}

fn main() -> ExitCode {
    qc_core::common::console::attach_if_cli();
    Logger::init("capture");
    qc_core::common::install_panic_hook("capture");
    // 갈아 끼우기 전에 굳힌다. 갈아 끼운 뒤에 처음 물으면 밀어 둔 옛
    // 파일이나 지워진 자리를 가리킨다.
    update::remember_exe();

    let args: Vec<String> = std::env::args().skip(1).collect();
    for a in &args {
        match a.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("quriCapture {}", qc_core::APP_VERSION);
                return ExitCode::SUCCESS;
            }
            // 자동 실행 등록은 파일 하나를 쓰는 일이라 X 서버도, 떠 있는
            // 인스턴스도 필요 없다. 여기서 바로 끝낸다 — 설치 스크립트는
            // 화면이 없는 자리(ssh·postinst)에서도 돌 수 있어야 한다.
            "--enable-autostart" | "--disable-autostart" => {
                let on = a == "--enable-autostart";
                return match qc_core::app::autostart::set_enabled(on) {
                    Ok(()) => {
                        println!(
                            "로그인할 때 자동 실행: {}",
                            if on { "켬" } else { "끔" }
                        );
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                };
            }
            _ => {}
        }
    }

    // 지금 떠 있는 녀석에게 시키는 명령들.
    if let Some(cmd) = parse_command(&args) {
        return forward(cmd);
    }

    // 단일 인스턴스. 잠금을 못 잡으면 이미 떠 있다는 뜻이다.
    let Some(lock) = InstanceLock::acquire(watchdog::Instance::Capture) else {
        qc_info!("이미 떠 있어 새로 뜨지 않습니다");
        eprintln!("quriCapture가 이미 떠 있습니다. 트레이 아이콘을 확인하세요.");
        // 떠 있는 쪽을 깨워 설정 창이라도 보여 준다 — 사용자가 다시 실행한
        // 것은 보통 "안 떠 있는 것 같다"고 생각해서다.
        let _ = client::send(
            Endpoint::App,
            MsgType::ShowSettings,
            "",
            None,
            0,
            Duration::from_millis(500),
        );
        return ExitCode::SUCCESS;
    };

    // 전에 돌던 프로세스가 남긴 표시를 치운다. 이게 남아 있으면 워치독이
    // 이번 종료를 "일부러 끝낸 것"으로 잘못 읽는다.
    watchdog::clear_intentional_exit_flag();

    let restarted = watchdog::has_switch(watchdog::ARG_RESTARTED);
    if !watchdog::has_switch(watchdog::ARG_NO_WATCHDOG) {
        // 어떻게 시작했는지에 따라 보호 여부가 달라지면 곤란하다.
        // 직접 실행해도 워치독이 붙게 한다.
        watchdog::ensure_watchdog_running();
    } else {
        qc_info!("--no-watchdog — 자동 복구 없이 돕니다");
    }

    install_signal_handlers();

    let mut app = match app::App::new(restarted) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("시작하지 못했습니다: {e}");
            qc_warn!("시작 실패: {e}");
            return ExitCode::FAILURE;
        }
    };

    app.run_until(terminating);

    // 업데이트를 갈아 끼웠으면 새 실행 파일로 돌아온다.
    //
    // **순서가 전부다.** 먼저 `app` 을 떨어뜨려 IPC 서버와 창·트레이를 닫고,
    // 그다음 자물쇠를 놓고, 그제야 띄운다. 자물쇠를 쥔 채로 띄웠더니 새
    // 프로세스가 "이미 떠 있습니다" 하고 곧바로 접혀서, 로그에는 다시 시작이
    // 찍히는데 트레이에는 아무것도 없었다.
    let restart = app.wants_restart();
    drop(app);
    drop(lock);
    if restart {
        match update::restart() {
            Ok(()) => qc_info!("새 버전으로 다시 시작했습니다"),
            Err(e) => {
                qc_warn!("{e}");
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    }

    ExitCode::SUCCESS
}

#[derive(Clone, Copy)]
struct Command {
    msg: MsgType,
    value: i32,
    what: &'static str,
}

fn parse_command(args: &[String]) -> Option<Command> {
    for a in args {
        let c = match a.as_str() {
            "--region" => Command { msg: MsgType::TriggerCapture, value: 0, what: "영역 선택" },
            "--monitor" | "--full" => Command { msg: MsgType::TriggerCapture, value: 1, what: "모니터 전체" },
            "--window" | "--active" => Command { msg: MsgType::TriggerCapture, value: 2, what: "활성 창" },
            "--repeat" => Command { msg: MsgType::TriggerCapture, value: 3, what: "직전 영역 다시" },
            "--settings" => Command { msg: MsgType::ShowSettings, value: 0, what: "설정 창" },
            "--history" => Command { msg: MsgType::ShowHistory, value: 0, what: "최근 캡처" },
            "--quit" => Command { msg: MsgType::Quit, value: 0, what: "종료" },
            _ => continue,
        };
        return Some(c);
    }
    None
}

/// 떠 있는 프로세스에 명령을 넘긴다. 안 떠 있으면 띄우고 다시 보낸다.
fn forward(cmd: Command) -> ExitCode {
    let socket = Endpoint::App;

    if !watchdog::is_capture_running() {
        qc_info!("캡처가 떠 있지 않아 먼저 띄웁니다 ({})", cmd.what);
        if watchdog::launch_sibling(watchdog::CAPTURE_BIN, &[], true).is_err() {
            eprintln!("quriCapture를 띄우지 못했습니다.");
            return ExitCode::FAILURE;
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if client::ping(socket) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    match client::send(socket, cmd.msg, "", None, cmd.value, Duration::from_secs(3)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} 요청을 전하지 못했습니다: {e}", cmd.what);
            ExitCode::FAILURE
        }
    }
}

/// `SIGTERM`(로그아웃·`systemctl`)과 `SIGINT`(터미널의 Ctrl+C)를 받는다.
///
/// 기본 동작대로 그 자리에서 죽으면 아직 안 쓴 저장이 사라지고, 워치독은
/// 크래시로 보고 3초 뒤에 다시 띄운다. 깃발만 올리고 메인 루프가 평소대로
/// 끝나게 한다.
///
/// `SIGHUP`도 같이 받는다. 로그아웃할 때 세션 관리자가 이걸 보낸다.
fn install_signal_handlers() {
    // Windows 에는 신호가 없다. 같은 일(로그아웃·종료)은 트레이 창이
    // `WM_ENDSESSION` 으로 받아 `TrayEvent::SessionEnding` 으로 올려 준다
    // (`qc_ui::tray`).
    #[cfg(windows)]
    {
    }
    #[cfg(unix)]
    unsafe {
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(sig, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        // 소켓 상대가 먼저 끊었을 때 프로세스가 죽지 않게 한다.
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

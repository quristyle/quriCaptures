//! quriWatchdog — 캡처 본체가 항상 떠 있게 한다.
//!
//! ## 왜 있나
//!
//! 트레이에 상주하는 프로그램이 조용히 없어지면 사용자는 단축키를 눌러 보고
//! 나서야 안다 — 그전까지는 "캡처가 안 되네" 하고 있을 뿐이다. 그래서
//! 캡처를 띄우고, 비정상적으로 끝나면 다시 띄운다.
//!
//! | 상황 | 하는 일 |
//! |---|---|
//! | 강제 종료 · 크래시 | **3초 뒤 다시 띄운다.** 캡처가 "자동으로 다시 시작했습니다"를 한 번 알린다 |
//! | 트레이 메뉴의 **종료** · 로그아웃 | 다시 띄우지 않고 **자기도 끝난다** |
//! | 계속 바로 죽는 경우 | 간격을 3 → 6 → 12 → 24 → 48 → 60초로 늘린다 |
//! | 캡처가 이미 떠 있는 경우 | 또 띄우지 않고 **그 프로세스에 붙는다** |
//!
//! ## 일부러 끝낸 것과 사고를 가르는 방법
//!
//! 이 설계의 전부가 여기에 있다. 종료 코드로는 가를 수 없다 — 강제 종료와
//! 예외 종료는 코드가 제각각이고, 반대로 일부러 끝냈는데 0이 아닌 경로도
//! 있다. 그래서 캡처가 **메인 루프를 정상으로 빠져나왔을 때만**
//! `$XDG_RUNTIME_DIR`에 표시 파일 하나를 만든다. `SIGKILL`이나 크래시는
//! 거기까지 가지 못하므로 그 파일이 정확한 기준이 된다.
//!
//! 창도 트레이 아이콘도 없고, 기다리는 동안은 커널이 재워 두므로 CPU를
//! 쓰지 않는다. 상주 메모리는 1MB 남짓이다.

// 창 없이 뜬다. 이 줄이 없으면 트레이 아이콘을 띄울 때마다 검은 콘솔 창이
// 번쩍인다. 대신 터미널에서 `--version` 같은 것을 칠 때 글이 갈 곳이 없어지므로
// `console::attach_if_cli()` 가 부모의 콘솔을 빌린다 (`qc_core::common::console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use qc_core::app::watchdog::{self, InstanceLock};
use qc_core::common::logger::Logger;
use qc_core::{qc_info, qc_warn};

/// 다시 띄우기까지 기다리는 시간. 계속 바로 죽으면 뒤로 간다.
const BACKOFF_SECS: [u64; 6] = [3, 6, 12, 24, 48, 60];

/// 이만큼 버텼으면 "제대로 돌았다"고 보고 간격을 처음으로 되돌린다.
const HEALTHY_SECS: u64 = 60;

static TERMINATE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_signal(_sig: libc::c_int) {
    TERMINATE.store(true, Ordering::SeqCst);
}

// 워치독은 깨우기 파이프를 쓰지 않는다. `sleep`과 `waitpid`로만 기다리고,
// 둘 다 신호가 오면 EINTR로 깨어난다.

fn main() -> ExitCode {
    qc_core::common::console::attach_if_cli();
    Logger::init("watchdog");
    qc_core::common::install_panic_hook("watchdog");

    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--help" | "-h" => {
                println!(
                    "quriWatchdog — quriCapture가 항상 떠 있게 지킨다\n\n\
                     직접 실행할 일은 없습니다. 로그인할 때 자동 실행에 등록되는 것이\n\
                     이 프로그램이고, quriCapture를 직접 실행해도 이쪽이 따라 뜹니다.\n\n\
                     끝내려면 트레이 메뉴의 [종료]를 쓰세요. 작업 관리자에서 캡처만\n\
                     죽이면 3초 뒤에 돌아옵니다.\n"
                );
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("quriWatchdog {}", qc_core::APP_VERSION);
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
    }

    // 감시자가 둘이면 캡처가 둘이 된다.
    let Some(_lock) = InstanceLock::acquire(watchdog::Instance::Watchdog) else {
        qc_info!("워치독이 이미 떠 있어 새로 뜨지 않습니다");
        return ExitCode::SUCCESS;
    };

    // 바깥에서 끝내라고 할 때. 유닉스는 신호, Windows 는 **그런 것이 없다** —
    // 창도 콘솔도 없는 프로세스라 보낼 곳이 없기 때문이다. 대신 캡처가
    // 일부러 끝날 때 남기는 표시를 보고 같이 끝낸다(아래 루프).
    #[cfg(unix)]
    unsafe {
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(sig, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }

    qc_info!("워치독 시작");
    watchdog::clear_intentional_exit_flag();

    let mut backoff = 0usize;
    let mut restarted = false;

    loop {
        if TERMINATE.load(Ordering::SeqCst) {
            qc_info!("종료 신호를 받아 워치독도 끝냅니다");
            break;
        }

        if watchdog::is_capture_running() {
            // 이미 떠 있다 — 또 띄우지 않고 그 프로세스에 붙는다.
            // 직접 실행한 캡처가 워치독을 띄웠을 때 이 길로 온다.
            qc_info!("이미 떠 있는 캡처에 붙습니다");
            wait_until_gone();
        } else {
            let args: Vec<&str> = if restarted { vec![watchdog::ARG_RESTARTED] } else { vec![] };
            let started = std::time::Instant::now();

            // 기다려야 하므로 자식으로 띄운다(`detach = false`).
            match watchdog::launch_sibling(watchdog::CAPTURE_BIN, &args, false) {
                Ok(Some(mut child)) => {
                    qc_info!("캡처를 띄웠습니다 (pid {}){}", child.id(),
                        if restarted { " — 다시 시작" } else { "" });
                    let status = child.wait();
                    let lived = started.elapsed().as_secs();
                    match status {
                        Ok(s) => qc_info!("캡처가 끝났습니다 ({s}) — {lived}초 동안 돌았습니다"),
                        Err(e) => qc_warn!("캡처를 기다리다 실패했습니다: {e}"),
                    }
                    // 오래 버텼으면 이번 종료는 사고가 아니라 사용자의 일상이다.
                    // 간격을 처음으로 되돌린다.
                    if lived >= HEALTHY_SECS {
                        backoff = 0;
                    }
                }
                Ok(None) => {
                    qc_warn!("캡처 프로세스 핸들을 받지 못했습니다");
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                }
                Err(e) => {
                    qc_warn!("캡처를 띄우지 못했습니다: {e}");
                    // 실행 파일이 없는 상황이다. 계속 시도해 봐야 소용없다.
                    break;
                }
            }
        }

        // 일부러 끝낸 것인지 본다.
        if watchdog::take_intentional_exit_flag() {
            qc_info!("일부러 끝낸 종료입니다 — 다시 띄우지 않고 워치독도 끝냅니다");
            break;
        }
        if TERMINATE.load(Ordering::SeqCst) {
            break;
        }

        let wait = BACKOFF_SECS[backoff.min(BACKOFF_SECS.len() - 1)];
        qc_warn!("캡처가 비정상적으로 끝났습니다 — {wait}초 뒤에 다시 띄웁니다");
        if sleep_interruptible(wait) {
            qc_info!("기다리는 중에 종료 신호를 받았습니다");
            break;
        }
        backoff = (backoff + 1).min(BACKOFF_SECS.len() - 1);
        restarted = true;
    }

    qc_info!("워치독 종료");
    ExitCode::SUCCESS
}

/// 이미 떠 있는 캡처가 사라질 때까지 기다린다.
///
/// 우리 자식이 아니라 `waitpid`를 쓸 수 없다. 잠금 파일이 풀리는지 1초마다
/// 본다 — 1초에 한 번 `flock`을 시도하는 것은 CPU로 치면 공짜다.
fn wait_until_gone() {
    while watchdog::is_capture_running() {
        if TERMINATE.load(Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// 기다리되 신호가 오면 바로 돌아온다. 돌려주는 값은 "신호 때문에 깼는가".
fn sleep_interruptible(secs: u64) -> bool {
    for _ in 0..(secs * 10) {
        if TERMINATE.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    TERMINATE.load(Ordering::SeqCst)
}

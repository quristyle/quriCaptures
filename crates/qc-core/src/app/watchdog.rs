//! 세 프로그램이 서로를 찾는 데 쓰는 이름과, 서로를 띄우는 방법.
//!
//! ```text
//! quriWatchdog  — quriCapture가 살아 있는지 지키고, 죽으면 다시 띄운다
//! quriCapture   — 트레이 상주 본체
//! quriEditor    — 편집 창 (캡처가 띄운다)
//! ```
//!
//! 이름을 한곳에 모아 둔 이유는 단순하다. 세 바이너리가 각자 문자열을 들고
//! 있으면 한쪽만 고쳤을 때 서로를 못 찾게 되는데, 그 증상이 "가끔 두 개가
//! 뜬다" 같은 모습으로 나타나서 원인을 찾기가 어렵다.
//!
//! Windows 판은 명명 뮤텍스와 명명 이벤트를 썼다. 리눅스에는 그런 것이 없어서
//! **`$XDG_RUNTIME_DIR`의 잠금 파일**로 대신한다. 사실 성질이 더 좋다 —
//! 로그아웃하면 디렉터리가 통째로 사라지므로 세션 사이에 찌꺼기가 남지 않고,
//! `flock`은 프로세스가 어떻게 죽든 커널이 반드시 풀어 준다. 강제 종료된
//! 프로세스의 잠금이 남아 영원히 "떠 있는 중"이 되는 일이 없다.

use std::path::PathBuf;

use crate::common::paths;

use crate::{qc_info, qc_warn};
use std::io;
use std::process::Command;

#[cfg(unix)]
pub const CAPTURE_BIN: &str = "quriCapture";
#[cfg(unix)]
pub const EDITOR_BIN: &str = "quriEditor";
#[cfg(unix)]
pub const WATCHDOG_BIN: &str = "quriWatchdog";

// Windows에서는 확장자가 붙는다. 셋을 같은 폴더에 두고 서로를 자기 옆에서
// 찾는 규칙은 같다.
#[cfg(windows)]
pub const CAPTURE_BIN: &str = "quriCapture.exe";
#[cfg(windows)]
pub const EDITOR_BIN: &str = "quriEditor.exe";
#[cfg(windows)]
pub const WATCHDOG_BIN: &str = "quriWatchdog.exe";

/// 한 번에 하나만 떠야 하는 프로그램들.
///
/// 유닉스에서는 `$XDG_RUNTIME_DIR`의 잠금 파일(`flock`), Windows에서는
/// 명명 뮤텍스로 가린다. 수단이 달라 경로나 이름을 밖으로 내지 않고
/// **무엇을 잠그는지**만 받는다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instance {
    Capture,
    Editor,
    Watchdog,
}

impl Instance {
    #[cfg(unix)]
    fn lock_path(self) -> PathBuf {
        lock_path(match self {
            Instance::Capture => "capture",
            Instance::Editor => "editor",
            Instance::Watchdog => "watchdog",
        })
    }

    /// Windows 판 C++ 캡처가 쓰는 이름과 **같아야** 한다. 편집기만 바꿔
    /// 끼웠을 때 "이미 떠 있는지"를 서로 알아볼 수 있어야 하기 때문이다.
    #[cfg(windows)]
    fn mutex_name(self) -> &'static str {
        match self {
            Instance::Capture => "Local\\quriCapture.SingleInstance",
            Instance::Editor => "Local\\quriCapture.Editor.SingleInstance",
            Instance::Watchdog => "Local\\quriCapture.Watchdog.SingleInstance",
        }
    }
}

/// 명령줄 스위치.
///   `--restarted`   : 워치독이 비정상 종료 뒤 다시 띄운 것이다 (사용자에게 알린다)
///   `--no-watchdog` : 캡처가 워치독을 띄우지 않는다 (디버깅용)
pub const ARG_RESTARTED: &str = "--restarted";
pub const ARG_NO_WATCHDOG: &str = "--no-watchdog";

#[cfg(unix)]
fn lock_path(name: &str) -> PathBuf {
    paths::runtime_dir().join(format!("{name}.lock"))
}

/// "이 종료는 일부러 한 것"을 알리는 표시.
///
/// 종료 코드로 가르지 않은 이유는 Windows 판과 같다 — 강제 종료와 예외
/// 종료는 코드가 제각각이고, 반대로 일부러 끝냈는데 0이 아닌 경로도 있다.
/// 그래서 캡처가 **메인 루프를 정상으로 빠져나왔을 때만** 이 파일을 만든다.
/// 강제 종료(SIGKILL)나 크래시는 거기까지 가지 못하므로 정확한 기준이 된다.
pub fn intentional_exit_path() -> PathBuf {
    paths::runtime_dir().join("intentional-exit")
}

/// 프로세스가 살아 있는 동안 쥐고 있는 잠금. 떨어뜨리면 풀린다.
///
/// 유닉스는 파일 서술자를 들고 있는 것이 전부다. 프로세스가 어떻게 끝나든
/// — 정상 종료든 `kill -9`든 — 커널이 닫아 주므로 따로 치울 것이 없다.
/// Windows의 명명 뮤텍스도 성질이 같다: 쥔 프로세스가 사라지면 커널이 놓는다.
pub struct InstanceLock {
    #[cfg(unix)]
    _file: std::fs::File,
    #[cfg(windows)]
    _handle: WinHandle,
    kind: Instance,
}

#[cfg(windows)]
struct WinHandle(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WinHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

impl InstanceLock {
    /// 잠긴다. 이미 다른 프로세스가 쥐고 있으면 `None`.
    #[cfg(unix)]
    pub fn acquire(kind: Instance) -> Option<InstanceLock> {
        use std::os::unix::io::AsRawFd;
        let path = kind.lock_path();
        let _ = paths::ensure_runtime_dir();
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .ok()?;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return None;
        }
        // 누가 쥐고 있는지 로그에서 알아볼 수 있게 pid를 적어 둔다.
        use std::io::{Seek, SeekFrom, Write};
        let mut f = &file;
        let pid = format!("{}\n", std::process::id());
        let _ = f.seek(SeekFrom::Start(0));
        let _ = f.write_all(pid.as_bytes());
        let _ = f.set_len(pid.len() as u64);
        Some(InstanceLock { _file: file, kind })
    }

    #[cfg(windows)]
    pub fn acquire(kind: Instance) -> Option<InstanceLock> {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        use windows::Win32::System::Threading::CreateMutexW;

        let name = HSTRING::from(kind.mutex_name());
        let handle = unsafe { CreateMutexW(None, true, &name) }.ok()?;
        // 이미 있었다면 남이 쥐고 있다는 뜻이다. 우리가 만든 핸들은 닫는다.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(InstanceLock { _handle: WinHandle(handle), kind })
    }

    pub fn kind(&self) -> Instance {
        self.kind
    }
}

/// 그 프로그램이 떠 있는지. 잠금을 잠깐 잡아 보고 바로 놓는 방식이다.
pub fn is_running(kind: Instance) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let path = kind.lock_path();
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
        else {
            return false;
        };
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            // 우리가 잠글 수 있었다 = 아무도 안 쥐고 있었다. 바로 풀어 준다.
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
            false
        } else {
            true
        }
    }
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
        let name = HSTRING::from(kind.mutex_name());
        // 열리면 누군가 만들어 둔 것이다.
        match unsafe { OpenMutexW(SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000), false, &name) } {
            Ok(h) => {
                unsafe {
                    let _ = CloseHandle(h);
                }
                true
            }
            Err(_) => false,
        }
    }
}

pub fn is_capture_running() -> bool { is_running(Instance::Capture) }
pub fn is_watchdog_running() -> bool { is_running(Instance::Watchdog) }
pub fn is_editor_running() -> bool { is_running(Instance::Editor) }

/// 자기 옆에 있는 형제 프로그램을 띄운다.
///
/// `detach`가 참이면 **두 번 갈라져 나간다**(double fork). 손자 프로세스가
/// init에게 입양되므로 우리와 부모-자식 관계가 끊기고, 우리가 어떻게 끝나든
/// — 정상 종료든 강제 종료든 — 저쪽은 그대로 남는다. 편집 창을 띄울 때
/// 이것이 핵심이다. 편집하던 그림이 캡처 프로세스의 죽음에 끌려가지 않아야
/// 하기 때문이다.
///
/// `detach`가 거짓이면 평범한 자식으로 띄우고 `Child`를 돌려준다. 끝날 때까지
/// 기다려야 하는 쪽(워치독)만 이쪽을 쓴다.
#[cfg(unix)]
pub fn launch_sibling(
    exe_name: &str,
    args: &[&str],
    detach: bool,
) -> io::Result<Option<std::process::Child>> {
    let path = paths::sibling_path(exe_name);
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} 을(를) 자기 옆에서 찾지 못했습니다 ({})", exe_name, path.display()),
        ));
    }

    let mut cmd = Command::new(&path);
    cmd.args(args);
    cmd.stdin(std::process::Stdio::null());
    // 로그는 파일로 남으므로 표준 출력은 버린다. 터미널에서 띄웠을 때
    // 부모가 끝난 뒤에도 그 터미널에 글이 튀어나오지 않게 하려는 것이다.
    cmd.stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::null());

    if !detach {
        return cmd.spawn().map(Some);
    }

    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            // 여기는 fork 직후의 자식. 한 번 더 갈라져서 손자를 만들고,
            // 중간 자식은 바로 끝난다. 손자는 init이 거두므로 우리 쪽에
            // 좀비가 남지 않고, 프로세스 그룹도 끊어진다.
            match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => {
                    libc::setsid();
                    Ok(())
                }
                _ => libc::_exit(0),
            }
        });
    }
    let mut child = cmd.spawn()?;
    // 중간 자식은 방금 _exit(0)했다. 바로 거둬서 좀비를 남기지 않는다.
    let _ = child.wait();
    Ok(None)
}

/// Windows 판 [`launch_sibling`].
///
/// 갈라져 나가는 방법이 전혀 다르다. 유닉스는 **두 번 fork** 해서 손자를
/// init 에게 맡기지만, Windows 에는 프로세스 부모-자식 관계 자체가 없다 —
/// 핸들을 쥐고 있는 동안만 이어져 있고, 놓으면 끝이다. 그래서 띄우자마자
/// `Child` 를 떨어뜨리는 것이 곧 분리다.
///
/// 세 깃발이 필요하다.
///
/// * `DETACHED_PROCESS` — 부모의 콘솔을 물려받지 않는다. 터미널에서
///   띄웠을 때 부모가 끝난 뒤에도 그 터미널에 글이 튀어나오지 않는다.
/// * `CREATE_NO_WINDOW` — 콘솔 창이 번쩍이지 않는다.
/// * `CREATE_BREAKAWAY_FROM_JOB` — **작업 개체(Job)에서 빠져나온다.**
///   터미널이나 디버거가 우리를 Job 에 묶어 두면 우리가 끝날 때 자식도
///   같이 죽는다. 편집 창이 캡처의 죽음에 끌려가지 않아야 하는 바로 그
///   자리다. Job 이 탈출을 허락하지 않으면 생성 자체가 실패하므로,
///   그때는 이 깃발만 빼고 한 번 더 시도한다.
#[cfg(windows)]
pub fn launch_sibling(
    exe_name: &str,
    args: &[&str],
    detach: bool,
) -> io::Result<Option<std::process::Child>> {
    use std::os::windows::process::CommandExt;

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    let path = paths::sibling_path(exe_name);
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} 을(를) 자기 옆에서 찾지 못했습니다 ({})", exe_name, path.display()),
        ));
    }

    let build = || {
        let mut cmd = Command::new(&path);
        cmd.args(args);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());
        cmd
    };

    if !detach {
        return build().creation_flags(CREATE_NO_WINDOW).spawn().map(Some);
    }

    let flags = DETACHED_PROCESS | CREATE_NO_WINDOW;
    match build().creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        // `Child` 를 떨어뜨리면 핸들이 닫힌다. 그 순간부터 저쪽은 우리와
        // 아무 관계도 없다.
        Ok(child) => {
            drop(child);
            Ok(None)
        }
        Err(_) => {
            // Job 이 탈출을 막는다. 그래도 띄우는 편이 낫다 — 그 경우
            // 터미널을 닫으면 같이 죽지만, 평소 실행에서는 Job 이 없다.
            let child = build().creation_flags(flags).spawn()?;
            drop(child);
            Ok(None)
        }
    }
}

/// 워치독이 떠 있지 않으면 띄운다. 이미 떠 있으면 아무것도 하지 않는다.
///
/// 캡처를 직접 실행해도 보호를 받게 하려는 것이다. 어떻게 시작했는지에 따라
/// 지켜지는지 아닌지가 달라지면 곤란하다. 워치독은 뜨자마자 이미 돌고 있는
/// 캡처를 찾아 거기에 붙으므로, 두 개가 뜨지 않는다.
pub fn ensure_watchdog_running() -> bool {
    if is_watchdog_running() {
        return true;
    }
    match launch_sibling(WATCHDOG_BIN, &[], true) {
        Ok(_) => {
            qc_info!("워치독을 띄웠습니다");
            true
        }
        Err(e) => {
            qc_warn!("워치독을 띄우지 못했습니다: {e} — 자동 복구 없이 계속합니다");
            false
        }
    }
}

/// 워치독에게 "다시 띄우지 말라"고 알린다. 워치독이 없으면 아무 일도 없다.
pub fn signal_intentional_exit() {
    let _ = paths::ensure_runtime_dir();
    let path = intentional_exit_path();
    match std::fs::write(&path, b"1") {
        Ok(()) => qc_info!("의도한 종료로 표시했습니다 ({})", path.display()),
        Err(e) => qc_warn!("의도한 종료 표시에 실패했습니다: {e} — 워치독이 다시 띄울 수 있습니다"),
    }
}

pub fn take_intentional_exit_flag() -> bool {
    let path = intentional_exit_path();
    if path.exists() {
        let _ = std::fs::remove_file(&path);
        true
    } else {
        false
    }
}

pub fn clear_intentional_exit_flag() {
    let _ = std::fs::remove_file(intentional_exit_path());
}

/// 명령줄에 그 스위치가 있는지.
pub fn has_switch(name: &str) -> bool {
    std::env::args().skip(1).any(|a| a == name)
}

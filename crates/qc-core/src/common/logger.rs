//! 로그 파일 한 개를 세 프로세스가 같이 쓴다.
//!
//! 나눠 쓰면 "캡처가 죽은 순간 워치독이 무엇을 보고 있었나"를 맞춰 보려고
//! 파일 두 개를 시간순으로 합쳐야 한다. 한 파일에 쓰면 그 수고가 없어진다.
//! 대신 누가 쓴 줄인지 알아야 하므로 프로세스 태그를 줄마다 붙인다.
//!
//! 여러 프로세스가 동시에 쓰는데도 줄이 섞이지 않는 것은 `O_APPEND`로 연
//! 파일에 **줄 하나를 한 번의 write로** 내보내기 때문이다. 파이프 버퍼
//! 크기(4KB) 아래의 append write는 커널이 쪼개지 않는다.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use super::paths;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
pub enum Level {
    Debug = 0,
    Info = 1,
    Warn = 2,
    Error = 3,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
            Level::Error => "ERROR",
        }
    }
}

struct Inner {
    file: Option<std::fs::File>,
    tag: String,
}

static INNER: OnceLock<Mutex<Inner>> = OnceLock::new();
static MIN_LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);
static TO_STDERR: AtomicBool = AtomicBool::new(false);

pub struct Logger;

impl Logger {
    /// 프로세스가 시작할 때 한 번 부른다. `tag`는 로그에 박히는 짧은 이름
    /// (`capture` · `editor` · `watchdog`)이다.
    ///
    /// 로그 파일을 못 열어도 실패로 보지 않는다. 디스크가 가득 찼다고 캡처
    /// 자체를 못 하게 만들 이유가 없다 — 그때는 조용히 표준 오류로만 간다.
    pub fn init(tag: &str) {
        let dir = paths::state_dir();
        let _ = paths::ensure_dir(&dir);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(paths::log_path())
            .ok();

        // 로그가 무한정 자라지 않게 한다. 4MB를 넘으면 한 세대만 남기고 민다.
        if let Some(f) = &file {
            if f.metadata().map(|m| m.len() > 4 * 1024 * 1024).unwrap_or(false) {
                let path = paths::log_path();
                let old = path.with_extension("log.1");
                let _ = std::fs::rename(&path, old);
            }
        }
        // 밀어낸 뒤 새로 연다 (위에서 rename했으면 기존 핸들은 지워진 파일을 가리킨다).
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(paths::log_path())
            .ok()
            .or(file);

        let _ = INNER.set(Mutex::new(Inner { file, tag: tag.to_string() }));

        if std::env::var_os("QC_DEBUG").is_some() {
            MIN_LEVEL.store(Level::Debug as u8, Ordering::Relaxed);
        }
        // 터미널에서 직접 띄웠으면 화면으로도 흘려 준다. 검증 CLI와 디버깅용.
        if std::env::var_os("QC_LOG_STDERR").is_some() {
            TO_STDERR.store(true, Ordering::Relaxed);
        }
    }

    pub fn set_min_level(level: Level) {
        MIN_LEVEL.store(level as u8, Ordering::Relaxed);
    }

    pub fn set_stderr(on: bool) {
        TO_STDERR.store(on, Ordering::Relaxed);
    }

    pub fn write(level: Level, message: &str) {
        if (level as u8) < MIN_LEVEL.load(Ordering::Relaxed) {
            return;
        }
        let Some(cell) = INNER.get() else {
            // init 전에 불린 경우. 삼키지 않고 표준 오류로는 내보낸다.
            eprintln!("[{}] {message}", level.tag().trim());
            return;
        };
        let Ok(mut inner) = cell.lock() else { return };

        let line = format!("{} [{}] [{}] {message}\n", timestamp(), level.tag(), inner.tag);
        if TO_STDERR.load(Ordering::Relaxed) {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        if let Some(file) = inner.file.as_mut() {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

/// `14:29:09.843` — 날짜는 하루에 한 번만 찍어도 되지만, 줄 단위로 grep하는
/// 쪽이 훨씬 잦아서 시각만 남기고 날짜는 생략한다. 파일이 하루를 넘기는 일은
/// 드물고, 넘겨도 로그 파일 수정 시각으로 알 수 있다.
fn timestamp() -> String {
    let (_, _, _, h, mi, s) = local_datetime();
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_millis();
    format!("{h:02}:{mi:02}:{s:02}.{millis:03}")
}

/// 날짜까지 포함한 **지역** 시각. 파일 이름 템플릿과 히스토리 목록이 쓴다.
///
/// 표준 라이브러리에는 시간대를 아는 길이 없어 OS에 묻는다. 그러자고
/// 시간대 크레이트를 들이면 의존성만 는다 — 양쪽 다 한 번 부르면 끝이다.
#[cfg(unix)]
pub fn local_datetime() -> (i32, u32, u32, u32, u32, u32) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    (
        tm.tm_year + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec as u32,
    )
}

#[cfg(windows)]
pub fn local_datetime() -> (i32, u32, u32, u32, u32, u32) {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st: SYSTEMTIME = unsafe { GetLocalTime() };
    (
        st.wYear as i32,
        st.wMonth as u32,
        st.wDay as u32,
        st.wHour as u32,
        st.wMinute as u32,
        st.wSecond as u32,
    )
}

#[doc(hidden)]
pub fn __log(level: Level, args: std::fmt::Arguments<'_>) {
    Logger::write(level, &std::fmt::format(args));
}

pub fn log_debug(message: &str) { Logger::write(Level::Debug, message) }
pub fn log_info(message: &str) { Logger::write(Level::Info, message) }
pub fn log_warn(message: &str) { Logger::write(Level::Warn, message) }
pub fn log_error(message: &str) { Logger::write(Level::Error, message) }

#[macro_export]
macro_rules! qc_debug {
    ($($arg:tt)*) => { $crate::common::logger::__log($crate::common::logger::Level::Debug, format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! qc_info {
    ($($arg:tt)*) => { $crate::common::logger::__log($crate::common::logger::Level::Info, format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! qc_warn {
    ($($arg:tt)*) => { $crate::common::logger::__log($crate::common::logger::Level::Warn, format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! qc_error {
    ($($arg:tt)*) => { $crate::common::logger::__log($crate::common::logger::Level::Error, format_args!($($arg)*)) };
}

/// 패닉을 로그에 남기고 죽게 한다.
///
/// 세 프로그램 다 `panic = "abort"`로 빌드한다 — 반쯤 망가진 상태로 계속
/// 도는 것보다 끝내고 워치독이 다시 띄우는 쪽이 낫다는 판단이다. 그런데
/// 기본 패닉 메시지는 표준 오류로만 나가고, 우리는 표준 오류를 버리고
/// 띄우므로(자식 프로세스라 터미널이 없다) **창이 아무 말 없이 사라진다.**
///
/// 실제로 그 일이 있었다. 편집 창에서 화살표를 그리면 짧은 선에서
/// `clamp(min, max)`의 min이 max보다 커져 패닉했는데, 사용자에게는
/// "화살표를 쓰면 편집 창이 꺼진다"로만 보였다. 어디서 왜 죽었는지가
/// 로그에 남았다면 한 줄로 끝날 일이었다.
pub fn install_panic_hook(tag: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let where_ = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "(위치 모름)".into());
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(메시지 없음)".into());

        Logger::write(
            Level::Error,
            &format!("패닉! {tag} 가 {where_} 에서 죽습니다 — {what}"),
        );
        previous(info);
    }));
}

//! XDG 경로 모음.
//!
//! Windows 판은 `%APPDATA%` · `%LOCALAPPDATA%` · `%USERPROFILE%\Pictures`를
//! 썼다. 리눅스에서 그에 대응하는 자리를 한곳에 모아 둔다. 환경변수가 비어
//! 있으면 XDG 기본 규약대로 `~/.config`, `~/.local/state` 같은 곳으로 간다.
//!
//! 런타임 디렉터리(`$XDG_RUNTIME_DIR`)만 성격이 다르다. 로그인 세션마다
//! 따로 있고 로그아웃하면 통째로 사라지므로, Windows의 `Local\` 이름공간이
//! 하던 일 — 소켓과 잠금 파일을 세션 단위로 가르는 일 — 을 그대로 한다.
//! 원격 데스크톱으로 두 사람이 들어와 있어도 서로의 편집 창으로 캡처가
//! 넘어가지 않는 이유가 이것이다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::APP_NAME;

fn env_dir(key: &str) -> Option<PathBuf> {
    match std::env::var_os(key) {
        Some(v) if !v.is_empty() => {
            let p = PathBuf::from(v);
            if p.is_absolute() {
                Some(p)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(unix)]
pub fn home_dir() -> PathBuf {
    env_dir("HOME").unwrap_or_else(|| PathBuf::from("/tmp"))
}

#[cfg(windows)]
pub fn home_dir() -> PathBuf {
    env_dir("USERPROFILE")
        .or_else(|| env_dir("HOMEDRIVE").zip(std::env::var_os("HOMEPATH")).map(|(d, p)| d.join(p)))
        .unwrap_or_else(|| PathBuf::from("C:\\"))
}

/// `~/.config/quriCapture` · Windows에서는 `%APPDATA%\quriCapture`
#[cfg(unix)]
pub fn config_dir() -> PathBuf {
    env_dir("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home_dir().join(".config"))
        .join(APP_NAME)
}

/// Windows 판 C++ 캡처가 쓰는 자리와 **같은 곳**이다. 두 판이 같은
/// `config.json`을 보도록 맞춰야 편집기만 바꿔 끼울 수 있다.
#[cfg(windows)]
pub fn config_dir() -> PathBuf {
    env_dir("APPDATA")
        .unwrap_or_else(|| home_dir().join("AppData").join("Roaming"))
        .join(APP_NAME)
}

/// `~/.local/share/quriCapture` · Windows에서는 `%LOCALAPPDATA%\quriCapture`
#[cfg(unix)]
pub fn data_dir() -> PathBuf {
    env_dir("XDG_DATA_HOME")
        .unwrap_or_else(|| home_dir().join(".local/share"))
        .join(APP_NAME)
}

#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    local_app_data().join(APP_NAME)
}

/// 로그가 쌓이는 자리.
#[cfg(unix)]
pub fn state_dir() -> PathBuf {
    env_dir("XDG_STATE_HOME")
        .unwrap_or_else(|| home_dir().join(".local/state"))
        .join(APP_NAME)
}

/// Windows 판 C++ 캡처도 `%LOCALAPPDATA%\quriCapture`에 로그를 쓴다.
/// 두 프로그램의 로그가 한 파일에 시간순으로 섞여야 맞춰 보기 좋다.
#[cfg(windows)]
pub fn state_dir() -> PathBuf {
    local_app_data().join(APP_NAME)
}

/// 히스토리 썸네일 캐시. 프로그램을 끄면 지운다.
#[cfg(unix)]
pub fn cache_dir() -> PathBuf {
    env_dir("XDG_CACHE_HOME")
        .unwrap_or_else(|| home_dir().join(".cache"))
        .join(APP_NAME)
}

#[cfg(windows)]
pub fn cache_dir() -> PathBuf {
    local_app_data().join(APP_NAME).join("cache")
}

#[cfg(windows)]
fn local_app_data() -> PathBuf {
    env_dir("LOCALAPPDATA").unwrap_or_else(|| home_dir().join("AppData").join("Local"))
}

/// 소켓과 잠금 파일 자리. 세션마다 따로이고 로그아웃하면 사라진다.
///
/// `$XDG_RUNTIME_DIR`이 없는 환경(일부 컨테이너·SSH)에서는 `/tmp` 아래에
/// uid를 붙인 디렉터리로 간다. 남의 uid와 섞이지 않게 하려는 것이다.
#[cfg(unix)]
pub fn runtime_dir() -> PathBuf {
    match env_dir("XDG_RUNTIME_DIR") {
        Some(d) => d.join(APP_NAME),
        None => {
            let uid = unsafe { libc::getuid() };
            PathBuf::from(format!("/tmp/{APP_NAME}-{uid}"))
        }
    }
}

/// Windows에는 "로그아웃하면 사라지는 디렉터리"가 따로 없다. 소켓 대신
/// 명명 파이프를, 잠금 파일 대신 명명 뮤텍스를 쓰므로 이 자리에 남길 것도
/// 거의 없다 — 임시 폴더를 쓴다.
#[cfg(windows)]
pub fn runtime_dir() -> PathBuf {
    std::env::temp_dir().join(APP_NAME)
}

/// 로그 파일. Windows 판의 `%LOCALAPPDATA%\quriCapture\quriCapture.log` 자리.
pub fn log_path() -> PathBuf {
    state_dir().join(format!("{APP_NAME}.log"))
}

/// 로그인할 때 자동 실행. Windows에서는 레지스트리를 쓰므로 경로가 없다.
#[cfg(windows)]
pub fn autostart_desktop_path() -> PathBuf {
    // 쓰이지 않지만, 호출하는 쪽을 cfg로 도배하지 않으려고 자리만 둔다.
    data_dir().join("autostart.unused")
}

/// 히스토리 캐시 디렉터리.
pub fn history_cache_dir() -> PathBuf {
    cache_dir().join("history")
}

/// 자동 실행 등록 파일. Windows 판의 `HKCU\...\Run` 자리다.
#[cfg(unix)]
pub fn autostart_desktop_path() -> PathBuf {
    env_dir("XDG_CONFIG_HOME")
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("autostart")
        .join(format!("{APP_NAME}.desktop"))
}

/// `xdg-user-dirs`가 정해 둔 그림 폴더. 한국어 환경에서는 `~/사진`일 수도
/// 있어서 `user-dirs.dirs`를 먼저 읽고, 없으면 `~/Pictures`로 간다.
#[cfg(unix)]
pub fn pictures_dir() -> PathBuf {
    if let Some(p) = read_user_dir("XDG_PICTURES_DIR") {
        return p;
    }
    home_dir().join("Pictures")
}

#[cfg(windows)]
pub fn pictures_dir() -> PathBuf {
    home_dir().join("Pictures")
}

#[cfg(unix)]
fn read_user_dir(key: &str) -> Option<PathBuf> {
    if let Some(p) = env_dir(key) {
        return Some(p);
    }
    let cfg = env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home_dir().join(".config"));
    let text = std::fs::read_to_string(cfg.join("user-dirs.dirs")).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let (name, value) = line.split_once('=')?;
        if name.trim() != key {
            continue;
        }
        let value = value.trim().trim_matches('"');
        let expanded = if let Some(rest) = value.strip_prefix("$HOME/") {
            home_dir().join(rest)
        } else if value == "$HOME" {
            home_dir()
        } else {
            PathBuf::from(value)
        };
        if !expanded.as_os_str().is_empty() {
            return Some(expanded);
        }
    }
    None
}

/// 기본 저장 폴더: 그림 폴더 아래 `quriCapture`.
pub fn default_save_dir() -> PathBuf {
    pictures_dir().join(APP_NAME)
}

/// 지금 실행 중인 실행 파일이 놓인 디렉터리.
///
/// 세 바이너리는 서로를 **자기 옆에서** 찾는다. Windows 판과 같은 규칙이고,
/// 빌드 디렉터리에서 바로 실행하든 `~/.local/bin`에 설치해 쓰든 똑같이
/// 동작하게 하려는 것이다.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 자기 옆의 형제 프로그램 경로. 파일이 없어도 경로는 돌려준다.
pub fn sibling_path(exe_name: &str) -> PathBuf {
    exe_dir().join(exe_name)
}

/// 중간 경로까지 포함해 디렉터리를 만든다. 이미 있으면 성공으로 친다.
pub fn ensure_dir(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(path)
}

/// 런타임 디렉터리를 만들고 0700으로 조인다. 소켓이 여기 생기므로 남이
/// 들여다볼 수 있으면 곤란하다.
#[cfg(unix)]
pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dir = runtime_dir();
    ensure_dir(&dir)?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    Ok(dir)
}

#[cfg(windows)]
pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    let dir = runtime_dir();
    ensure_dir(&dir)?;
    Ok(dir)
}

/// 경로를 사람이 읽는 문자열로. UTF-8이 아닌 경로도 깨지지 않게 손실 변환한다.
pub fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `~`로 시작하면 홈으로 펼친다. 설정 파일에 손으로 적어 넣는 사람을 위한 것.
pub fn expand_tilde(text: &str) -> PathBuf {
    if text == "~" {
        return home_dir();
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(text)
}

/// 반대로 홈 아래 경로를 `~/…`로 줄인다. 설정 창에 길게 늘어놓지 않으려는 것.
pub fn shrink_tilde(path: &Path) -> String {
    let home = home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.to_string_lossy()),
        _ => path.to_string_lossy().into_owned(),
    }
}

/// 파일명에 쓸 수 없는 글자를 걸러 낸다. 리눅스에서 금지된 것은 `/`와 NUL
/// 뿐이지만, 저장한 파일을 윈도우로 옮기는 일이 흔해서 그쪽 금지 문자까지
/// 같이 막는다.
pub fn sanitize_filename(name: &str) -> OsString {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => out.push('_'),
            c if (c as u32) < 0x20 => out.push('_'),
            c => out.push(c),
        }
    }
    let trimmed = out.trim_matches(|c: char| c == '.' || c.is_whitespace());
    OsString::from(if trimmed.is_empty() { "quriCapture" } else { trimmed })
}

//! 새 버전 확인과 자동 업데이트.
//!
//! ## 어디서 가져오나
//!
//! 깃허브 릴리스다. 배포 워크플로(`.github/workflows/release.yml`)가 태그를
//! 밀 때마다 OS 별 묶음과 `SHA256SUMS.txt` 를 올려 둔다. 여기서는 그
//! 이름 규칙을 그대로 믿는다 — 규칙이 바뀌면 [`asset_suffix`] 한 곳만
//! 고치면 된다.
//!
//! ## 스스로 바꿀 수 있는 설치와 아닌 설치
//!
//! | 설치 모양 | 자리 | 스스로 바꾸기 |
//! |---|---|---|
//! | Windows zip 을 푼 것 | 어디든 | 된다 |
//! | 리눅스 `.tar.gz` + `install.sh` | `~/.local/bin` | 된다 |
//! | 리눅스 `.deb` | `/usr/lib/quricapture` | 된다 (`pkexec` 로 묻고 `apt`) |
//!
//! `.deb` 로 깔았으면 `apt` 가 주인이다. 거기에 파일을 덮어쓰면 패키지
//! 관리자가 모르는 상태가 되고, 다음 `apt upgrade` 가 되돌려 놓는다. 그래서
//! 덮어쓰는 대신 **새 꾸러미를 `apt` 에게 넘긴다** — [`install_kind`] 가 그
//! 자리를 [`Install::Package`] 로 가려내고, 올리는 길은 `pkexec` 를 거친다.
//! 비밀번호를 받는 창은 폴킷이 띄우고 우리는 그 값을 만지지 않는다.
//! 사람이 눌렀을 때만 그 길로 간다 — 자동으로 돌면 아무도 부탁하지 않았는데
//! 비밀번호 창이 뜬다.
//!
//! ## 왜 새 실행 파일을 바로 덮어쓰지 않나
//!
//! 지금 돌고 있는 실행 파일이다. Windows 는 열려 있는 파일을 지우지
//! 못한다 — 다만 **이름은 바꿀 수 있다.** 그래서 옛것을 `.old-update` 로
//! 밀어 두고 새것을 그 자리에 놓는다. 다음에 뜰 때 [`sweep_leftovers`]
//! 가 치운다. 리눅스는 unlink 가 그냥 되지만, 되돌리기 위해 같은 길을
//! 쓴다 — 중간에 실패하면 이름을 도로 돌린다.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::common::{paths, sha256};
use crate::net;
use crate::{qc_info, qc_warn};

/// 릴리스를 올리는 저장소.
pub const REPO: &str = "quristyle/quriCaptures";

/// 사람이 직접 받아 가는 자리.
///
/// 깃허브 릴리스 페이지가 아니라 **배포 사이트**를 연다. 저쪽은 OS 를
/// 가려 받을 파일 하나를 내주는데, 깃허브 페이지는 네 자산과 체크섬이
/// 함께 널려 있어 어느 것을 받아야 하는지 고르게 만든다.
pub const DOWNLOAD_PAGE: &str = "https://jsini.co.kr/ko/downloads";

/// 옛 실행 파일을 밀어 둘 때 붙이는 꼬리.
const OLD_SUFFIX: &str = ".old-update";

/// 같은 폴더에 함께 있어야 하는 실행 파일들. 묶음에서 이 이름만 꺼낸다.
///
/// 확장자를 뺀 이름이다 — Windows 에서는 `.exe` 가 붙는다.
///
/// `qc_capture_test` 가 밑줄로도 들어 있는 것은 **옛 묶음이 그 이름으로
/// 나갔기 때문**이다 (v1.0.1 의 zip 을 풀어 확인했다). 둘 다 받아 두면
/// 옛 버전에서 올라올 때도 빠뜨리지 않는다 — 넣는 이름은 묶음에 적힌
/// 그대로를 쓴다.
const BINARIES: [&str; 5] =
    ["quriCapture", "quriEditor", "quriWatchdog", "qc-capture-test", "qc_capture_test"];

#[cfg(windows)]
const EXE: &str = ".exe";
#[cfg(not(windows))]
const EXE: &str = "";

// ---------------------------------------------------------------------------
// 버전
// ---------------------------------------------------------------------------

/// `1.2.3`. 앞의 `v` 와 뒤에 붙는 것(`-rc1` 등)은 떼고 읽는다.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        // `1.0.0-dev` 처럼 뒤에 붙는 것은 버린다. 비교에 쓰지 않는다.
        let s = s.split(['-', '+']).next()?;
        let mut it = s.split('.');
        let a = it.next()?.parse().ok()?;
        let b = it.next().unwrap_or("0").parse().ok()?;
        let c = it.next().unwrap_or("0").parse().ok()?;
        if it.next().is_some() {
            return None;
        }
        Some(Version(a, b, c))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// 지금 돌고 있는 버전.
pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 릴리스
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    /// 사람이 볼 릴리스 페이지.
    pub page: String,
    pub published: String,
    /// 이 OS 가 받을 묶음. 없으면 그 OS 자산이 아직 안 올라온 것이다.
    pub asset: Option<Asset>,
    /// 체크섬 목록. 없으면 크기만 보고 넘어간다.
    pub sums: Option<Asset>,
    /// `apt` 에게 넘길 꾸러미. 리눅스 릴리스에만 있다.
    pub deb: Option<Asset>,
}

impl Release {
    pub fn is_newer(&self) -> bool {
        self.version > current()
    }
}

/// `apt` 에게 넘길 꾸러미의 이름 꼬리. `release.yml` 의 이름 규칙과 짝이다.
pub const DEB_SUFFIX: &str = "_ubuntu24_amd64.deb";

/// 이 OS 의 묶음 파일 이름 꼬리. `release.yml` 의 이름 규칙과 짝이다.
pub fn asset_suffix() -> &'static str {
    #[cfg(windows)]
    {
        "-windows-x64.zip"
    }
    #[cfg(not(windows))]
    {
        "-ubuntu24-amd64.tar.gz"
    }
}

/// 가장 최근 릴리스를 읽어 온다. 새것인지 아닌지는 [`Release::is_newer`].
pub fn check() -> Result<Release, String> {
    if !net::available() {
        return Err("내려받을 도구가 없습니다 (curl 또는 wget)".into());
    }
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = net::get(&url)?;
    let text = String::from_utf8_lossy(&body);
    parse_release(&text)
}

/// 깃허브 응답에서 쓸 것만 꺼낸다. 시험하기 좋도록 따로 둔다.
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("응답을 읽지 못했습니다: {e}"))?;

    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    let version =
        Version::parse(&tag).ok_or_else(|| format!("버전을 알아볼 수 없습니다: {tag:?}"))?;

    let mut asset = None;
    let mut sums = None;
    let mut deb = None;
    if let Some(list) = v["assets"].as_array() {
        for a in list {
            let name = a["name"].as_str().unwrap_or("").to_string();
            let url = a["browser_download_url"].as_str().unwrap_or("").to_string();
            let size = a["size"].as_u64().unwrap_or(0);
            if url.is_empty() {
                continue;
            }
            let item = Asset { name: name.clone(), url, size };
            if name.ends_with(asset_suffix()) {
                asset = Some(item);
            } else if name == "SHA256SUMS.txt" {
                sums = Some(item);
            } else if name.ends_with(DEB_SUFFIX) {
                deb = Some(item);
            }
        }
    }

    Ok(Release {
        page: v["html_url"].as_str().unwrap_or("").to_string(),
        published: v["published_at"].as_str().unwrap_or("").chars().take(10).collect(),
        tag,
        version,
        asset,
        sums,
        deb,
    })
}

/// `SHA256SUMS.txt` 에서 한 파일의 해시를 찾는다. 줄 모양은 `<해시>  <이름>`.
pub fn hash_of(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let mut it = line.split_whitespace();
        let hash = it.next()?;
        let file = it.next().unwrap_or("").trim_start_matches('*');
        if file == name {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// 설치 자리
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// 우리가 바꿔도 되는 자리.
    Portable(PathBuf),
    /// `dpkg` 가 주인인 자리. 파일을 덮어쓰는 대신 **새 `.deb` 를 `apt` 에게
    /// 넘겨** 올린다. 그 길은 root 가 필요해서 `pkexec` 가 비밀번호를 묻는다.
    Package(PathBuf),
    /// 손댈 수 없는 자리. 이유를 들고 있다.
    Managed { dir: PathBuf, why: String },
}

impl Install {
    /// 받아서 바꾸는 길이 열려 있나. [`Install::Package`] 도 열려 있다 —
    /// 다만 비밀번호를 한 번 묻는다.
    pub fn can_update(&self) -> bool {
        !matches!(self, Install::Managed { .. })
    }

    /// 묻지 않고 **스스로** 바꿔도 되나. `.deb` 는 아니다 — 아무도 부탁하지
    /// 않았는데 비밀번호 창이 뜨면 그것이 더 놀랍다.
    pub fn can_update_silently(&self) -> bool {
        matches!(self, Install::Portable(_))
    }

    pub fn why_blocked(&self) -> Option<&str> {
        match self {
            Install::Managed { why, .. } => Some(why),
            _ => None,
        }
    }
}

/// 이 프로그램의 실행 파일 자리. **뜰 때 한 번 기억하고 그것만 쓴다.**
///
/// `current_exe()` 를 그때그때 부르면 안 된다. 리눅스에서 그것은 경로가
/// 아니라 **열어 둔 파일 그 자체**를 가리킨다(`/proc/self/exe`). 갈아
/// 끼우면서 옛 파일을 `.old-update` 로 밀면 그 뒤로는 밀어 둔 자리를
/// 돌려주고, `.deb` 로 올리면 파일이 아예 지워져 `(deleted)` 가 붙는다.
/// 그대로 다시 띄우면 **옛 판이 다시 뜨거나, 아무것도 안 뜬다.**
pub fn exe_path() -> PathBuf {
    EXE_PATH.get_or_init(|| std::env::current_exe().unwrap_or_default()).clone()
}

static EXE_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 뜨자마자 한 번 불러 [`exe_path`] 를 굳힌다. 갈아 끼운 **뒤에** 처음
/// 부르면 이미 늦다.
pub fn remember_exe() {
    let _ = exe_path();
}

/// 지금 실행 파일이 어디서 돌고 있고, 그 자리를 우리가 바꿔도 되는지.
pub fn install_kind() -> Install {
    let exe = exe_path();
    if exe.as_os_str().is_empty() {
        return Install::Managed {
            dir: PathBuf::new(),
            why: "실행 파일 자리를 알지 못합니다".into(),
        };
    }
    install_kind_at(&exe)
}

/// [`install_kind`] 의 속. 실행 파일 자리를 받아서 판정만 한다 — 진짜
/// 설치본을 가리켜 시험할 수 있도록 떼어 두었다.
pub fn install_kind_at(exe: &Path) -> Install {
    let dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();

    // 패키지가 깔리는 자리는 손대지 않는다. root 로 돌고 있어 **쓸 수
    // 있더라도** 마찬가지다 — 다음 `apt upgrade` 가 되돌려 놓는다.
    let s = dir.to_string_lossy();
    for prefix in ["/usr/lib/", "/usr/bin", "/usr/local/lib/", "/opt/"] {
        if s.starts_with(prefix) {
            // 덮어쓰지 않는다 — root 로 돌아 쓸 수 있더라도 다음
            // `apt upgrade` 가 되돌려 놓는다. 대신 새 `.deb` 를 `apt` 에게
            // 넘길 수 있으면 그 길로 간다.
            return match deb_route(exe) {
                Ok(()) => Install::Package(dir),
                Err(why) => Install::Managed { dir, why },
            };
        }
    }

    if let Err(e) = writable(&dir) {
        return Install::Managed { dir, why: format!("이 폴더에 쓸 수 없습니다: {e}") };
    }
    Install::Portable(dir)
}

/// `.deb` 로 깔린 것을 `apt` 로 올릴 수 있나. 안 되면 왜 안 되는지 돌려준다.
///
/// 셋 다 있어야 한다 — **그 실행 파일이 정말 패키지의 것**이고(손으로
/// `/opt` 에 풀어 둔 것을 `apt` 로 올리면 엉뚱한 자리에 새로 깔린다),
/// 비밀번호를 받아 줄 `pkexec` 가 있고, 올릴 `apt-get` 이 있어야 한다.
#[cfg(not(windows))]
fn deb_route(exe: &Path) -> Result<(), String> {
    let manual = "패키지로 깔린 자리입니다. 새 .deb 를 받아 apt 로 올려 주세요.";
    if !owned_by_dpkg(exe) {
        return Err(manual.into());
    }
    for tool in ["/usr/bin/pkexec", "/usr/bin/apt-get"] {
        if !Path::new(tool).exists() {
            return Err(format!("{manual} ({tool} 가 없습니다)"));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn deb_route(_exe: &Path) -> Result<(), String> {
    Err("패키지로 깔린 자리입니다.".into())
}

/// `dpkg -S` 가 이 파일의 주인을 안다면 패키지로 깔린 것이다.
#[cfg(not(windows))]
fn owned_by_dpkg(exe: &Path) -> bool {
    std::process::Command::new("dpkg")
        .arg("-S")
        .arg(exe)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(".quricapture-write-test");
    std::fs::write(&probe, b"x").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

// ---------------------------------------------------------------------------
// 받아서 갈아 끼우기
// ---------------------------------------------------------------------------

fn work_dir() -> PathBuf {
    paths::state_dir().join("update")
}

/// 내려받아 풀고, 실행 파일을 갈아 끼운다. 돌아오면 **다시 시작만 남는다.**
///
/// `on` 은 받는 동안 `(받은, 전체)` 로 불린다. `false` 를 돌려주면 그만둔다.
pub fn install(rel: &Release, on: net::OnProgress<'_>) -> Result<(), String> {
    let dir = match install_kind() {
        Install::Portable(d) => d,
        Install::Package(_) => return install_deb(rel, on),
        Install::Managed { why, .. } => return Err(why),
    };
    let asset = rel.asset.as_ref().ok_or("이 OS 용 묶음이 릴리스에 없습니다")?;

    let work = work_dir();
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    // ── 받기 ──
    let pack = work.join(&asset.name);
    qc_info!("업데이트를 내려받습니다: {}", asset.name);
    let got = net::download(&asset.url, &pack, on)?;
    if asset.size > 0 && got != asset.size {
        return Err(format!("크기가 다릅니다 (받은 {got}, 알려진 {})", asset.size));
    }

    // ── 확인 ──
    verify(rel, &pack, &asset.name)?;

    // ── 풀기 ──
    let staged = work.join("staged");
    std::fs::create_dir_all(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    extract(&pack, &staged)?;

    let found = collect_binaries(&staged);
    if !found.iter().any(|(n, _)| n.starts_with("quriCapture")) {
        return Err("묶음 안에서 quriCapture 를 찾지 못했습니다".into());
    }

    // ── 갈아 끼우기 ──
    swap(&found, &dir)
}

/// `.deb` 로 깔린 것을 `apt` 로 올린다. 파일을 우리가 옮기지 않는다 —
/// 꾸러미를 받아 확인한 뒤 `apt-get` 에게 넘기고 빠진다.
///
/// 그 자리는 root 만 쓸 수 있어 `pkexec` 를 거친다. 비밀번호를 받는 창은
/// 폴킷이 띄우고 **우리는 그 값을 보지도 만지지도 않는다.** 사람이 창을
/// 닫으면(코드 126) 아무 일도 없었던 것으로 돌아간다.
#[cfg(not(windows))]
fn install_deb(rel: &Release, on: net::OnProgress<'_>) -> Result<(), String> {
    let asset = rel
        .deb
        .as_ref()
        .ok_or("릴리스에 .deb 꾸러미가 없습니다. 받는 곳에서 직접 받아 주세요.")?;

    let work = work_dir();
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    let pack = work.join(&asset.name);
    qc_info!("업데이트 꾸러미를 내려받습니다: {}", asset.name);
    let got = net::download(&asset.url, &pack, on)?;
    if asset.size > 0 && got != asset.size {
        return Err(format!("크기가 다릅니다 (받은 {got}, 알려진 {})", asset.size));
    }
    verify(rel, &pack, &asset.name)?;

    // root 가 읽어야 한다. 받은 파일은 기본이 0600 이다.
    let _ = std::fs::set_permissions(&pack, std::os::unix::fs::PermissionsExt::from_mode(0o644));

    qc_info!("apt 에게 넘깁니다 (비밀번호를 묻습니다)");
    let out = std::process::Command::new("/usr/bin/pkexec")
        .arg("/usr/bin/apt-get")
        .arg("install")
        .arg("-y")
        // 깔아 둔 설정 파일은 그대로 둔다. 물어보면 아무도 못 본다.
        .arg("-o")
        .arg("Dpkg::Options::=--force-confold")
        .arg(&pack)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .map_err(|e| format!("pkexec 를 돌리지 못했습니다: {e}"))?;

    if out.status.success() {
        qc_info!("{} 으로 올렸습니다", rel.version);
        let _ = std::fs::remove_file(&pack);
        return Ok(());
    }

    // 126 은 사람이 비밀번호 창을 닫은 것이고, 127 은 폴킷이 아예 못 뜬
    // 것이다(원격 세션 등). 둘은 고장이 아니라 사정이라 그대로 적는다.
    Err(match out.status.code() {
        Some(126) => "비밀번호를 받지 못해 그만두었습니다.".into(),
        Some(127) => "권한을 올리지 못했습니다. 받는 곳에서 받아 직접 깔아 주세요.".into(),
        _ => {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let why = why.lines().last().unwrap_or("").trim().to_string();
            if why.is_empty() {
                "apt 가 꾸러미를 올리지 못했습니다.".into()
            } else {
                format!("apt 가 꾸러미를 올리지 못했습니다\n{why}")
            }
        }
    })
}

#[cfg(windows)]
fn install_deb(_rel: &Release, _on: net::OnProgress<'_>) -> Result<(), String> {
    Err("이 자리에서는 쓸 수 없습니다".into())
}

/// `SHA256SUMS.txt` 가 있으면 대조한다. 없으면 크기까지만 본 것으로
/// 끝낸다 — 없다고 업데이트를 막을 일은 아니다.
fn verify(rel: &Release, pack: &Path, name: &str) -> Result<(), String> {
    let Some(sums) = &rel.sums else {
        qc_warn!("SHA256SUMS.txt 가 없어 크기만 확인했습니다");
        return Ok(());
    };
    let text = match net::get(&sums.url) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            qc_warn!("체크섬 목록을 받지 못했습니다 ({e}) — 크기만 확인했습니다");
            return Ok(());
        }
    };
    let Some(want) = hash_of(&text, name) else {
        qc_warn!("체크섬 목록에 {name} 이 없습니다 — 크기만 확인했습니다");
        return Ok(());
    };
    let got = sha256::file_hex(pack)?;
    if got != want {
        return Err(format!("체크섬이 맞지 않습니다\n받은 것 {got}\n있어야 할 것 {want}"));
    }
    qc_info!("체크섬 확인 완료");
    Ok(())
}

/// Windows 는 `tar.exe`(bsdtar, Windows 10 1803+)가 zip 도 푼다. 리눅스는
/// 어디에나 `tar` 가 있다. 그래서 한 명령으로 둘 다 된다.
fn extract(pack: &Path, into: &Path) -> Result<(), String> {
    let out = std::process::Command::new("tar")
        .arg("-xf")
        .arg(pack)
        .arg("-C")
        .arg(into)
        .output()
        .map_err(|e| format!("tar 를 돌리지 못했습니다: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("묶음을 풀지 못했습니다: {why}"));
    }
    Ok(())
}

/// 푼 자리를 뒤져 우리 실행 파일만 모은다.
///
/// Windows zip 은 뿌리에 바로 있고, 리눅스 tar.gz 는 `<이름>/bin/` 아래에
/// 있다. 모양이 다르니 **이름으로 찾는다.**
fn collect_binaries(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
            if BINARIES.iter().any(|b| name == format!("{b}{EXE}")) {
                out.push((name.to_string(), p));
            }
        }
    }
    out.sort();
    out
}

/// 옛것을 밀어 두고 새것을 놓는다. 중간에 실패하면 **되돌린다.**
fn swap(found: &[(String, PathBuf)], dir: &Path) -> Result<(), String> {
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new(); // (옛 자리, 밀어 둔 자리)

    for (name, src) in found {
        let dst = dir.join(name);
        let old = dir.join(format!("{name}{OLD_SUFFIX}"));
        let _ = std::fs::remove_file(&old); // 지난번 찌꺼기

        if dst.exists() {
            if let Err(e) = std::fs::rename(&dst, &old) {
                rollback(&moved);
                return Err(format!("{} 를 비키지 못했습니다: {e}", dst.display()));
            }
            moved.push((dst.clone(), old));
        }
        if let Err(e) = std::fs::copy(src, &dst) {
            rollback(&moved);
            return Err(format!("{} 를 쓰지 못했습니다: {e}", dst.display()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755));
        }
    }
    qc_info!("실행 파일 {}개를 갈아 끼웠습니다", found.len());
    Ok(())
}

fn rollback(moved: &[(PathBuf, PathBuf)]) {
    for (dst, old) in moved.iter().rev() {
        let _ = std::fs::remove_file(dst);
        if let Err(e) = std::fs::rename(old, dst) {
            qc_warn!("되돌리지 못했습니다: {} ({e})", dst.display());
        }
    }
}

/// 지난 업데이트가 남긴 옛 실행 파일을 치운다. **프로그램이 뜰 때** 부른다
/// — 그때는 이미 새것이 돌고 있어 옛것을 잡고 있는 손이 없다.
pub fn sweep_leftovers() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if p.to_string_lossy().ends_with(OLD_SUFFIX) && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    if n > 0 {
        qc_info!("지난 업데이트가 남긴 파일 {n}개를 치웠습니다");
    }
    // 받아 둔 묶음도 꽤 크다. 갈아 끼운 다음에는 둘 이유가 없다.
    let _ = std::fs::remove_dir_all(work_dir());
}

// ---------------------------------------------------------------------------
// 뒷일 (UI 가 멈추지 않도록)
// ---------------------------------------------------------------------------

/// 지금 무엇을 하고 있나. 설정 창이 이것만 보고 그린다.
#[derive(Clone, Debug)]
pub enum Phase {
    Idle,
    Checking,
    /// 이미 최신이다.
    Latest(Version),
    /// 새것이 있다.
    Found(Box<Release>),
    Downloading { got: u64, total: u64 },
    /// 갈아 끼웠다. 다시 시작만 남았다.
    Done(Version),
    Failed(String),
}

/// 확인·내려받기를 **다른 실마리에서** 한다.
///
/// 같은 실마리에서 하면 몇 초에서 몇십 초 동안 창이 통째로 멎는다 —
/// 눌러도 반응이 없으니 사용자는 멈춘 줄 안다.
///
/// 속이 전부 `Arc` 라 복제본은 **같은 상태를 본다.** 그래서 상주 프로세스가
/// 하나를 쥐고 설정 창에 복제본을 넘긴다 — 둘이 따로 가지면 자동 업데이트가
/// 받는 동안 창에서 또 받기를 눌러 같은 자리에 둘이 쓰게 된다.
#[derive(Clone)]
pub struct Updater {
    phase: Arc<Mutex<Phase>>,
    busy: Arc<AtomicBool>,
    /// 바뀔 때마다 하나씩 오른다.
    ///
    /// 깨우는 것만으로는 **화면이 바뀌지 않는다** — 설정 창은 UI 이벤트가
    /// 와야 다시 그린다. 깨어난 루프가 "그릴 것이 생겼나" 를 물어볼 자리가
    /// 필요해서 둔 숫자다. 창은 마지막으로 그린 값을 들고 있다가 다르면
    /// 다시 그린다.
    gen: Arc<AtomicU64>,
    /// 일이 끝나면 메인 루프를 깨운다.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Updater {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Updater {
        Updater {
            phase: Arc::new(Mutex::new(Phase::Idle)),
            busy: Arc::new(AtomicBool::new(false)),
            gen: Arc::new(AtomicU64::new(0)),
            wake,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase.lock().map(|p| p.clone()).unwrap_or(Phase::Idle)
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// 지금까지 몇 번 바뀌었나. 마지막으로 그린 값과 다르면 다시 그릴 때다.
    pub fn generation(&self) -> u64 {
        self.gen.load(Ordering::Relaxed)
    }

    fn set(
        phase: &Arc<Mutex<Phase>>,
        gen: &Arc<AtomicU64>,
        wake: &Arc<dyn Fn() + Send + Sync>,
        p: Phase,
    ) {
        if let Ok(mut g) = phase.lock() {
            *g = p;
        }
        gen.fetch_add(1, Ordering::Relaxed);
        wake();
    }

    pub fn check(&self) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (phase, busy, wake) = (self.phase.clone(), self.busy.clone(), self.wake.clone());
        let gen = self.gen.clone();
        Self::set(&phase, &gen, &wake, Phase::Checking);
        std::thread::spawn(move || {
            let p = match check() {
                Ok(rel) if rel.is_newer() => Phase::Found(Box::new(rel)),
                Ok(rel) => Phase::Latest(rel.version),
                Err(e) => Phase::Failed(e),
            };
            Self::set(&phase, &gen, &wake, p);
            busy.store(false, Ordering::SeqCst);
        });
    }

    pub fn install(&self, rel: Release) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (phase, busy, wake) = (self.phase.clone(), self.busy.clone(), self.wake.clone());
        let gen = self.gen.clone();
        let total = rel.asset.as_ref().map(|a| a.size).unwrap_or(0);
        Self::set(&phase, &gen, &wake, Phase::Downloading { got: 0, total });
        std::thread::spawn(move || {
            let (p2, g2, w2) = (phase.clone(), gen.clone(), wake.clone());
            // 깨우는 데도 비용이 있으니 **눈에 보일 만큼 움직였을 때만** 알린다.
            let mut last = 0u64;
            let mut on = move |got: u64, reported: u64| {
                let total = if reported > 0 { reported } else { total };
                if got.saturating_sub(last) >= 256 * 1024 || (total > 0 && got == total) {
                    last = got;
                    Self::set(&p2, &g2, &w2, Phase::Downloading { got, total });
                }
                true
            };
            let version = rel.version;
            let p = match install(&rel, &mut on) {
                Ok(()) => Phase::Done(version),
                Err(e) => Phase::Failed(e),
            };
            Self::set(&phase, &gen, &wake, p);
            busy.store(false, Ordering::SeqCst);
        });
    }

    /// 자동 업데이트 한 바퀴. 확인하고, 새것이면 **묻지 않고 갈아 끼운다.**
    ///
    /// 손으로 누르는 길은 [`Phase::Found`] 에서 멈춰 사용자를 기다리지만
    /// 이쪽은 거기서 바로 내려받기로 넘어간다. [`Phase::Done`] 까지가
    /// 여기 몫이고, **그 판으로 바꿔 뜨는 것은 부르는 쪽**이 한다 — 언제가
    /// 괜찮은지는 창을 쥔 쪽만 안다.
    ///
    /// 스스로 바꿀 수 없는 자리(`.deb`)에서는 **아무 일도 하지 않는다.**
    /// 받아 봐야 놓을 데가 없고, 받는 동안 쓰는 사람 쪽 망을 공짜로 쓴다.
    ///
    /// 실패는 로그에만 남기고 화면은 [`Phase::Idle`] 로 되돌린다. 아무도
    /// 부탁하지 않은 일이라, 망이 한 번 끊겼다고 설정 창에 빨간 글씨를
    /// 띄워 둘 일은 아니다 — 손으로 누르는 길은 그대로 보여 준다.
    pub fn auto(&self) {
        // `.deb` 는 여기로 오지 않는다. 올리는 길은 있지만 비밀번호를
        // 묻는 길이라, 아무도 부탁하지 않았는데 창이 뜨면 안 된다.
        if !install_kind().can_update_silently() {
            return;
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (phase, busy, wake) = (self.phase.clone(), self.busy.clone(), self.wake.clone());
        let gen = self.gen.clone();
        Self::set(&phase, &gen, &wake, Phase::Checking);
        std::thread::spawn(move || {
            let p = match check() {
                Ok(rel) if rel.is_newer() => {
                    let version = rel.version;
                    let total = rel.asset.as_ref().map(|a| a.size).unwrap_or(0);
                    qc_info!("자동 업데이트: {version} 을 받습니다");
                    Self::set(&phase, &gen, &wake, Phase::Downloading { got: 0, total });
                    let (p2, g2, w2) = (phase.clone(), gen.clone(), wake.clone());
                    let mut last = 0u64;
                    let mut on = move |got: u64, reported: u64| {
                        let total = if reported > 0 { reported } else { total };
                        if got.saturating_sub(last) >= 256 * 1024 || (total > 0 && got == total) {
                            last = got;
                            Self::set(&p2, &g2, &w2, Phase::Downloading { got, total });
                        }
                        true
                    };
                    match install(&rel, &mut on) {
                        Ok(()) => {
                            qc_info!("자동 업데이트: {version} 로 갈아 끼웠습니다");
                            Phase::Done(version)
                        }
                        Err(e) => {
                            qc_warn!("자동 업데이트에 실패했습니다: {e}");
                            Phase::Idle
                        }
                    }
                }
                Ok(rel) => Phase::Latest(rel.version),
                Err(e) => {
                    qc_warn!("자동 업데이트 확인에 실패했습니다: {e}");
                    Phase::Idle
                }
            };
            Self::set(&phase, &gen, &wake, p);
            busy.store(false, Ordering::SeqCst);
        });
    }

    /// 「최신 버전으로 업데이트」 한 번에 끝낸다.
    ///
    /// [`Updater::auto`] 와 하는 일은 같고 **실패를 숨기지 않는다**는 것만
    /// 다르다. 저쪽은 아무도 부탁하지 않은 일이라 조용히 접지만, 이쪽은
    /// 사람이 단추를 누른 것이라 안 되면 왜 안 되는지 화면에 떠야 한다.
    ///
    /// 끝나면 [`Phase::Done`] 이다. 다시 뜨는 것은 부르는 쪽이 한다.
    pub fn update_now(&self) {
        if self.busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let (phase, busy, wake) = (self.phase.clone(), self.busy.clone(), self.wake.clone());
        let gen = self.gen.clone();
        Self::set(&phase, &gen, &wake, Phase::Checking);
        std::thread::spawn(move || {
            let p = match check() {
                Ok(rel) if rel.is_newer() => {
                    // 받을 묶음이 없으면 받는 시늉도 하지 않는다. 이 OS 용
                    // 자산이 빠진 릴리스가 실제로 있었다.
                    // 받을 것이 자리마다 다르다 — `.deb` 로 깔렸으면 꾸러미다.
                    let kind = install_kind();
                    let want = if matches!(kind, Install::Package(_)) {
                        rel.deb.as_ref()
                    } else {
                        rel.asset.as_ref()
                    };
                    if let Some(why) = kind.why_blocked() {
                        Phase::Failed(why.to_string())
                    } else if want.is_none() {
                        Phase::Failed(format!(
                            "{} 릴리스에 이 자리에서 쓸 묶음이 없습니다. 받는 곳에서 직접 받아 주세요.",
                            rel.version
                        ))
                    } else {
                        let version = rel.version;
                        let total = want.map(|a| a.size).unwrap_or(0);
                        Self::set(&phase, &gen, &wake, Phase::Downloading { got: 0, total });
                        let (p2, g2, w2) = (phase.clone(), gen.clone(), wake.clone());
                        let mut last = 0u64;
                        let mut on = move |got: u64, reported: u64| {
                            let total = if reported > 0 { reported } else { total };
                            if got.saturating_sub(last) >= 256 * 1024 || (total > 0 && got == total)
                            {
                                last = got;
                                Self::set(&p2, &g2, &w2, Phase::Downloading { got, total });
                            }
                            true
                        };
                        match install(&rel, &mut on) {
                            Ok(()) => Phase::Done(version),
                            Err(e) => Phase::Failed(e),
                        }
                    }
                }
                Ok(rel) => Phase::Latest(rel.version),
                Err(e) => Phase::Failed(e),
            };
            Self::set(&phase, &gen, &wake, p);
            busy.store(false, Ordering::SeqCst);
        });
    }

    pub fn reset(&self) {
        if !self.busy() {
            Self::set(&self.phase, &self.gen, &self.wake, Phase::Idle);
        }
    }
}

/// 뜨고 나서 첫 자동 확인까지 기다리는 시간.
///
/// 로그인하자마자 묻지 않는다. 그때는 데스크톱이 한꺼번에 뜨느라 바쁘고,
/// 망도 아직 안 붙었을 수 있다.
pub const AUTO_FIRST_DELAY: std::time::Duration = std::time::Duration::from_secs(90);

/// 그다음부터 다시 물어보는 간격.
///
/// 이것은 **로그인하면 떠서 종일 떠 있는** 프로그램이라 하루에 한 번이면
/// 늦고, 한 시간마다는 얻는 것 없이 깃허브를 두드린다.
pub const AUTO_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// 새 실행 파일로 다시 시작한다. 부르는 쪽은 곧바로 자기 루프를 끝내야 한다.
pub fn restart() -> Result<(), String> {
    let exe = exe_path();
    if exe.as_os_str().is_empty() {
        return Err("실행 파일 자리를 알지 못해 다시 시작하지 못했습니다".into());
    }
    std::process::Command::new(exe)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("다시 시작하지 못했습니다: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 복제본은 **같은 상태**를 본다. 따로 가지면 자동 업데이트가 받는
    /// 동안 설정 창이 그것을 모르고 같은 자리에 두 번째 내려받기를 건다.
    #[test]
    fn 복제한_업데이터는_같은_상태를_본다() {
        let a = Updater::new(Arc::new(|| {}));
        let b = a.clone();
        assert_eq!(a.generation(), b.generation());
        assert_eq!(a.busy(), b.busy());

        let before = b.generation();
        a.reset();
        assert_eq!(b.generation(), before + 1, "한쪽에서 바꾼 것이 다른 쪽에 안 보인다");
    }

    /// 뜨자마자 묻지 않는다. 그때는 데스크톱이 한꺼번에 뜨느라 바쁘고 망도
    /// 아직 안 붙었을 수 있다. 그리고 간격은 첫 기다림보다 길어야 한다.
    #[test]
    fn 자동_확인_주기가_제정신이다() {
        assert!(AUTO_FIRST_DELAY >= std::time::Duration::from_secs(30));
        assert!(AUTO_INTERVAL > AUTO_FIRST_DELAY);
        assert!(AUTO_INTERVAL <= std::time::Duration::from_secs(24 * 60 * 60));
    }

    #[test]
    fn 버전을_읽는다() {
        assert_eq!(Version::parse("1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("v1.0.1"), Some(Version(1, 0, 1)));
        assert_eq!(Version::parse("2.0"), Some(Version(2, 0, 0)));
        assert_eq!(Version::parse("0.0.0-dev"), Some(Version(0, 0, 0)));
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert_eq!(Version::parse("없음"), None);
    }

    #[test]
    fn 버전을_크기로_견준다() {
        assert!(Version(1, 0, 1) > Version(1, 0, 0));
        assert!(Version(1, 0, 0) > Version(0, 9, 9));
        assert!(Version(0, 2, 0) > Version(0, 1, 9));
        // 10 을 9 보다 작게 보던 문자열 비교의 함정.
        assert!(Version(0, 10, 0) > Version(0, 9, 0));
    }

    #[test]
    fn 릴리스에서_이_os_의_묶음을_고른다() {
        let json = r#"{
          "tag_name": "v1.0.1",
          "html_url": "https://github.com/quristyle/quriCaptures/releases/tag/v1.0.1",
          "published_at": "2026-12-05T15:48:28Z",
          "assets": [
            {"name":"quriCapture-1.0.1-ubuntu24-amd64.tar.gz","browser_download_url":"https://x/t.tar.gz","size":11},
            {"name":"quriCapture-1.0.1-windows-x64.zip","browser_download_url":"https://x/w.zip","size":22},
            {"name":"quricapture_1.0.1_ubuntu24_amd64.deb","browser_download_url":"https://x/d.deb","size":33},
            {"name":"SHA256SUMS.txt","browser_download_url":"https://x/s.txt","size":44}
          ]
        }"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, Version(1, 0, 1));
        assert_eq!(r.published, "2026-12-05");
        assert!(r.sums.is_some());
        let a = r.asset.expect("이 OS 묶음이 있어야 한다");
        assert!(a.name.ends_with(asset_suffix()), "{}", a.name);
        // .deb 를 집어 오면 안 된다 — 이름 끝이 꼬리와 다르다.
        assert!(!a.name.ends_with(".deb"));
    }

    #[test]
    fn 자산이_없는_릴리스도_읽힌다() {
        let r = parse_release(r#"{"tag_name":"v9.9.9","assets":[]}"#).unwrap();
        assert!(r.asset.is_none());
        assert!(r.deb.is_none());
        assert!(r.is_newer());
    }

    /// 실행 파일 자리는 **한 번 굳으면 안 바뀐다.** 갈아 끼우면 옛 파일이
    /// `.old-update` 로 밀리고 `.deb` 로 올리면 아예 지워지는데, 그때
    /// `current_exe()` 는 밀어 둔 자리나 `… (deleted)` 를 돌려준다. 그대로
    /// 다시 띄우면 옛 판이 뜨거나 아무것도 안 뜬다.
    #[test]
    fn 실행_파일_자리는_굳는다() {
        remember_exe();
        let a = exe_path();
        assert!(!a.as_os_str().is_empty());
        assert_eq!(a, exe_path(), "물을 때마다 달라지면 안 된다");
    }

    #[test]
    fn 자리마다_할_수_있는_일이_다르다() {
        let portable = Install::Portable("/home/x/.local/bin".into());
        assert!(portable.can_update());
        assert!(portable.can_update_silently());
        assert!(portable.why_blocked().is_none());

        // `.deb` — 올릴 수는 있지만 **묻고 나서**다. 자동으로 돌면 아무도
        // 부탁하지 않았는데 비밀번호 창이 뜬다.
        let pkg = Install::Package("/usr/lib/quricapture".into());
        assert!(pkg.can_update());
        assert!(!pkg.can_update_silently());
        assert!(pkg.why_blocked().is_none(), "막힌 것이 아니라 묻는 것이다");

        let managed = Install::Managed { dir: "/opt/x".into(), why: "그래서".into() };
        assert!(!managed.can_update());
        assert!(!managed.can_update_silently());
        assert_eq!(managed.why_blocked(), Some("그래서"));
    }

    #[test]
    fn 체크섬_목록에서_한_줄을_찾는다() {
        let s = "aa11  quriCapture-1.0.1-windows-x64.zip\nbb22  SHA256SUMS.txt\n";
        assert_eq!(hash_of(s, "quriCapture-1.0.1-windows-x64.zip"), Some("aa11".into()));
        assert_eq!(hash_of(s, "없는파일"), None);
    }
}

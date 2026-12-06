//! 세 실행 파일의 빌드 스크립트가 함께 쓴다. **Windows 에서만 일한다.**
//!
//! 심는 것이 둘이다.
//!
//! | | 없으면 |
//! |---|---|
//! | 매니페스트 | 글자가 흐려지고(PerMonitorV2 없음) 한글 경로가 깨진다(UTF-8 코드페이지 없음) |
//! | 아이콘 | 탐색기와 작업 표시줄에 기본 아이콘이 뜬다 |
//!
//! ## 둘을 다르게 심는다
//!
//! **매니페스트는 순수 Rust 로 심는다**(`embed-manifest`). 링커에게 바로
//! 넘기므로 Windows SDK 도 `rc.exe` 도 필요 없다. 이쪽이 중요한 쪽이다 —
//! DPI 인식이 빠지면 멀티모니터에서 좌표가 어긋나고 글자가 뭉개진다.
//!
//! **아이콘은 리소스 컴파일러가 있어야 심는다**(`embed-resource` → `rc.exe`).
//! 그래서 **없으면 경고만 남기고 넘어간다.** 이 저장소의 약속 하나가
//! "`cargo build` 하나로 끝난다" 인데, 아이콘 때문에 SDK 를 요구하면 그
//! 약속이 깨진다. CI 러너와 Visual Studio 가 깔린 개발 PC 에는 `rc.exe` 가
//! 있으므로 배포본에는 아이콘이 들어간다.
//!
//! 원본 `.ico` 는 저장소 루트의 `docs/favicon_quri_capture.ico` 하나다.
//! 우분투 판도 같은 파일을 실행 파일에 박아 넣으므로(`qc_core::app::icon`),
//! 디자인을 손보면 두 판에 같이 반영된다.

/// 빌드 스크립트에서 한 번 부른다.
///
/// **`cfg(windows)` 로 가르면 안 된다.** 빌드 스크립트는 *만드는 쪽*
/// 컴퓨터에서 돌므로 그 cfg 는 호스트를 말한다. Windows 에서
/// `--target x86_64-unknown-linux-gnu` 로 검사할 때 그 둘이 어긋나서,
/// 리눅스 바이너리에 Windows 매니페스트를 심으려다 빌드가 선다.
/// 실제로 `check-linux.sh` 가 그걸로 깨졌다.
///
/// 노려야 하는 것은 **만들어지는 쪽**이고, cargo 가 그 값을
/// `CARGO_CFG_TARGET_OS` 로 넘겨 준다.
pub fn embed() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    #[cfg(windows)]
    windows_impl::run();
}

// 모듈 자체는 호스트가 Windows 일 때만 컴파일된다 — `embed-manifest` 와
// `embed-resource` 가 Windows 호스트 API 를 쓰기 때문이다. 우분투에서
// `--target …-windows-gnu` 로 **타입 검사**할 때는 여기가 통째로 빠지는데,
// 검사에는 리소스가 필요 없으므로 상관없다. 실제 Windows 실행 파일은
// Windows 에서 만든다.
#[cfg(windows)]
mod windows_impl {
    use std::path::{Path, PathBuf};

    /// 이 크레이트에서 저장소 루트까지. `crates/qc-winres` 이므로 두 칸.
    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    pub fn run() {
        let root = repo_root();
        let res = root.join("packaging").join("windows").join("res");
        let manifest = res.join("app.manifest");
        let rc = res.join("app.rc");

        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rerun-if-changed={}", rc.display());
        println!(
            "cargo:rerun-if-changed={}",
            root.join("docs").join("favicon_quri_capture.ico").display()
        );

        embed_manifest(&manifest);
        embed_icon(&rc);
    }

    /// 매니페스트. 우리 `app.manifest` 를 **그대로** 심는다 —
    /// `embed-manifest` 가 기본값으로 만들어 주는 것이 아니라, C++ 판이
    /// 쓰던 그 파일이다. 실패하면 **빌드를 세운다**: 조용히 빠지면
    /// "글자가 왜 흐리지" 를 한참 뒤에 발견하게 된다.
    fn embed_manifest(path: &Path) {
        embed_manifest::embed_manifest_file(path)
            .unwrap_or_else(|e| panic!("매니페스트를 심지 못했습니다 ({}): {e}", path.display()));
    }

    /// 아이콘. 리소스 컴파일러가 없으면 경고만 남기고 넘어간다 (머리말).
    fn embed_icon(rc: &Path) {
        match embed_resource::compile(rc, embed_resource::NONE).manifest_optional() {
            Ok(()) => {}
            Err(e) => println!(
                "cargo:warning=아이콘을 심지 못했습니다 ({e}). \
                 리소스 컴파일러(rc.exe)가 없으면 실행 파일에 기본 아이콘이 붙습니다 \
                 — 동작에는 영향이 없습니다."
            ),
        }
    }
}

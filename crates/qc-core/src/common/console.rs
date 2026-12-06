//! 창 없는 프로그램이 터미널에 글을 쓰는 길.
//!
//! 세 실행 파일은 창도 콘솔도 없이 뜬다. 리눅스에서는 그게 아무 문제가
//! 없다 — 터미널에서 띄우면 표준 출력이 그대로 그 터미널로 간다.
//!
//! **Windows 는 다르다.** GUI 서브시스템으로 링크한 프로그램은 콘솔이
//! 아예 없어서, `println!` 이 갈 곳이 없다. `quriCapture.exe --version` 을
//! 터미널에서 쳐도 **아무것도 안 나오고 프롬프트만 돌아온다.** C++ 판이
//! 그랬고, 우분투에서만 `--version` 을 확인하던 CI 가 그걸 가려 주고
//! 있었다.
//!
//! `AttachConsole(ATTACH_PARENT_PROCESS)` 가 **부모의 콘솔을 빌린다.**
//! 터미널에서 띄웠으면 그 터미널이 붙고, 탐색기나 자동 실행으로 떴으면
//! 붙을 콘솔이 없어 조용히 실패한다 — 그게 맞는 동작이다.
//!
//! GUI 서브시스템을 버리고 콘솔 서브시스템으로 가면 반대 문제가 생긴다.
//! 트레이 아이콘을 두 번 눌러 띄울 때마다 **검은 창이 번쩍인다.**

/// 명령줄 인자가 있으면 부모의 콘솔을 빌린다. 없으면 아무 일도 하지 않는다.
///
/// `main` 의 맨 앞에서 한 번 부른다. 인자를 보고 판단하는 것은, 평소 실행
/// (인자 없음)에서 쓸데없이 콘솔을 건드리지 않으려는 것이다.
pub fn attach_if_cli() {
    if std::env::args().nth(1).is_none() {
        return;
    }
    attach();
}

#[cfg(unix)]
fn attach() {}

#[cfg(windows)]
fn attach() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        // 실패해도 할 일이 없다 — 붙을 콘솔이 없다는 뜻이고, 그때는
        // 로그 파일이 유일한 기록이 된다.
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

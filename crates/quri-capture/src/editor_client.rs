//! 편집 창 프로세스를 띄우고 이미지를 넘긴다. Windows 판의 EditorClient 자리.
//!
//! ## 왜 편집 창이 다른 프로세스인가
//!
//! Windows 판에서 나눈 이유는 "캡처 쪽이 드라이버와 OS 깊은 곳을 건드려서
//! 거기서 한 번 넘어지면 편집 중이던 그림까지 같이 사라진다"였다. Rust로
//! 옮기면서 그 위험 자체는 많이 줄었지만(메모리 오류로 통째로 죽는 길이
//! 막혔다), 나눠 두는 이유는 그대로 남는다.
//!
//! - 캡처 쪽은 **전역 입력을 잡고 있다**. 오버레이가 키보드와 포인터를
//!   쥐고 있는 동안 편집 창이 같은 프로세스에 있으면 서로 입력을 뺏는다.
//! - 캡처 쪽은 트레이에 **종일 떠 있어야 한다**. 편집 창이 쓰는 메모리
//!   (탭마다 수십 MB)를 그 프로세스가 계속 들고 있을 이유가 없다.
//! - 사용자가 캡처를 끝내도 **편집 창은 남아야 한다**.
//!
//! 그래서 넘길 때 **두 번 갈라져 나가** 부모-자식 관계를 끊는다
//! (`watchdog::launch_sibling`의 `detach`). 캡처 프로세스가 어떻게 끝나든
//! 편집 창은 그대로 남는다.

use std::time::{Duration, Instant};

use qc_core::app::watchdog;
use qc_core::image::CpuImage;
use qc_core::ipc::{client, Endpoint, MsgType};
use qc_core::{qc_info, qc_warn};

/// 편집 창에 그림 한 장을 넘긴다.
///
/// 떠 있지 않으면 띄우고 소켓이 설 때까지 잠깐 기다린다. 실패하면 `Err`를
/// 돌려주고, 호출한 쪽은 **평소 경로(클립보드·파일)로 되돌아간다** —
/// 편집 창을 못 띄웠다고 캡처가 통째로 사라지면 안 된다.
///
/// `on_top` 은 설정의 「편집 창을 항상 위에」다. 떠 있던 편집 창은 그 값을
/// 모르므로 그림보다 먼저 알려 준다.
pub fn open_image(image: &CpuImage, label: &str, stroke_smoothing: i32, on_top: bool) -> Result<(), String> {
    let socket = Endpoint::Editor;

    if !watchdog::is_editor_running() {
        qc_info!("편집 창을 띄웁니다");
        watchdog::launch_sibling(watchdog::EDITOR_BIN, &[], true)
            .map_err(|e| format!("편집 창을 띄우지 못했습니다: {e}"))?;

        // 소켓이 설 때까지 기다린다. 실측으로 기동 40~90ms, D3D 대신
        // X11 자원을 잡는 데 30~60ms 더 든다.
        let deadline = Instant::now() + Duration::from_millis(3000);
        let mut ready = false;
        while Instant::now() < deadline {
            if client::ping(socket) {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if !ready {
            return Err("편집 창이 3초 안에 뜨지 않았습니다".into());
        }
    }

    set_on_top(on_top);

    // 편집 창이 받자마자 제 창을 앞으로 올린다. 그러려면 방금 입력을 받은
    // 우리가 허락해 둬야 한다 (`qc_ui::allow_foreground_handoff` 참고).
    qc_ui::allow_foreground_handoff();

    // 넘기는 데 걸리는 시간은 그림 크기에 비례한다. 8K 두 장을 합친
    // 253MB까지 생각하면 넉넉히 둬야 한다.
    client::send(socket, MsgType::OpenImage, label, Some(image), stroke_smoothing, Duration::from_secs(20))
}

/// 편집 창이 지금 떠 있는지.
pub fn is_running() -> bool {
    watchdog::is_editor_running()
}

/// 떠 있는 편집 창을 앞으로 가져온다. **띄우지는 않는다** —
/// 띄울 그림이 없는 자리에서 부르는 길이라 여기서 띄우면 탭 없는 창이
/// 떴다가 스스로 접힌다.
pub fn raise() -> Result<(), String> {
    qc_ui::allow_foreground_handoff();
    client::send(Endpoint::Editor, MsgType::Raise, "", None, 0, Duration::from_millis(500))
}

/// 캡처하는 동안 편집 창을 치웠다(`false`) 되돌린다(`true`).
///
/// 편집 창은 **다른 프로세스**라 `Ui` 로는 손이 닿지 않는다. 그냥 두면
/// 영역을 고르는 화면 위에 그대로 떠서 찍으려는 것을 가린다.
///
/// 떠 있지 않으면 보낼 곳이 없으니 조용히 지나간다. 짧게 끊는 것은 이
/// 길이 캡처 시작을 **막고 서 있기** 때문이다 — 편집 창이 대답하지 않는다고
/// 캡처가 1초씩 멎으면 안 된다.
pub fn set_visible(show: bool) {
    if !watchdog::is_editor_running() {
        return;
    }
    let v = if show { 1 } else { 0 };
    if let Err(e) = client::send(
        Endpoint::Editor,
        MsgType::SetVisible,
        "",
        None,
        v,
        Duration::from_millis(300),
    ) {
        qc_warn!("편집 창을 {}하지 못했습니다: {e}", if show { "되돌리기" } else { "치우기" });
    }
}

/// 떠 있는 편집 창에 「항상 위에」를 켜고 끄라고 알린다.
///
/// 떠 있지 않으면 지나간다 — 새로 뜨는 편집 창은 설정 파일에서 읽는다.
pub fn set_on_top(on: bool) {
    if !watchdog::is_editor_running() {
        return;
    }
    if let Err(e) = client::send(
        Endpoint::Editor,
        MsgType::SetOnTop,
        "",
        None,
        if on { 1 } else { 0 },
        Duration::from_millis(300),
    ) {
        qc_warn!("편집 창의 「항상 위에」를 바꾸지 못했습니다: {e}");
    }
}

/// 편집 창이 실제로 쓸 수 있는 상태인지. 설정 창이 안내를 적는 데 쓴다.
pub fn editor_available() -> bool {
    qc_core::common::paths::sibling_path(watchdog::EDITOR_BIN).is_file()
}

pub fn warn_if_missing() {
    if !editor_available() {
        qc_warn!(
            "{} 를 자기 옆에서 찾지 못했습니다 — 편집 모드 대신 평소 경로로 갑니다",
            watchdog::EDITOR_BIN
        );
    }
}

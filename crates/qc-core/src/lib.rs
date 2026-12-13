// ---------------------------------------------------------------------------
// qc-core — 세 바이너리가 함께 쓰는 코드.
//
// quriCapture(본체) · quriEditor(편집 창) · quriWatchdog(감시자)는 프로세스가
// 다르지만 설정 파일도 같고, 이미지도 같은 방식으로 굽고, 창도 같은 렌더러로
// 그리고, 서로를 잇는 전문 규약도 하나다. 여기 모아 두고 셋이 링크한다.
//
// Windows 판의 qc_core 정적 라이브러리와 같은 자리다.
// ---------------------------------------------------------------------------

pub mod common;
pub mod image;
pub mod io;
pub mod app;
pub mod ipc;
pub mod net;
pub mod ocr;
pub mod render;

// ---------------------------------------------------------------------------
// 플랫폼 나눔
//
// 편집기를 두 OS에서 같은 코드로 돌리기로 하면서 이 크레이트가 Windows에서도
// 컴파일돼야 해졌다. X11에 직접 묶인 것(캡처 코어, 창·표면·키보드, 클립보드)은
// `cfg(unix)`로 가르고, 나머지(문서 모델이 쓰는 이미지 타입, 설정, 인코딩,
// 전문 규약, 테마·위젯·글꼴)는 양쪽에서 그대로 쓴다.
//
// 캡처 본체(quriCapture)는 여전히 유닉스 전용이다 — 거기가 진짜로 OS마다
// 다른 부분(WGC vs X11, 트레이, 전역 단축키)이고, 공유해서 얻을 것이 적다.
// ---------------------------------------------------------------------------

/// 세 프로그램이 공유하는 제품 이름. 설정 디렉터리·로그 파일·D-Bus 이름·
/// 소켓 경로가 전부 여기서 갈라져 나온다.
pub const APP_NAME: &str = "quriCapture";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 만든 사람과 닿는 길. 설정 창의 「제작자」 묶음이 쓴다.
///
/// 여기 한 곳에 둔 것은 **이런 글자가 흩어지면 하나만 바뀔 때 나머지가
/// 남기 때문**이다. 내려받는 자리(`app::update::DOWNLOAD_PAGE`)도 같은
/// 집이라 주소가 바뀌면 둘을 같이 봐야 한다.
pub const AUTHOR_NAME: &str = "quristyle";
pub const AUTHOR_MAIL: &str = "quristyle@gmail.com";
pub const HOMEPAGE: &str = "https://jsini.co.kr";
/// 문의 창구. 편지보다 이쪽이 편한 사람이 있다.
pub const CONTACT_PAGE: &str = "https://jsini.co.kr/ko/contact";

//! X11 화면 캡처 엔진.
//!
//! Windows 판은 WGC → DXGI 중복화 → GDI 세 단으로 폴백했다. X11에서는 그
//! 구조가 필요 없다 — 루트 창의 GetImage가 이미 합성이 끝난 프레임버퍼를
//! 주기 때문이다. 대신 다른 축으로 갈라진다.
//!
//! | 무엇을 가르나 | Windows | X11 |
//! |---|---|---|
//! | 가속 화면이 검게 나오는 문제 | WGC/DXGI vs GDI | **생기지 않는다** |
//! | 픽셀을 나르는 속도 | (GPU에 둔다) | MIT-SHM vs XGetImage |
//! | 가려진 창 한 장 | WGC | XComposite |
//!
//! 이 크레이트는 **우분투 전용**이다. X11에만 있는 일이고 Windows 대응은
//! `quriCapture_win`(C++)이 따로 맡는다. X11 연결과 픽셀 배치 변환은
//! `qc_ui::x11`에서 가져다 쓴다 — 편집기의 X11 백엔드와 같은 연결 코드를
//! 두 벌 두지 않으려는 것이다.

pub mod backend;
pub mod composite;
pub mod cursor;
pub mod monitor;
pub mod service;
pub mod window_detector;

pub use monitor::MonitorInfo;
pub use service::{CaptureOptions, CaptureResult, CaptureService};
pub use window_detector::WindowInfo;

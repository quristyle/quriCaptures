//! 그릴 것을 CPU에서 만드는 공용층 — 색·글꼴·테마·위젯·픽셀 변환.
//!
//! 전부 OS를 모른다. 창에 올리고 입력을 받는 일(X11 표면·창·키보드)은
//! `qc-ui` 크레이트가 맡는다 — 전에는 여기 같이 있었는데, 그 때문에
//! `qc-core`가 통째로 X11에 묶여 Windows에서 컴파일되지 않았다.
pub mod color;
pub mod font;
pub mod pixels;
pub mod scale;
pub mod theme;
pub mod widgets;

pub use font::{FontSet, SharedFonts};
pub use scale::ui_scale;

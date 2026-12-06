//! X11 백엔드의 속살.
//!
//! `qc-core`의 `render/`와 `io/clipboard`에 있던 것을 그대로 옮겨 왔다.
//! 창을 만들고, 픽셀을 올리고, 키를 읽고, 클립보드 주인 노릇을 하는 코드는
//! 전부 X11 프로토콜에 직접 묶여 있어서 "OS를 모르는 코드"와 한 크레이트에
//! 둘 이유가 없었다.
//!
//! `qc-ui`의 [`Ui`](crate::Ui) API만 쓰면 이 모듈을 볼 일이 없다. 밖으로
//! 열어 둔 것은 **캡처 본체(`quriCapture`)** 때문이다. 선택 오버레이·핀·
//! 히스토리 창은 X11에만 있고 한 번도 Windows로 갈 일이 없어서, 중립 API로
//! 감싸는 대신 여기를 그대로 쓴다.

pub mod clipboard;
pub mod conn;
pub mod keyboard;
pub mod surface;
pub mod window;

pub use clipboard::Clipboard;
pub use conn::{convert, pointer_position, xft_dpi, PixelLayout, SharedX11, X11};
pub use keyboard::Keyboard;
pub use surface::Surface;
pub use window::{WindowKind as X11WindowKind, WindowOptions as X11WindowOptions};

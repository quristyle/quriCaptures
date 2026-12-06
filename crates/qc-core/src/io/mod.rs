// X11 셀렉션 주인 노릇. Windows 클립보드는 성질이 달라(OS가 보관한다)
// qc-ui 쪽에서 따로 구현한다.
/// **유닉스 전용.** 안쪽이 `zenity` 와 `xdg-open` 이라 Windows 에서는
/// 부르는 족족 조용히 아무 일도 안 한다 — 실제로 그렇게 됐었다. 트레이
/// 메뉴의 「저장 폴더 열기」가 `xdg-open` 을 띄우려다 말았고, 설정창의
/// 「찾아보기…」는 `available()` 이 거짓이라 단추째 사라져 있었다.
///
/// 양쪽에서 쓸 것은 [`qc_ui::dialogs`] 다. 그쪽이 OS 별 구현을 갈라 쥔다.
/// 여기 `cfg` 를 박아 두면 Windows 쪽에서 잘못 집었을 때 **링크가 아니라
/// 컴파일에서** 걸린다.
#[cfg(unix)]
pub mod dialogs;
pub mod file_namer;
pub mod image_encoder;
pub mod save_queue;

pub use image_encoder::ImageFormat;
pub use save_queue::SaveQueue;

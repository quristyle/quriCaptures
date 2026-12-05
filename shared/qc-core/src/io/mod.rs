// X11 셀렉션 주인 노릇. Windows 클립보드는 성질이 달라(OS가 보관한다)
// qc-ui 쪽에서 따로 구현한다.
pub mod dialogs;
pub mod file_namer;
pub mod image_encoder;
pub mod save_queue;

pub use image_encoder::ImageFormat;
pub use save_queue::SaveQueue;

//! 프로세스 사이 전문.
//!
//! 유닉스에서는 도메인 소켓, Windows에서는 명명 파이프를 쓴다. 전문 형식은
//! 두 OS가 같아야 한다 — Windows에서는 **기존 C++ 캡처 본체와 말이 통해야**
//! 편집기만 바꿔 끼울 수 있기 때문이다.

pub mod client;
pub mod protocol;
pub mod server;
pub mod transport;

pub use protocol::{Message, MsgType};
pub use server::Server;
pub use transport::Endpoint;

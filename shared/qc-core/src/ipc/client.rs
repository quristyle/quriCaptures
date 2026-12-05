//! 전문을 보내는 쪽.
//!
//! **받았다는 답(ACK)까지 기다린다.** 쓰고 바로 끊으면 커널 버퍼에 남은
//! 채로 성공처럼 보이는데, 그 상태에서 받는 쪽이 죽으면 캡처는 "넘겼다"고
//! 믿고 평소 경로(클립보드·파일)를 건너뛴다 — 사용자 입장에서는 캡처가
//! 통째로 사라진 것이다. 한 바이트를 되읽으면 그 경합이 없어진다.

use std::time::Duration;

use crate::image::CpuImage;
use crate::qc_debug;

use super::protocol::{self, MsgType};
use super::transport::{self, Endpoint};

/// 한 건 보내고 답을 기다린다.
///
/// `timeout`은 접속이 아니라 **답을 기다리는** 시간이다. 1920×1080 한 장이
/// 8MB이고 로컬로 수십 ms면 가지만, 받는 쪽이 막 떠서 자원을 잡고 있는
/// 중이면 조금 더 걸린다.
pub fn send(
    endpoint: Endpoint,
    msg_type: MsgType,
    text: &str,
    image: Option<&CpuImage>,
    value: i32,
    timeout: Duration,
) -> Result<(), String> {
    let mut stream = transport::connect(endpoint, timeout)?;
    transport::set_timeouts(&stream, timeout, timeout);

    let (header, payload) = protocol::build(msg_type, text, image, value);
    let bytes = payload.len();
    transport::write_all_and_ack(&mut stream, &header, &payload)?;
    qc_debug!("전문 전달 완료 type={:?} {}바이트", msg_type, bytes);
    Ok(())
}

/// 살아 있는지만 본다. 접속이 되면 떠 있는 것이다.
pub fn ping(endpoint: Endpoint) -> bool {
    send(endpoint, MsgType::Ping, "", None, 0, Duration::from_millis(400)).is_ok()
}

//! 전문을 받는 쪽.
//!
//! **한 번에 하나씩 직렬로** 받는다. 동시에 여러 건을 받을 이유가 없다 —
//! 한 건이 수십 MB짜리 이미지라 두 개가 겹치면 메모리만 두 배로 들고,
//! 받는 쪽(편집 창)은 어차피 탭을 하나씩 연다.
//!
//! 받기는 전용 스레드에서 하고, 완성된 전문만 채널로 메인 루프에 넘긴다.
//! 메인 루프는 창 이벤트를 돌리고 있어서 여기서 블로킹할 수 없다.
//!
//! 유닉스 소켓이냐 Windows 명명 파이프냐는 `transport`가 가린다.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use crate::{qc_debug, qc_info, qc_warn};

use super::protocol::{self, Message};
use super::transport::{self, Endpoint};

pub struct Server {
    endpoint: Endpoint,
    rx: Receiver<Message>,
    stop: Arc<AtomicBool>,
    listener: Arc<transport::Listener>,
}

impl Server {
    pub fn bind(endpoint: Endpoint) -> Result<Server, String> {
        Server::bind_with_waker(endpoint, None)
    }

    /// 전문이 들어오면 `wake`를 부른다.
    ///
    /// 받는 쪽 메인 루프는 창 이벤트를 기다리며 자고 있다. 채널에 넣기만
    /// 하면 다음 입력이 올 때까지 — 즉 사용자가 마우스를 움직일 때까지 —
    /// 처리되지 않는다. CLI로 `quriCapture --region`을 눌렀는데 아무 일도
    /// 안 일어나다가 마우스를 흔들면 그제야 뜨는, 설명하기 어려운 증상이 된다.
    pub fn bind_with_waker(
        endpoint: Endpoint,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Server, String> {
        let listener = Arc::new(transport::Listener::bind(endpoint)?);
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));

        let stop_thread = Arc::clone(&stop);
        let listener_thread = Arc::clone(&listener);
        std::thread::Builder::new()
            .name("qc-ipc".into())
            .spawn(move || {
                loop {
                    if stop_thread.load(Ordering::Relaxed) {
                        break;
                    }
                    match listener_thread.accept() {
                        Ok(mut stream) => match handle_one(&mut stream) {
                            Ok(msg) => {
                                qc_debug!(
                                    "전문 수신 type={} payload={}바이트",
                                    msg.header.msg_type, msg.header.payload_bytes
                                );
                                if tx.send(msg).is_err() {
                                    break; // 받는 쪽이 사라졌다
                                }
                                if let Some(w) = &wake {
                                    w();
                                }
                            }
                            Err(e) => qc_warn!("전문을 받지 못했습니다: {e}"),
                        },
                        Err(e) => {
                            if stop_thread.load(Ordering::Relaxed) {
                                break;
                            }
                            qc_warn!("접속을 받지 못했습니다: {e}");
                            // 받기가 계속 실패하면 바쁜 루프가 된다. 숨을 돌린다.
                            std::thread::sleep(std::time::Duration::from_millis(200));
                        }
                    }
                }
                qc_debug!("IPC 수신 스레드 종료");
            })
            .map_err(|e| format!("수신 스레드를 띄우지 못했습니다: {e}"))?;

        qc_info!("IPC 열림 {}", transport::address(endpoint));
        Ok(Server { endpoint, rx, stop, listener })
    }

    /// 받아 둔 전문을 꺼낸다. 없으면 바로 `None` — 메인 루프를 막지 않는다.
    pub fn try_recv(&self) -> Option<Message> {
        self.rx.try_recv().ok()
    }

    /// 한 번에 전부 꺼낸다.
    pub fn drain(&self) -> Vec<Message> {
        let mut out = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            out.push(m);
        }
        out
    }

    pub fn endpoint(&self) -> Endpoint {
        self.endpoint
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.listener.wake_acceptor();
        self.listener.cleanup();
    }
}

fn handle_one(stream: &mut transport::Stream) -> Result<Message, String> {
    // 보낸 쪽이 중간에 멈춰도 영원히 붙잡고 있지 않게 한다. 수십 MB가
    // 오가므로 넉넉히 잡되, 무한은 아니다.
    transport::set_timeouts(
        stream,
        std::time::Duration::from_secs(20),
        std::time::Duration::from_secs(5),
    );

    match protocol::read_message(stream) {
        Ok(msg) => {
            let _ = stream.write_all(&[protocol::ACK]);
            let _ = stream.flush();
            Ok(msg)
        }
        Err(e) => {
            let _ = stream.write_all(&[protocol::NAK]);
            let _ = stream.flush();
            Err(e)
        }
    }
}

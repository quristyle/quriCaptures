//! 백그라운드 저장 큐.
//!
//! 인코딩은 1920×1080 PNG 한 장에 수십 ms가 든다. 캡처 직후 경로에서 그걸
//! 기다리면 오버레이가 닫히는 것이 눈에 띄게 늦는다. 그래서 픽셀을 워커
//! 스레드로 넘기고 바로 돌아온다.
//!
//! 스레드는 하나다. 여러 개를 두면 연달아 찍었을 때 디스크에 동시에 쓰느라
//! 오히려 느려지고, 파일 이름 중복 회피가 경쟁 상태가 된다.
//!
//! 프로세스가 끝날 때 큐에 남은 것을 반드시 비운다 — 안 그러면 방금 찍은
//! 캡처가 사라진다. `Drop`에서 워커가 끝날 때까지 기다린다.

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::image::CpuImage;
use crate::{qc_error, qc_info};

use super::{image_encoder, ImageFormat};

/// 저장이 끝났을 때(또는 실패했을 때) 불린다. **워커 스레드에서** 불리므로
/// 받는 쪽은 UI를 직접 건드리지 말고 메인 루프로 넘겨야 한다.
pub type DoneFn = Arc<dyn Fn(SaveResult) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct SaveResult {
    pub path: PathBuf,
    pub error: Option<String>,
    /// 요청할 때 같이 넘긴 꼬리표. 어떤 캡처였는지 알림에 적는 데 쓴다.
    pub what: String,
}

impl SaveResult {
    pub fn ok(&self) -> bool { self.error.is_none() }
}

enum Job {
    Save {
        image: CpuImage,
        path: PathBuf,
        format: ImageFormat,
        quality: u8,
        what: String,
    },
    Stop,
}

pub struct SaveQueue {
    tx: Option<Sender<Job>>,
    worker: Option<JoinHandle<()>>,
    pending: Arc<Mutex<usize>>,
}

impl SaveQueue {
    pub fn new(done: Option<DoneFn>) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let pending = Arc::new(Mutex::new(0usize));
        let pending_worker = Arc::clone(&pending);

        let worker = std::thread::Builder::new()
            .name("qc-save".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let Job::Save { image, path, format, quality, what } = job else {
                        break;
                    };
                    let started = std::time::Instant::now();
                    let result = image_encoder::encode_to_file(&image, &path, format, quality);
                    let ms = started.elapsed().as_secs_f64() * 1000.0;

                    let outcome = match result {
                        Ok(()) => {
                            qc_info!("저장 완료 {} ({:.1}ms)", path.display(), ms);
                            SaveResult { path, error: None, what }
                        }
                        Err(e) => {
                            qc_error!("저장 실패 {}: {e}", path.display());
                            SaveResult { path, error: Some(e), what }
                        }
                    };
                    if let Ok(mut n) = pending_worker.lock() {
                        *n = n.saturating_sub(1);
                    }
                    if let Some(cb) = &done {
                        cb(outcome);
                    }
                }
            })
            .ok();

        Self { tx: Some(tx), worker, pending }
    }

    /// 큐에 넣고 바로 돌아온다. 이미지는 통째로 가져간다(수십 MB를 복사하지
    /// 않으려고 소유권을 받는다).
    pub fn push(
        &self,
        image: CpuImage,
        path: PathBuf,
        format: ImageFormat,
        quality: u8,
        what: impl Into<String>,
    ) {
        if let Ok(mut n) = self.pending.lock() {
            *n += 1;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job::Save { image, path, format, quality, what: what.into() });
        }
    }

    /// 아직 디스크에 닿지 않은 건수.
    pub fn pending(&self) -> usize {
        self.pending.lock().map(|n| *n).unwrap_or(0)
    }

    /// 남은 것을 전부 쓰고 워커를 접는다. 프로세스를 끝내기 직전에 부른다.
    pub fn flush_and_stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Stop);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for SaveQueue {
    fn drop(&mut self) {
        self.flush_and_stop();
    }
}

//! 데스크톱 알림. Windows 판의 트레이 풍선 자리.
//!
//! `org.freedesktop.Notifications`로 보낸다. GNOME·KDE·XFCE가 모두 같은
//! D-Bus 규약을 쓰므로 데스크톱별로 나눌 필요가 없다.
//!
//! ## 두 개의 스위치
//!
//! `notify_on_capture`는 "저장했다"는 알림 하나를 켜고 끈다.
//! `mute_notifications`는 그 위에서 **전부**를 덮는다 — 캡처 실패, 저장
//! 실패, 단축키 등록 실패, 워치독이 다시 띄웠다는 알림까지 모두 막는다.
//! 화면 녹화·발표·원격 데모처럼 알림이 끼어들면 곤란한 자리를 위한 것이다.
//!
//! 막은 알림은 **로그에 그대로 남는다.** 조용히 넘어간 것이 무엇이었는지
//! 나중에 확인할 수 있어야 한다.

use qc_core::{qc_error, qc_info, qc_warn};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}

pub struct Notifier {
    muted: bool,
    /// 띄워 둔 알림의 id. 다음 알림이 자리를 이어받게 해서 알림이
    /// 줄줄이 쌓이지 않게 한다.
    last_id: Option<u32>,
}

impl Notifier {
    pub fn new(muted: bool) -> Notifier {
        Notifier { muted, last_id: None }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// 알림 하나. 꺼져 있으면 로그에만 남는다.
    pub fn show(&mut self, level: Level, summary: &str, body: &str) {
        let line = if body.is_empty() {
            summary.to_string()
        } else {
            format!("{summary}: {body}")
        };

        if self.muted {
            qc_info!("알림 생략(모든 알림 끄기) — {line}");
            return;
        }
        match level {
            Level::Info => qc_info!("알림 — {line}"),
            Level::Warning => qc_warn!("알림 — {line}"),
            Level::Error => qc_error!("알림 — {line}"),
        }

        let mut n = notify_rust::Notification::new();
        n.summary(summary)
            .appname("quriCapture")
            .icon("quriCapture")
            .timeout(notify_rust::Timeout::Milliseconds(match level {
                Level::Info => 3000,
                Level::Warning => 6000,
                Level::Error => 9000,
            }));
        if !body.is_empty() {
            n.body(body);
        }
        if level != Level::Info {
            n.urgency(notify_rust::Urgency::Critical);
        }
        // 같은 자리에 덮어쓴다. 연달아 찍을 때 알림이 화면을 채우지 않게.
        if let Some(id) = self.last_id {
            n.id(id);
        }

        match n.show() {
            Ok(handle) => self.last_id = Some(handle.id()),
            Err(e) => {
                // 알림 서버가 없는 환경(최소 설치, 원격 세션)에서는 실패한다.
                // 캡처 자체는 멀쩡하므로 로그만 남기고 넘어간다.
                qc_warn!("알림을 띄우지 못했습니다: {e}");
            }
        }
    }

    pub fn info(&mut self, summary: &str, body: &str) {
        self.show(Level::Info, summary, body);
    }
    pub fn warn(&mut self, summary: &str, body: &str) {
        self.show(Level::Warning, summary, body);
    }
    pub fn error(&mut self, summary: &str, body: &str) {
        self.show(Level::Error, summary, body);
    }
}

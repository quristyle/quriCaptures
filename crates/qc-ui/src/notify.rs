//! 데스크톱 알림.
//!
//! 두 OS 가 같은 일을 전혀 다른 방법으로 한다.
//!
//! | | 보내는 곳 |
//! |---|---|
//! | 우분투 | `org.freedesktop.Notifications` (D-Bus). GNOME·KDE·XFCE 가 같은 규약을 쓴다 |
//! | Windows | **트레이 아이콘의 풍선** (`Shell_NotifyIcon` + `NIF_INFO`) |
//!
//! 그래서 Windows 에서는 알림이 트레이에 **매여 있다.** 토스트(WinRT)를
//! 쓰면 트레이와 떼어 놓을 수 있지만, 그쪽은 시작 메뉴에 바로 가기와
//! AppUserModelID 가 등록돼 있어야 한다 — zip 을 풀어 바로 쓰는 포터블
//! 배포와 맞지 않는다. 그래서 C++ 판이 하던 대로 풍선으로 간다.
//!
//! 그 사정이 [`Notifier::attach_tray`] 하나로 새어 나온다. 우분투에서는
//! 아무 일도 하지 않는다.
//!
//! ## 두 개의 스위치
//!
//! `notify_on_capture` 는 "저장했다"는 알림 하나를 켜고 끈다.
//! `mute_notifications` 는 그 위에서 **전부**를 덮는다 — 캡처 실패, 저장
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

impl Level {
    /// 알림이 화면에 남아 있는 시간. 나쁜 소식일수록 오래 둔다.
    fn timeout_ms(self) -> u32 {
        match self {
            Level::Info => 3000,
            Level::Warning => 6000,
            Level::Error => 9000,
        }
    }
}

pub struct Notifier {
    muted: bool,
    inner: imp::Imp,
}

impl Notifier {
    pub fn new(muted: bool) -> Notifier {
        Notifier { muted, inner: imp::Imp::new() }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// 알림을 트레이에 붙인다. **Windows 에서만 뜻이 있다.**
    ///
    /// 트레이를 띄운 직후에 한 번 부른다. 부르지 않으면 Windows 에서 알림이
    /// 로그에만 남는다 — 풍선을 띄울 창이 없기 때문이다.
    pub fn attach_tray(&mut self, tray: &crate::tray::Tray) {
        self.inner.attach_tray(tray);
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

        if let Err(e) = self.inner.show(level, summary, body) {
            // 알림 서버가 없는 환경(최소 설치·원격 세션)이나 트레이를 아직
            // 띄우지 못한 경우. 캡처 자체는 멀쩡하므로 로그만 남긴다.
            qc_warn!("알림을 띄우지 못했습니다: {e}");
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

// ---------------------------------------------------------------------------
// 우분투 — org.freedesktop.Notifications
// ---------------------------------------------------------------------------
#[cfg(unix)]
mod imp {
    use super::Level;

    pub struct Imp {
        /// 띄워 둔 알림의 id. 다음 알림이 자리를 이어받게 해서 알림이
        /// 줄줄이 쌓이지 않게 한다.
        last_id: Option<u32>,
    }

    impl Imp {
        pub fn new() -> Imp {
            Imp { last_id: None }
        }

        pub fn attach_tray(&mut self, _tray: &crate::tray::Tray) {
            // D-Bus 알림은 트레이와 상관이 없다.
        }

        pub fn show(&mut self, level: Level, summary: &str, body: &str) -> Result<(), String> {
            let mut n = notify_rust::Notification::new();
            n.summary(summary)
                .appname("quriCapture")
                .icon("quriCapture")
                .timeout(notify_rust::Timeout::Milliseconds(level.timeout_ms()));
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
                Ok(handle) => {
                    self.last_id = Some(handle.id());
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Windows — 트레이 아이콘의 풍선
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod imp {
    use super::Level;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_INFO, NIIF_ERROR, NIIF_INFO, NIIF_WARNING, NIM_MODIFY,
        NOTIFYICONDATAW,
    };

    pub struct Imp {
        /// 풍선을 띄울 트레이 아이콘. [`super::Notifier::attach_tray`] 가 채운다.
        sink: Option<(HWND, u32)>,
    }

    impl Imp {
        pub fn new() -> Imp {
            Imp { sink: None }
        }

        pub fn attach_tray(&mut self, tray: &crate::tray::Tray) {
            self.sink = tray.balloon_sink();
        }

        pub fn show(&mut self, level: Level, summary: &str, body: &str) -> Result<(), String> {
            let Some((hwnd, uid)) = self.sink else {
                return Err("트레이가 아직 없습니다".into());
            };

            // 풍선에 본문이 비어 있으면 Windows 가 아무것도 띄우지 않는다.
            // 한 줄짜리 알림은 제목만 오는 일이 잦으므로 그때는 둘을 맞바꾼다.
            let (title, text) = if body.is_empty() {
                ("quriCapture", summary)
            } else {
                (summary, body)
            };

            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: uid,
                uFlags: NIF_INFO,
                ..Default::default()
            };
            data.Anonymous.uTimeout = level.timeout_ms();
            data.dwInfoFlags = match level {
                Level::Info => NIIF_INFO,
                Level::Warning => NIIF_WARNING,
                Level::Error => NIIF_ERROR,
            };
            copy_wide(&mut data.szInfoTitle, title);
            copy_wide(&mut data.szInfo, text);

            let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
            if ok.as_bool() {
                Ok(())
            } else {
                Err("Shell_NotifyIcon(NIM_MODIFY) 이 거절했습니다".into())
            }
        }
    }

    /// 고정 길이 UTF-16 칸에 넣는다. **넘치면 자른다** — `szInfo` 는 256,
    /// `szInfoTitle` 은 64 칸이고 넘치면 Windows 가 통째로 무시한다.
    fn copy_wide(dst: &mut [u16], src: &str) {
        let mut wide: Vec<u16> = src.encode_utf16().collect();
        wide.truncate(dst.len() - 1);
        dst[..wide.len()].copy_from_slice(&wide);
        dst[wide.len()] = 0;
    }
}

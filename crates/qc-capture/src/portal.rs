//! Wayland 에서 화면을 읽는 길 — `xdg-desktop-portal` 의 `Screenshot`.
//!
//! ## 왜 X11 처럼 못 하나
//!
//! Wayland 에서 우리는 Xwayland 라는 **격리된 X 서버 안의 손님**이다. 그
//! 안의 루트 창은 있지만 아무도 거기에 그리지 않는다. 그래서 `GetImage` 는
//! 늘 검은 사각형을 준다 — 고장이 아니라 설계다. 다른 창의 그림을 보려면
//! 컴포지터에게 **달라고 해야** 한다.
//!
//! ## 왜 ScreenCast 가 아니라 Screenshot 인가
//!
//! 포털에는 두 길이 있다.
//!
//! | | 주는 것 | 드는 것 |
//! |---|---|---|
//! | `ScreenCast` | 살아 있는 스트림 | PipeWire 의존 · 허락 창 · 사람이 창을 고름 |
//! | `Screenshot` | 가상 화면 한 장 | D-Bus 뿐 |
//!
//! 우리가 찍는 것은 **한 장**이다. 스트림을 받아 첫 프레임만 쓰려고
//! PipeWire 를 끌어들일 까닭이 없다. 재 보니 GNOME 50 에서 한 장에
//! 0.6초, 허락 창은 뜨지 않는다(`interactive: false`).
//!
//! 대신 포기한 것이 있다 — **창 하나만 따로 받을 수 없다.** 포털의 창
//! 캡처는 `ScreenCast` 에만 있고 거기서는 사람이 창을 고른다. 그래서 창
//! 캡처는 화면에서 그 자리를 오려 내는 것으로 돈다(가린 것이 함께 찍힌다).
//!
//! ## 찍은 파일을 지우는 까닭
//!
//! 이 포털은 그림을 **파일로 써 두고 그 자리를 알려 준다.** GNOME 은
//! `~/Pictures` 에 쓴다. 우리가 그것을 읽고 지우지 않으면 캡처할 때마다
//! 사진첩에 파일이 하나씩 쌓인다. 포털은 이름이 겹치면 `-1` 을 붙여 새로
//! 만들므로(실측), 돌려받은 그 자리만 지우는 것은 남의 파일을 건드리지
//! 않는다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use qc_core::image::CpuImage;
use qc_core::{qc_info, qc_warn};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// 몇 번째 부름인지. `handle_token` 이 겹치면 **지난 응답을 지금 것으로
/// 잘못 받는다.**
static SEQ: AtomicU32 = AtomicU32::new(0);

/// 포털에게 가상 화면 한 장을 받는다.
pub struct Portal {
    conn: Connection,
}

impl Portal {
    pub fn new() -> Result<Portal, String> {
        let conn = Connection::session().map_err(|e| format!("세션 D-Bus 에 붙지 못했습니다: {e}"))?;
        Ok(Portal { conn })
    }

    /// 포털이 이 자리에 있나. 없으면 Wayland 라도 쓸 수 없다.
    pub fn available(&self) -> bool {
        Proxy::new(&self.conn, PORTAL, PORTAL_PATH, "org.freedesktop.portal.Screenshot")
            .and_then(|p| p.get_property::<u32>("version"))
            .is_ok()
    }

    /// 화면 전체를 한 장 받는다. **RGBA8** 로 돌려준다.
    pub fn shot(&self) -> Result<CpuImage, String> {
        let path = self.request()?;
        let img = decode(&path);
        // 읽었든 못 읽었든 치운다. 못 읽었다고 남겨 두면 사진첩에 쌓인다.
        if let Err(e) = std::fs::remove_file(&path) {
            qc_warn!("포털이 만든 {} 을 치우지 못했습니다: {e}", path.display());
        }
        img
    }

    /// 포털을 불러 **파일 자리**를 받아 온다.
    fn request(&self) -> Result<PathBuf, String> {
        let token = format!("qc{}_{}", std::process::id(), SEQ.fetch_add(1, Ordering::SeqCst));
        let unique = self
            .conn
            .unique_name()
            .ok_or("D-Bus 이름이 없습니다")?
            .as_str()
            .trim_start_matches(':')
            .replace('.', "_");
        let handle = format!("{PORTAL_PATH}/request/{unique}/{token}");

        // **부르기 전에** 신호를 받을 채비를 한다. 부르고 나서 붙으면 그
        // 사이에 온 응답을 놓치고 영영 기다린다.
        let req = Proxy::new(&self.conn, PORTAL, handle.as_str(), "org.freedesktop.portal.Request")
            .map_err(|e| format!("요청 자리를 열지 못했습니다: {e}"))?;
        let mut signal = req
            .receive_signal("Response")
            .map_err(|e| format!("응답을 기다리지 못했습니다: {e}"))?;

        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("handle_token", Value::from(token.as_str()));
        // 사람에게 묻지 않는다. 단축키 한 번에 찍히는 프로그램이다.
        opts.insert("interactive", Value::from(false));
        let reply = self
            .conn
            .call_method(Some(PORTAL), PORTAL_PATH, Some("org.freedesktop.portal.Screenshot"), "Screenshot", &("", opts))
            .map_err(|e| format!("포털을 부르지 못했습니다: {e}"))?;
        let given: OwnedObjectPath = reply
            .body()
            .deserialize()
            .map_err(|e| format!("포털 응답을 읽지 못했습니다: {e}"))?;
        if given.as_str() != handle {
            // 규격상 우리가 만든 자리와 같아야 한다. 다르면 우리가 듣고
            // 있는 자리에는 아무것도 안 온다 — 기다리지 말고 접는다.
            return Err(format!("포털이 다른 자리를 썼습니다: {}", given.as_str()));
        }

        let msg = signal.next().ok_or("포털이 답하지 않았습니다")?;
        let (code, results): (u32, HashMap<String, OwnedValue>) = msg
            .body()
            .deserialize()
            .map_err(|e| format!("포털 응답을 읽지 못했습니다: {e}"))?;
        match code {
            0 => {}
            1 => return Err("사람이 그만두었습니다".into()),
            _ => return Err("포털이 화면을 내주지 않았습니다".into()),
        }
        let uri = results
            .get("uri")
            .and_then(|v| <&str>::try_from(v).ok())
            .ok_or("포털이 파일 자리를 주지 않았습니다")?;
        uri_to_path(uri)
    }
}

/// `file:///a/b%20c.png` → `/a/b c.png`.
pub fn uri_to_path(uri: &str) -> Result<PathBuf, String> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or_else(|| format!("파일 주소가 아닙니다: {uri}"))?;
    // 호스트 자리는 비어 있거나 localhost 다. 그 뒤의 `/` 부터가 경로다.
    let path = match rest.find('/') {
        Some(i) => &rest[i..],
        None => return Err(format!("경로가 없습니다: {uri}")),
    };
    Ok(PathBuf::from(percent_decode(path)))
}

/// `%20` 같은 것만 푼다. 포털이 주는 주소에 들어 있다.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = hex2(b[i + 1], b[i + 2]) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex2(a: u8, b: u8) -> Option<u8> {
    let h = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    Some(h(a)? * 16 + h(b)?)
}

fn decode(path: &Path) -> Result<CpuImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("포털이 준 그림을 읽지 못했습니다: {e}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    qc_info!("포털에서 {width}×{height} 를 받았습니다");
    Ok(CpuImage { pixels: img.into_raw(), width, height, stride: width * 4 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 파일_주소를_경로로_푼다() {
        assert_eq!(uri_to_path("file:///home/a/b.png").unwrap(), PathBuf::from("/home/a/b.png"));
        // 공백이 든 폴더 이름이 실제로 있다 (`~/내 사진`).
        assert_eq!(
            uri_to_path("file:///home/a/my%20pics/b.png").unwrap(),
            PathBuf::from("/home/a/my pics/b.png")
        );
        // 호스트 자리가 채워져 와도 경로만 본다.
        assert_eq!(uri_to_path("file://localhost/tmp/x.png").unwrap(), PathBuf::from("/tmp/x.png"));
    }

    #[test]
    fn 파일_주소가_아니면_거절한다() {
        assert!(uri_to_path("https://example.com/x.png").is_err());
        assert!(uri_to_path("file://").is_err());
    }
}

//! 리눅스 Caps Lock → Ctrl — XKB 옵션 `ctrl:nocaps`.
//!
//! 어디에 적는지가 데스크톱마다 다르다.
//!
//! - **GNOME** (X11 이든 Wayland 든): `org.gnome.desktop.input-sources` 의
//!   `xkb-options`. gnome-settings-daemon(X11)·mutter(Wayland)가 그 값을
//!   키보드에 건다. 여기에 적지 않고 `setxkbmap` 만 부르면 GNOME 이 배열을
//!   다시 걸 때(입력기 전환 같은) 지워진다.
//! - **그 밖의 X11**: `setxkbmap`. 서버에만 걸리므로 다시 로그인하면
//!   사라진다 — 시작할 때마다 다시 건다(`enable` 은 여러 번 불러도 된다).
//! - 그 밖의 Wayland 는 바꿀 길이 없다. 컴포지터마다 제 설정 파일이 있다.
//!
//! GNOME 판정은 `XDG_CURRENT_DESKTOP` 으로 한다. gsettings 는 KDE 같은 데도
//! 깔려 있는 일이 흔한데, 거기서 GNOME 키에 적으면 아무 일도 일어나지 않고
//! 성공한 것처럼 보인다.
//!
//! **있던 옵션은 건드리지 않는다.** 목록에서 `ctrl:nocaps` 하나만 넣고 뺀다 —
//! `grp:alt_shift_toggle` 같은 사용자의 다른 옵션이 같은 목록에 들어 있다.

use std::process::{Command, Stdio};

use qc_core::app::hotkey::keysym;
use qc_core::{qc_info, qc_warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xtest::ConnectionExt as _;

use crate::x11::SharedX11;

const OPTION: &str = "ctrl:nocaps";
const SCHEMA: &str = "org.gnome.desktop.input-sources";
const KEY: &str = "xkb-options";

/// 어느 길로 바꾸는가.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    Gnome,
    Setxkbmap,
}

fn detect() -> Option<Way> {
    static WAY: std::sync::OnceLock<Option<Way>> = std::sync::OnceLock::new();
    *WAY.get_or_init(|| {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if is_gnome(&desktop) && runs("gsettings", &["get", SCHEMA, KEY]) {
            return Some(Way::Gnome);
        }
        let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland")
            || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if !wayland && std::env::var_os("DISPLAY").is_some() && runs("setxkbmap", &["-query"]) {
            return Some(Way::Setxkbmap);
        }
        None
    })
}

/// `ubuntu:GNOME`, `GNOME`, `GNOME-Classic:GNOME` … 콜론으로 이어 붙인 목록이다.
fn is_gnome(desktop: &str) -> bool {
    desktop.split(':').any(|d| d.eq_ignore_ascii_case("GNOME") || d.starts_with("GNOME-"))
}

fn runs(tool: &str, args: &[&str]) -> bool {
    Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn output(tool: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{tool} 를 실행하지 못했습니다: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{tool} 가 실패했습니다: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn supported() -> bool {
    detect().is_some()
}

pub struct Imp {
    x11: SharedX11,
}

impl Imp {
    pub fn new(ui: &crate::Ui) -> Imp {
        Imp { x11: ui.x11() }
    }

    pub fn enable(&mut self) -> Result<(), String> {
        let way = detect().ok_or(UNSUPPORTED)?;
        let mut opts = read(way)?;
        if opts.iter().any(|o| o == OPTION) {
            return Ok(());
        }
        // 바꾼 뒤에는 잠금을 풀 키가 없다. 먼저 푼다.
        self.unlock_caps();
        opts.push(OPTION.to_string());
        write(way, &opts)?;
        qc_info!("Caps Lock 을 Ctrl 로 바꿨습니다 ({way:?})");
        Ok(())
    }

    pub fn disable(&mut self) -> Result<(), String> {
        let way = detect().ok_or(UNSUPPORTED)?;
        let opts = read(way)?;
        if !opts.iter().any(|o| o == OPTION) {
            return Ok(());
        }
        let rest: Vec<String> = opts.into_iter().filter(|o| o != OPTION).collect();
        write(way, &rest)?;
        qc_info!("Caps Lock 을 되돌렸습니다 ({way:?})");
        Ok(())
    }

    /// Caps Lock 이 잠겨 있으면 XTEST 로 한 번 눌러 푼다. 못 해도 그냥 간다 —
    /// 잠긴 채로 남을 뿐 바꾸기는 된다.
    fn unlock_caps(&self) {
        let conn = &self.x11.conn;
        let Ok(Ok(p)) = conn.query_pointer(self.x11.root).map(|c| c.reply()) else { return };
        // 코어 프로토콜의 LockMask 는 1<<1.
        if u16::from(p.mask) & (1 << 1) == 0 {
            return;
        }
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let Ok(Ok(map)) = conn.get_keyboard_mapping(min, max - min + 1).map(|c| c.reply()) else {
            return;
        };
        let per = map.keysyms_per_keycode as usize;
        if per == 0 {
            return;
        }
        let Some(i) = map.keysyms.chunks(per).position(|c| c.first() == Some(&keysym::CAPS_LOCK))
        else {
            return;
        };
        let code = min + i as u8;
        let _ = conn.xtest_fake_input(2, code, 0, self.x11.root, 0, 0, 0);
        let _ = conn.xtest_fake_input(3, code, 0, self.x11.root, 0, 0, 0);
        if conn.flush().is_err() {
            qc_warn!("Caps Lock 잠금을 풀지 못했습니다");
        }
    }
}

const UNSUPPORTED: &str =
    "이 데스크톱에서는 Caps Lock 을 바꿀 수 없습니다 (GNOME 이나 X11 세션이 필요합니다)";

fn read(way: Way) -> Result<Vec<String>, String> {
    match way {
        Way::Gnome => Ok(parse_gvariant_list(&output("gsettings", &["get", SCHEMA, KEY])?)),
        Way::Setxkbmap => Ok(parse_setxkbmap_query(&output("setxkbmap", &["-query"])?)),
    }
}

fn write(way: Way, opts: &[String]) -> Result<(), String> {
    match way {
        Way::Gnome => {
            output("gsettings", &["set", SCHEMA, KEY, &format_gvariant_list(opts)])?;
        }
        Way::Setxkbmap => {
            // `-option ""` 가 목록을 비우고, 뒤의 `-option` 이 새 목록을 건다.
            // 비우지 않으면 `-option` 은 더하기만 해서 뺄 수가 없다.
            let joined = opts.join(",");
            let mut args = vec!["-option", ""];
            if !joined.is_empty() {
                args.extend(["-option", joined.as_str()]);
            }
            output("setxkbmap", &args)?;
        }
    }
    Ok(())
}

/// gsettings 가 주는 문자열 목록(`['a', 'b']`, `@as []`)을 푼다.
fn parse_gvariant_list(v: &str) -> Vec<String> {
    let body = v.trim().trim_start_matches("@as").trim();
    let body = body.trim_start_matches('[').trim_end_matches(']');
    body.split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn format_gvariant_list(opts: &[String]) -> String {
    if opts.is_empty() {
        return "@as []".into();
    }
    let quoted: Vec<String> = opts.iter().map(|o| format!("'{o}'")).collect();
    format!("[{}]", quoted.join(", "))
}

/// `setxkbmap -query` 의 `options:` 줄을 푼다. 없으면 빈 목록.
fn parse_setxkbmap_query(text: &str) -> Vec<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("options:"))
        .map(|rest| {
            rest.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gvariant_roundtrip() {
        assert!(parse_gvariant_list("@as []").is_empty());
        assert!(parse_gvariant_list("[]").is_empty());
        assert_eq!(
            parse_gvariant_list("['grp:alt_shift_toggle', 'ctrl:nocaps']"),
            vec!["grp:alt_shift_toggle", "ctrl:nocaps"]
        );
        let opts = vec!["grp:alt_shift_toggle".to_string(), OPTION.to_string()];
        assert_eq!(parse_gvariant_list(&format_gvariant_list(&opts)), opts);
        assert_eq!(format_gvariant_list(&[]), "@as []");
    }

    #[test]
    fn setxkbmap_query() {
        let q = "rules:      evdev\nmodel:      pc105\nlayout:     kr\noptions:    grp:alt_shift_toggle,ctrl:nocaps\n";
        assert_eq!(parse_setxkbmap_query(q), vec!["grp:alt_shift_toggle", "ctrl:nocaps"]);
        assert!(parse_setxkbmap_query("rules: evdev\nlayout: us\n").is_empty());
    }

    #[test]
    fn gnome_detection() {
        assert!(is_gnome("ubuntu:GNOME"));
        assert!(is_gnome("GNOME"));
        assert!(is_gnome("GNOME-Classic:GNOME"));
        assert!(!is_gnome("KDE"));
        assert!(!is_gnome(""));
    }
}

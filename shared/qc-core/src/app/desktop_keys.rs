//! 데스크톱(GNOME)이 이미 쥐고 있는 단축키를 찾아내고, 필요하면 빼앗고,
//! 끌 때 돌려준다.
//!
//! ## 왜 이런 게 필요한가
//!
//! X11에서 전역 단축키는 `XGrabKey`로 잡는다. 먼저 잡은 쪽이 임자이고, 이미
//! 잡혀 있는 조합을 다시 잡으면 `BadAccess`로 거절당한다. GNOME Shell은
//! 자기 단축키를 전부 이 방식으로 쥐고 있어서, 우리가 같은 조합을 원하면
//! **먼저 GNOME에게서 놓게 해야** 한다.
//!
//! Windows 판에서 `Win+Shift+S`가 막혀 있던 것과 같은 문제이고, 거기서
//! 저수준 키보드 후크로 풀었던 자리를 여기서는 gsettings로 푼다. 다만 성격이
//! 조금 다르다 — 후크는 OS 몰래 가로채는 것이고, 이쪽은 **설정을 정식으로
//! 바꾸는 것**이라 되돌릴 수 있다. 그래서 빼앗은 값을 설정 파일에 적어 두고
//! 끌 때 그대로 돌려준다.
//!
//! gsettings가 없는 환경(GNOME이 아닌 데스크톱)에서는 아무 일도 하지 않는다.
//! 그쪽에서는 보통 조합이 비어 있어 `XGrabKey`가 그냥 성공한다.

use std::process::Command;

use crate::app::hotkey::Hotkey;
use crate::app::settings::ReleasedBinding;
use crate::{qc_info, qc_warn};

/// 단축키를 들고 있을 만한 스키마들. 전부 뒤지면 느려서(수천 줄) 실제로
/// 충돌이 나는 곳만 골랐다.
const SCHEMAS: &[&str] = &[
    "org.gnome.shell.keybindings",
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.shell.extensions.screenshot",
];

#[derive(Clone, Debug)]
pub struct Conflict {
    pub schema: String,
    pub key: String,
    /// gsettings가 돌려준 원래 값 (`['<Shift><Super>s']`).
    pub original: String,
    /// 어떤 단축키와 부딪혔는지 (우리 쪽 이름).
    pub which: String,
}

pub fn gsettings_available() -> bool {
    Command::new("gsettings")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn run_gsettings(args: &[&str]) -> Option<String> {
    let out = Command::new("gsettings").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// 한 스키마의 모든 키-값을 읽는다. `list-recursively`가 주는 줄 모양은
/// `schema key value`이고, 값에 공백이 들어 있어 앞 두 칸만 떼어 낸다.
fn list_schema(schema: &str) -> Vec<(String, String)> {
    let Some(text) = run_gsettings(&["list-recursively", schema]) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut it = line.splitn(3, ' ');
            let s = it.next()?;
            let k = it.next()?;
            let v = it.next()?;
            if s != schema {
                return None;
            }
            Some((k.to_string(), v.to_string()))
        })
        .collect()
}

/// gsettings 값(`['<Shift><Super>s', 'Print']` 또는 `'<Super>a'`)에서
/// 조합들을 뽑아낸다.
fn parse_binding_value(value: &str) -> Vec<String> {
    let v = value.trim();
    if v == "@as []" || v == "[]" || v == "''" || v.is_empty() {
        return Vec::new();
    }
    let inner = v.trim_start_matches("@as ").trim();
    let body = inner.trim_start_matches('[').trim_end_matches(']');
    body.split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 우리가 쓰려는 단축키들과 부딪히는 데스크톱 설정을 찾는다.
///
/// 조합 비교는 `Hotkey`로 되돌려서 한다. 글자 그대로 비교하면
/// `<Super><Shift>s`와 `<Shift><Super>s`가 다른 것이 되어 버린다.
pub fn find_conflicts(wanted: &[(&str, Hotkey)]) -> Vec<Conflict> {
    if !gsettings_available() {
        return Vec::new();
    }
    let wanted: Vec<(&str, Hotkey)> =
        wanted.iter().copied().filter(|(_, h)| h.enabled()).collect();
    if wanted.is_empty() {
        return Vec::new();
    }

    let mut found = Vec::new();
    for schema in SCHEMAS {
        for (key, value) in list_schema(schema) {
            let bindings = parse_binding_value(&value);
            if bindings.is_empty() {
                continue;
            }
            for b in &bindings {
                let Some(parsed) = Hotkey::parse(b) else { continue };
                for (name, hk) in &wanted {
                    if parsed == *hk {
                        found.push(Conflict {
                            schema: (*schema).to_string(),
                            key: key.clone(),
                            original: value.clone(),
                            which: (*name).to_string(),
                        });
                    }
                }
            }
        }
    }
    found
}

/// 부딪히는 설정을 비운다. 돌려줄 수 있도록 원래 값을 함께 내보낸다.
///
/// 값 전체를 비우지 않고 **우리와 겹치는 조합만** 빼는 것이 중요하다.
/// `screenshot` 키에 `['Print', '<Super>p']`가 들어 있는데 통째로 비우면
/// 우리와 상관없는 `Print`까지 잃는다.
pub fn release(conflicts: &[Conflict], wanted: &[(&str, Hotkey)]) -> Vec<ReleasedBinding> {
    let mut released = Vec::new();
    for c in conflicts {
        let remaining: Vec<String> = parse_binding_value(&c.original)
            .into_iter()
            .filter(|b| match Hotkey::parse(b) {
                Some(parsed) => !wanted.iter().any(|(_, hk)| hk.enabled() && *hk == parsed),
                None => true,
            })
            .collect();

        let new_value = if remaining.is_empty() {
            "[]".to_string()
        } else {
            format!("['{}']", remaining.join("', '"))
        };

        // 문자열 하나만 받는 키도 있다 (media-keys의 일부). 원래 값이
        // 대괄호로 싸여 있지 않았으면 같은 모양으로 돌려준다.
        let is_list = c.original.trim_start().starts_with('[')
            || c.original.trim_start().starts_with("@as");
        let new_value = if is_list { new_value } else { "''".to_string() };

        match run_gsettings(&["set", &c.schema, &c.key, &new_value]) {
            Some(_) => {
                qc_info!(
                    "데스크톱 단축키를 가져왔습니다: {} {} ({} → {}) — '{}'에 씁니다",
                    c.schema, c.key, c.original, new_value, c.which
                );
                released.push(ReleasedBinding {
                    schema: c.schema.clone(),
                    key: c.key.clone(),
                    original: c.original.clone(),
                });
            }
            None => {
                qc_warn!(
                    "데스크톱 단축키를 비우지 못했습니다: {} {} — '{}'가 동작하지 않을 수 있습니다",
                    c.schema, c.key, c.which
                );
            }
        }
    }
    released
}

/// 빼앗았던 것을 돌려준다. 그 사이 사용자가 직접 다른 값을 넣어 두었으면
/// 건드리지 않는다 — 우리가 비워 둔 상태 그대로일 때만 되돌린다.
pub fn restore(released: &[ReleasedBinding]) {
    if released.is_empty() || !gsettings_available() {
        return;
    }
    for r in released {
        let current = run_gsettings(&["get", &r.schema, &r.key]).unwrap_or_default();
        let current_empty = parse_binding_value(&current).is_empty();
        if !current_empty {
            qc_info!(
                "{} {} 은(는) 그 사이 값이 생겨 되돌리지 않습니다 (지금 {current})",
                r.schema, r.key
            );
            continue;
        }
        if run_gsettings(&["set", &r.schema, &r.key, &r.original]).is_some() {
            qc_info!("데스크톱 단축키를 돌려주었습니다: {} {} → {}", r.schema, r.key, r.original);
        } else {
            qc_warn!("데스크톱 단축키를 돌려주지 못했습니다: {} {}", r.schema, r.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_values() {
        assert_eq!(parse_binding_value("['<Shift><Super>s']"), vec!["<Shift><Super>s"]);
        assert_eq!(parse_binding_value("@as []"), Vec::<String>::new());
        assert_eq!(parse_binding_value("[]"), Vec::<String>::new());
        assert_eq!(
            parse_binding_value("['Print', '<Super>p']"),
            vec!["Print".to_string(), "<Super>p".to_string()]
        );
        assert_eq!(parse_binding_value("'<Super>a'"), vec!["<Super>a"]);
    }
}

//! 색을 다루는 작은 도구들 — 16진 표기, HSV 변환.
//!
//! 색 선택기와 설정 파일이 같이 쓴다. 설정에는 `"#FF3B30"`처럼 사람이
//! 읽고 손으로 고칠 수 있는 글자로 적는다 — 숫자 셋을 적어 두면 파일을
//! 열어 봐도 무슨 색인지 알 수 없다.

use tiny_skia::Color;

/// `#RRGGBB` · `#RGB` · `#RRGGBBAA`. `#`은 있어도 없어도 된다.
///
/// 설정 파일은 사람이 손으로 고치는 파일이라 **무엇이든 들어올 수 있다.**
/// 바이트 길이로만 갈라 자르면 "보라"(6바이트)가 `#RRGGBB`로 보여 글자
/// 가운데를 자르다 패닉한다 — 실제로 테스트에서 걸렸다. 16진 숫자인지
/// 먼저 확인하고 자른다.
pub fn parse_hex(text: &str) -> Option<Color> {
    let s = text.trim().trim_start_matches('#');
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    let (r, g, b, a) = match s.len() {
        8 => (byte(0)?, byte(2)?, byte(4)?, byte(6)?),
        6 => (byte(0)?, byte(2)?, byte(4)?, 255),
        3 => {
            let d = |i: usize| -> Option<u8> {
                let v = u8::from_str_radix(&s[i..i + 1], 16).ok()?;
                Some(v * 17) // 0xA → 0xAA
            };
            (d(0)?, d(1)?, d(2)?, 255)
        }
        _ => return None,
    };
    Some(Color::from_rgba8(r, g, b, a))
}

/// 불투명하면 `#RRGGBB`, 아니면 `#RRGGBBAA`.
///
/// 반투명일 때만 여덟 자리로 적는다 — 설정 파일을 열어 봤을 때 익숙한
/// 여섯 자리가 그대로 보이는 편이 읽기 좋고, 알파가 붙은 줄만 눈에 띈다.
pub fn to_hex(c: Color) -> String {
    let (r, g, b) = to_rgb8(c);
    let a = alpha8(c);
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

pub fn alpha8(c: Color) -> u8 {
    (c.alpha() * 255.0).round().clamp(0.0, 255.0) as u8
}

/// 알파만 바꾼 같은 색.
pub fn with_alpha8(c: Color, a: u8) -> Color {
    Color::from_rgba8(
        (c.red() * 255.0).round() as u8,
        (c.green() * 255.0).round() as u8,
        (c.blue() * 255.0).round() as u8,
        a,
    )
}

pub fn to_rgb8(c: Color) -> (u8, u8, u8) {
    (
        (c.red() * 255.0).round().clamp(0.0, 255.0) as u8,
        (c.green() * 255.0).round().clamp(0.0, 255.0) as u8,
        (c.blue() * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

pub fn from_rgb8(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

/// RGB → HSV. 색상 0~360, 채도·명도 0~1.
///
/// 색 선택기가 SV 사각형과 색상 띠로 나뉘어 있어서, 들어온 색을 그 두
/// 축으로 되돌려야 손잡이를 제자리에 놓을 수 있다.
pub fn to_hsv(c: Color) -> (f32, f32, f32) {
    let (r, g, b) = (c.red(), c.green(), c.blue());
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;

    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max <= f32::EPSILON { 0.0 } else { d / max };
    (h, s, max)
}

pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::from_rgba(r + m, g + m, b + m, 1.0).unwrap_or(Color::BLACK)
}

/// 같은 색인지. 떠다니는 소수점 때문에 `==`로는 못 본다.
/// 알파까지 본다 — 같은 빨강이라도 투명도가 다르면 다른 색이다.
pub fn same(a: Color, b: Color) -> bool {
    to_rgb8(a) == to_rgb8(b) && alpha8(a) == alpha8(b)
}

/// 색 견본 뒤에 까는 체커보드. 투명한 색을 칠하면 바탕이 비쳐 보여야
/// "이게 반투명이구나"를 알 수 있다.
pub fn draw_checker(pm: &mut tiny_skia::Pixmap, rect: tiny_skia::Rect, cell: f32) {
    use crate::render::widgets as w;
    let light = Color::from_rgba8(0x9A, 0x9A, 0x9A, 0xFF);
    let dark = Color::from_rgba8(0x66, 0x66, 0x66, 0xFF);
    w::fill_rect(pm, rect, light);
    let mut y = rect.top();
    let mut row = 0;
    while y < rect.bottom() {
        let h = cell.min(rect.bottom() - y);
        let mut x = rect.left() + if row % 2 == 0 { 0.0 } else { cell };
        while x < rect.right() {
            w::fill_rect(pm, w::rect(x, y, cell.min(rect.right() - x), h), dark);
            x += cell * 2.0;
        }
        y += cell;
        row += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        for hex in ["#FF3B30", "#000000", "#FFFFFF", "#34C759"] {
            let c = parse_hex(hex).expect(hex);
            assert_eq!(to_hex(c), hex);
        }
        assert_eq!(to_hex(parse_hex("#f00").unwrap()), "#FF0000");
        assert_eq!(to_hex(parse_hex("00c7be").unwrap()), "#00C7BE");
        // 설정 파일에 무엇이 적혀 있어도 패닉하지 않아야 한다.
        for junk in ["보라색", "", "#", "#12", "#1234567", "zzzzzz", "#한글입니다", "  "] {
            assert!(parse_hex(junk).is_none(), "{junk:?}");
        }
    }

    #[test]
    fn alpha_roundtrip() {
        let c = parse_hex("#FF3B3080").unwrap();
        assert_eq!(alpha8(c), 0x80);
        assert_eq!(to_hex(c), "#FF3B3080");
        // 불투명하면 여섯 자리로 돌아간다.
        assert_eq!(to_hex(with_alpha8(c, 255)), "#FF3B30");
        // 색이 같아도 투명도가 다르면 다른 색이다.
        assert!(!same(c, with_alpha8(c, 255)));
    }

    #[test]
    fn hsv_roundtrip() {
        for hex in ["#FF3B30", "#34C759", "#007AFF", "#808080", "#000000", "#FFFFFF"] {
            let c = parse_hex(hex).unwrap();
            let (h, s, v) = to_hsv(c);
            let back = from_hsv(h, s, v);
            assert!(same(c, back), "{hex} → h{h} s{s} v{v} → {}", to_hex(back));
        }
    }
}

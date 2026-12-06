//! 색과 치수를 한곳에 모아 둔다.
//!
//! 창을 전부 직접 그리므로 — GTK를 쓰지 않으므로 — 시스템 테마를 따라가지
//! 않는다. 대신 **어두운 테마 한 벌**로 고정한다. 화면 캡처 도구의 UI는
//! 캡처한 그림 위나 옆에 뜨는 일이 많아서, 밝은 UI는 눈이 그쪽으로 끌린다.
//! 어두운 쪽이 그림을 방해하지 않는다.

use tiny_skia::Color;

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

// --- 바탕 ---
pub fn bg() -> Color { rgb(0x1E, 0x1F, 0x22) }
pub fn bg_raised() -> Color { rgb(0x2A, 0x2C, 0x30) }
pub fn bg_sunken() -> Color { rgb(0x16, 0x17, 0x19) }
pub fn bg_hover() -> Color { rgb(0x35, 0x38, 0x3D) }
pub fn bg_active() -> Color { rgb(0x3F, 0x43, 0x4A) }

// --- 글자 ---
pub fn text() -> Color { rgb(0xE6, 0xE8, 0xEB) }
pub fn text_dim() -> Color { rgb(0x9A, 0xA0, 0xA8) }
pub fn text_faint() -> Color { rgb(0x6B, 0x71, 0x78) }
pub fn text_on_accent() -> Color { rgb(0xFF, 0xFF, 0xFF) }

// --- 강조 ---
pub fn accent() -> Color { rgb(0x2F, 0x6F, 0xED) }
pub fn accent_hover() -> Color { rgb(0x3F, 0x80, 0xFF) }
pub fn danger() -> Color { rgb(0xE5, 0x48, 0x4A) }
pub fn warn() -> Color { rgb(0xE8, 0xA0, 0x33) }
pub fn ok() -> Color { rgb(0x3C, 0xB3, 0x71) }

// --- 선 ---
pub fn border() -> Color { rgb(0x3A, 0x3D, 0x42) }
pub fn border_strong() -> Color { rgb(0x50, 0x55, 0x5C) }

// --- 오버레이 ---
/// 선택하지 않은 부분을 덮는 어둠. 너무 어두우면 무엇을 고르는지 안 보이고,
/// 너무 밝으면 선택 영역이 두드러지지 않는다. 0.45가 둘 사이다.
pub const OVERLAY_DIM: f32 = 0.45;
pub fn selection_border() -> Color { rgb(0x4D, 0x9A, 0xFF) }
pub fn window_hint_border() -> Color { rgb(0x4D, 0xD0, 0x8A) }
pub fn guide_line() -> Color { rgba(0x4D, 0x9A, 0xFF, 0x60) }

// --- 편집 창 툴바 (Windows 판과 같은 값) ---
//
// 저쪽 `EditorWindow.cpp`의 kToolbarBack / kIconColor / kIconDim /
// kAccent / kHover / kActive를 그대로 옮겼다. 두 판의 툴바가 나란히 놓여도
// 같은 물건으로 보여야 한다.
pub fn toolbar_back() -> Color { rgb(0x1E, 0x1E, 0x22) }
pub fn toolbar_icon() -> Color { rgb(0xE0, 0xE2, 0xEA) }
pub fn toolbar_icon_dim() -> Color { rgb(0x73, 0x75, 0x7D) }
pub fn toolbar_accent() -> Color { rgb(0x3B, 0x82, 0xF6) }
pub fn toolbar_hover() -> Color { rgba(0xFF, 0xFF, 0xFF, 0x1A) }
pub fn toolbar_active() -> Color { rgba(0x3B, 0x82, 0xF6, 0x47) }

/// 주석 도구의 기본 색 여덟 가지. 편집 창의 `1`~`8` 키와 이어져 있다.
pub fn swatches() -> [Color; 8] { [
    rgb(0xFF, 0x3B, 0x30), // 빨강 — 기본
    rgb(0xFF, 0x95, 0x00), // 주황
    rgb(0xFF, 0xCC, 0x00), // 노랑
    rgb(0x34, 0xC7, 0x59), // 초록
    rgb(0x00, 0xC7, 0xBE), // 청록
    rgb(0x00, 0x7A, 0xFF), // 파랑
    rgb(0xAF, 0x52, 0xDE), // 보라
    rgb(0x1C, 0x1C, 0x1E), // 검정
] }

/// 굵기 견본. 편집 창의 `[` `]`가 이 목록을 오간다.
pub const THICKNESSES: [f32; 5] = [2.0, 3.0, 5.0, 8.0, 12.0];

// --- 치수 ---
//
// 상수는 **설계할 때의 크기**고, 실제로 쓰는 것은 아래 함수들이다. 데스크톱
// 글꼴 크기에 맞춘 배율(`render::scale`)을 곱해 돌려준다 — 그리는 자리에서
// 상수를 바로 쓰면 그 자리만 배율을 안 따라가 어긋난다.
//
// `px()`로 자기 숫자를 넘기는 길도 열어 둔다. 창마다 제 치수가 있는데
// 그것까지 여기 모아 두면 이 파일이 모든 창의 레이아웃을 알게 된다.
pub const FONT_SIZE: f32 = 13.0;
pub const FONT_SIZE_SMALL: f32 = 11.0;
pub const FONT_SIZE_LARGE: f32 = 15.0;
/// 모서리 반지름. **0 이다 — 각진 창을 쓴다.**
///
/// 둥근 모서리가 싫다는 요청이라 6.0 에서 0 으로 내렸다. 값만 바꾸면 되게
/// 되어 있다 — `widgets::rounded_path` 가 반지름이 0 이면 평범한 사각형
/// 경로를 돌려주므로, `fill_rounded`/`stroke_rounded` 를 부르는 60여 곳이
/// 전부 이 한 줄을 따라온다. 함수 이름이 `rounded` 로 남은 것은 호출부를
/// 전부 건드리지 않으려는 것이고, 각지게 하려고 호출부를 `fill_rect` 로
/// 바꿀 이유도 없다 — 언젠가 값을 되돌리고 싶어지면 여기만 고친다.
///
/// `number_radius()` 는 이것과 무관하다. 저쪽은 사용자가 그리는 번호 스티커
/// **원** 의 반지름이라 UI 모서리와 아무 상관이 없다.
pub const RADIUS: f32 = 0.0;
pub const PADDING: f32 = 10.0;
pub const ROW_HEIGHT: f32 = 30.0;
pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const TOOL_BUTTON: f32 = 34.0;

/// 데스크톱 글꼴에 맞춘 배율 그 자체. 치수 하나를 옮길 때는 `px`를 쓴다.
#[inline]
pub fn ui_scale() -> f32 {
    super::scale::ui_scale()
}

/// 설계 치수 하나를 지금 배율로 옮긴다.
#[inline]
pub fn px(design: f32) -> f32 {
    design * super::scale::ui_scale()
}

#[inline]
pub fn font_size() -> f32 {
    px(FONT_SIZE)
}
#[inline]
pub fn font_size_small() -> f32 {
    px(FONT_SIZE_SMALL)
}
#[inline]
pub fn font_size_large() -> f32 {
    px(FONT_SIZE_LARGE)
}
#[inline]
pub fn radius() -> f32 {
    px(RADIUS)
}
#[inline]
pub fn padding() -> f32 {
    px(PADDING)
}
#[inline]
pub fn row_height() -> f32 {
    px(ROW_HEIGHT)
}
#[inline]
pub fn toolbar_height() -> f32 {
    px(TOOLBAR_HEIGHT)
}
#[inline]
pub fn tool_button() -> f32 {
    px(TOOL_BUTTON)
}

/// 색을 조금 밝게/어둡게. 눌림 상태를 만들 때 쓴다.
/// 팔레트를 상수가 아니라 함수로 둔 이유: tiny-skia의 `Color`는 const로
/// 만들 수 없다(f32 네 개를 정규화해서 담는다). 상수 흉내를 내느라
/// `LazyLock`이나 `ColorU8` 변환을 끼우는 것보다, 그냥 함수로 두는 쪽이
/// 호출하는 자리에서 읽기 좋다.
pub fn shade(c: Color, factor: f32) -> Color {
    Color::from_rgba(
        (c.red() * factor).clamp(0.0, 1.0),
        (c.green() * factor).clamp(0.0, 1.0),
        (c.blue() * factor).clamp(0.0, 1.0),
        c.alpha(),
    )
    .unwrap_or(c)
}

pub fn with_alpha(c: Color, a: f32) -> Color {
    Color::from_rgba(c.red(), c.green(), c.blue(), a.clamp(0.0, 1.0)).unwrap_or(c)
}

/// 그 색 위에 글자를 얹을 때 검정이 나은지 흰색이 나은지.
pub fn contrasting_text(c: Color) -> Color {
    let luma = 0.299 * c.red() + 0.587 * c.green() + 0.114 * c.blue();
    if luma > 0.6 {
        rgb(0x10, 0x10, 0x10)
    } else {
        rgb(0xFF, 0xFF, 0xFF)
    }
}

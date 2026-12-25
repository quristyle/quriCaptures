//! 편집 창 — 툴바·탭·입력. Windows 판의 EditorWindow 자리.
//!
//! 창은 하나이고 캡처마다 **탭**이 는다. 캡처할 때마다 창을 띄우면 창마다
//! 이미지 한 벌이 메모리에 남아 금방 수백 MB가 된다.
//!
//! 탭은 **8개까지**다. 꽉 차면 편집하지 않은 가장 오래된 탭부터 밀어내고,
//! 전부 편집 중이면 버려도 되는지 묻는다.

use qc_core::app::settings::Settings;
use qc_core::image::{CpuImage, Rect};
use qc_core::render::{theme, widgets as w, SharedFonts};
use qc_core::{qc_debug, qc_info};
use qc_ui::{Cursor, Event, Key, Modifiers, MouseButton, Ui, WindowId, WindowKind, WindowOptions};
use tiny_skia::Rect as SkRect;

use crate::canvas::{Canvas, ViewState, ZOOM_MAX, ZOOM_MIN};
use crate::icons::{self, Icon};
use crate::document::{Document, Point, Shape, ShapeKind};
use crate::ocr_panel::{OcrPanel, PanelAction};

pub const MAX_TABS: usize = 8;

fn tabbar_h() -> f32 { theme::px(30.0) }
fn toolbar_h() -> f32 { theme::px(33.0) }
fn status_h() -> f32 { theme::px(24.0) }
/// 우리가 그리는 제목 표시줄의 높이. 설정 창과 같은 값이다 — 두 창을 나란히
/// 띄웠을 때 제목줄 높이가 다르면 한쪽이 잘못 만들어진 것처럼 보인다.
fn title_h() -> f32 { theme::px(40.0) }
/// 창 가장자리에서 "크기 조절"로 치는 띠의 두께.
///
/// OS 테두리를 뺐으니 잡을 곳도 우리가 만들어야 한다. 3px 로 해 봤더니
/// 데스크톱 배율이 높을 때 집기가 어려웠고, 10px 은 캔버스 왼쪽 끝에
/// 그리려다 창이 끌리는 일이 잦았다.
fn resize_edge() -> f32 { theme::px(5.0) }
/// 제목 표시줄 오른쪽 닫기(×) 단추의 너비.
fn title_btn_w() -> f32 { theme::px(44.0) }
/// 스크롤바 두께와 가장자리 여백. "지금보다 반으로" 라는 말에 10→5 로
/// 줄였다. 그림 위에 얹히는 띠라 얇을수록 덜 가린다.
fn sb_thick() -> f32 { theme::px(5.0) }
fn sb_pad() -> f32 { theme::px(3.0) }
/// **집을 수 있는** 두께. 그리는 두께와 따로 둔다 — 5px 짜리 띠를 그대로
/// 과녁으로 쓰면 배율이 높은 화면에서도 한 번에 잡기 어렵다. 그려진 띠에서
/// 캔버스 안쪽으로만 넓힌다(바깥쪽은 창 가장자리 크기 조절 자리라 겹치면
/// 끄는 것이 엉킨다).
fn sb_grab() -> f32 { theme::px(12.0) }
/// 손잡이 최소 길이. 아주 많이 확대하면 손잡이가 점이 되어 잡을 수 없다.
fn sb_min_thumb() -> f32 { theme::px(28.0) }
// Windows 판과 같은 치수 (kButtonSize / kButtonGap / kSwatchSize).
// 툴바 치수. 두 번 줄였다 — 단추 30→25→21, 견본 22→19→16, 툴바 높이
// 46→39→33. "여전히 크다"는 말에 같은 비율로 한 단계 더 내렸다.
//
// 아이콘은 `icons::draw` 가 상자 크기에 비례해 그리므로 이 숫자만 바꾸면
// 같이 따라온다. 더 줄일 거라면 여기가 바닥에 가깝다 — 단추 21px 은
// 배율 1.0 에서 과녁이 겨우 손가락 하나 폭이고, 테두리와 안쪽 여백을
// 빼면 글리프에 남는 자리가 12px 남짓이라 선이 뭉개지기 시작한다.
fn btn() -> f32 { theme::px(21.0) }
fn btn_gap() -> f32 { theme::px(3.0) }
fn swatch() -> f32 { theme::px(16.0) }
fn sep() -> f32 { theme::px(8.0) }
fn edge_pad() -> f32 { theme::px(8.0) }
fn slider_track_max() -> f32 { theme::px(78.0) }
fn slider_track_min() -> f32 { theme::px(56.0) }
fn slider_value_w() -> f32 { theme::px(26.0) }
fn slider_knob() -> f32 { theme::px(6.0) }
fn thickness_track() -> f32 { theme::px(78.0) }
fn alpha_track() -> f32 { theme::px(58.0) }

/// 툴바가 겹치지 않고 들어가는 최소 너비.
///
/// 접을 수 있는 것(슬라이더 둘)은 빼고, 자리를 꼭 차지하는 것만 더한다 —
/// 도구 · 회전/되돌리기 · 색 견본 · 굵기 점 · 오른쪽 묶음.
fn toolbar_min_width() -> f32 {
    let tools = (TOOLS.len() + 1) as f32 * (btn() + btn_gap()); // +1 은 번호 고르개
    let history = sep() + 4.0 * (btn() + btn_gap());
    let swatches = sep() + 9.0 * (swatch() + btn_gap()); // 색 여덟 + 팔레트 단추
    let dot = sep() + btn() + btn_gap();
    // 굵기 슬라이더는 접히면 굵기를 연속으로 줄 길이 사라진다. 가장 짧은
    // 길이만큼은 자리를 잡아 둔다. 다듬기 슬라이더는 접혀도 된다 —
    // 한 번 맞춰 두고 거의 건드리지 않는 값이다.
    let thickness = sep() + slider_track_min() + slider_value_w() + btn_gap();
    let right = 4.0 * (btn() + btn_gap());
    // 여유 한 칸. 창 관리자가 요청한 너비에서 몇 픽셀을 떼어 가는 일이
    // 있는데, 딱 맞게 잡아 두면 그 몇 픽셀 때문에 굵기 슬라이더가 접힌다.
    let slack = sep();
    (edge_pad() * 2.0 + tools + history + swatches + dot + thickness + right + slack).ceil()
}

/// 크기 조절로 줄일 수 있는 바닥.
///
/// **0 이나 음수로 내려가면 표면을 다시 잡다가 깨진다.** 거기까지 가지 않아도
/// 툴바가 접히기 시작하는 너비 아래로는 쓸모가 없고, 세로로는 제목줄·툴바·
/// 상태줄만 남고 캔버스가 사라진다. 둘 다 막는다.
fn min_w() -> i32 { toolbar_min_width() as i32 }
fn min_h() -> i32 {
    // 캔버스가 한 줌이라도 남아야 "작업하던 창을 줄인 것"이지 "창이 망가진
    // 것"으로 보이지 않는다.
    (title_h() + tabbar_h() + toolbar_h() + status_h() + theme::px(120.0)) as i32
}

/// 창의 어느 가장자리를 잡았나. 크기 조절에만 쓴다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Edge {
    fn left(self) -> bool { matches!(self, Edge::Left | Edge::TopLeft | Edge::BottomLeft) }
    fn right(self) -> bool { matches!(self, Edge::Right | Edge::TopRight | Edge::BottomRight) }
    fn top(self) -> bool { matches!(self, Edge::Top | Edge::TopLeft | Edge::TopRight) }
    fn bottom(self) -> bool { matches!(self, Edge::Bottom | Edge::BottomLeft | Edge::BottomRight) }

    /// 올려 두었을 때 보여 줄 포인터. 어디를 잡으면 어느 쪽이 늘어나는지는
    /// 커서 말고는 알려 줄 길이 없다.
    fn cursor(self) -> Cursor {
        match self {
            Edge::Left | Edge::Right => Cursor::ResizeH,
            Edge::Top | Edge::Bottom => Cursor::ResizeV,
            Edge::TopLeft | Edge::BottomRight => Cursor::ResizeNwse,
            Edge::TopRight | Edge::BottomLeft => Cursor::ResizeNesw,
        }
    }

    /// 잡을 때의 창 자리와 그동안 포인터가 움직인 거리로 새 자리를 낸다.
    ///
    /// 왼쪽·위를 끌 때는 **왼위 모서리가 같이 움직인다.** 최소 크기에 닿은
    /// 뒤에도 모서리를 계속 밀면 창이 반대쪽으로 기어가므로, 먼저 움직일 수
    /// 있는 만큼으로 거리를 잘라 두고 그 값을 자리와 크기에 함께 쓴다.
    fn apply(self, start: Rect, dx: i32, dy: i32) -> Rect {
        let (mut x, mut y) = (start.left, start.top);
        let (mut w, mut h) = (start.width(), start.height());
        if self.left() {
            let d = dx.min(w - min_w());
            x += d;
            w -= d;
        } else if self.right() {
            w = (w + dx).max(min_w());
        }
        if self.top() {
            let d = dy.min(h - min_h());
            y += d;
            h -= d;
        } else if self.bottom() {
            h = (h + dy).max(min_h());
        }
        Rect::from_xywh(x, y, w, h)
    }
}

/// 사용자가 고르는 도구.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Rectangle,
    FilledRectangle,
    Ellipse,
    FilledEllipse,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Number,
    Mosaic,
    Blur,
    Crop,
    Ocr,
}

impl Tool {
    /// 설정 파일에 적을 이름. **순서가 아니라 뜻으로** 적는다 — 숫자로
    /// 적으면 가운데에 도구를 하나 끼우는 순간 남의 설정 파일이 엉뚱한
    /// 도구를 가리킨다.
    fn key(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Rectangle => "rect",
            Tool::FilledRectangle => "rect-filled",
            Tool::Ellipse => "ellipse",
            Tool::FilledEllipse => "ellipse-filled",
            Tool::Line => "line",
            Tool::Arrow => "arrow",
            Tool::Pen => "pen",
            Tool::Highlighter => "highlighter",
            Tool::Text => "text",
            Tool::Number => "number",
            Tool::Mosaic => "mosaic",
            Tool::Blur => "blur",
            Tool::Crop => "crop",
            Tool::Ocr => "ocr",
        }
    }

    /// 설정 파일의 이름을 도구로. 모르는 글자면 `None` — 부르는 쪽이
    /// 기본값으로 떨어진다.
    ///
    /// **자르기는 돌려주지 않는다.** 한 번 쓰고 끝나는 도구라 자르자마자
    /// 스스로 선택 도구로 돌아가는데(`finish_crop`), 그 사이에 창을 닫았다고
    /// 다음에 자르기를 쥔 채로 열리면 그림 위에서 엉뚱하게 끌리기 쉽다.
    fn from_key(s: &str) -> Option<Tool> {
        let t = [
            Tool::Select,
            Tool::Rectangle,
            Tool::FilledRectangle,
            Tool::Ellipse,
            Tool::FilledEllipse,
            Tool::Line,
            Tool::Arrow,
            Tool::Pen,
            Tool::Highlighter,
            Tool::Text,
            Tool::Number,
            Tool::Mosaic,
            Tool::Blur,
        ]
        .into_iter()
        .find(|t| t.key() == s)?;
        Some(t)
    }

    /// 끌어 그릴 때 덧쇠로 할 수 있는 일. 없으면 `None`.
    fn modifier_hint(self) -> Option<&'static str> {
        match self {
            Tool::Rectangle | Tool::FilledRectangle | Tool::Mosaic | Tool::Blur => {
                Some("Shift 정사각형 · Ctrl 중심에서")
            }
            Tool::Ellipse | Tool::FilledEllipse => Some("Shift 정원 · Ctrl 중심에서"),
            Tool::Line | Tool::Arrow => Some("Shift 45° 단위 · Ctrl 중심에서"),
            Tool::Ocr => Some("글자가 있는 영역을 드래그하세요"),
            _ => None,
        }
    }

    fn kind(self) -> Option<ShapeKind> {
        Some(match self {
            Tool::Rectangle | Tool::FilledRectangle => ShapeKind::Rectangle,
            Tool::Ellipse | Tool::FilledEllipse => ShapeKind::Ellipse,
            Tool::Line => ShapeKind::Line,
            Tool::Arrow => ShapeKind::Arrow,
            Tool::Pen => ShapeKind::Pen,
            Tool::Highlighter => ShapeKind::Highlighter,
            Tool::Text => ShapeKind::Text,
            Tool::Number => ShapeKind::Number,
            Tool::Mosaic => ShapeKind::Mosaic,
            Tool::Blur => ShapeKind::Blur,
            _ => return None,
        })
    }
    /// 속을 채워 그리는 도구인지.
    fn filled(self) -> bool {
        matches!(self, Tool::FilledRectangle | Tool::FilledEllipse)
    }

    /// 같은 도형의 "테두리 ⇄ 채우기" 짝. 같은 키를 다시 누르면 넘어간다.
    fn fill_counterpart(self) -> Option<Tool> {
        Some(match self {
            Tool::Rectangle => Tool::FilledRectangle,
            Tool::FilledRectangle => Tool::Rectangle,
            Tool::Ellipse => Tool::FilledEllipse,
            Tool::FilledEllipse => Tool::Ellipse,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Tool::Select => "선택/이동",
            Tool::Rectangle => "사각형",
            Tool::FilledRectangle => "채운 사각형",
            Tool::Ellipse => "타원",
            Tool::FilledEllipse => "채운 타원",
            Tool::Line => "직선",
            Tool::Arrow => "화살표",
            Tool::Pen => "펜",
            Tool::Highlighter => "형광펜",
            Tool::Text => "텍스트",
            Tool::Number => "번호 스티커",
            Tool::Mosaic => "모자이크",
            Tool::Blur => "블러",
            Tool::Crop => "자르기",
            Tool::Ocr => "텍스트 추출",
        }
    }
    fn accel(self) -> &'static str {
        match self {
            Tool::Select => "V", Tool::Rectangle => "R", Tool::Ellipse => "E",
            Tool::FilledRectangle => "R 두 번", Tool::FilledEllipse => "E 두 번",
            Tool::Line => "L", Tool::Arrow => "A", Tool::Pen => "P",
            Tool::Highlighter => "H", Tool::Text => "T", Tool::Number => "N",
            Tool::Mosaic => "M", Tool::Blur => "B", Tool::Crop => "C",
            Tool::Ocr => "O",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Tool::Select => Icon::Select,
            Tool::Rectangle => Icon::Rectangle,
            Tool::FilledRectangle => Icon::FilledRectangle,
            Tool::Ellipse => Icon::Ellipse,
            Tool::FilledEllipse => Icon::FilledEllipse,
            Tool::Line => Icon::Line,
            Tool::Arrow => Icon::Arrow,
            Tool::Pen => Icon::Pen,
            Tool::Highlighter => Icon::Highlighter,
            Tool::Text => Icon::Text,
            Tool::Number => Icon::Number,
            Tool::Mosaic => Icon::Mosaic,
            Tool::Blur => Icon::Blur,
            Tool::Crop => Icon::Crop,
            Tool::Ocr => Icon::Ocr,
        }
    }
}

const TOOLS: [Tool; 15] = [
    Tool::Select,
    // 테두리와 채우기를 나란히 둔다. 떨어뜨려 놓으면 둘이 같은 도형의
    // 두 모습이라는 것이 안 보인다.
    Tool::Rectangle, Tool::FilledRectangle,
    Tool::Ellipse, Tool::FilledEllipse,
    Tool::Line, Tool::Arrow,
    Tool::Pen, Tool::Highlighter, Tool::Text, Tool::Number, Tool::Mosaic,
    Tool::Blur, Tool::Crop, Tool::Ocr,
];

/// 툴바에 놓이는 것. 도구 외에 바로 실행되는 동작도 섞여 있다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    /// 우리가 그린 제목 표시줄. 잡으면 창이 끌린다.
    TitleBar,
    /// 제목 표시줄 오른쪽의 닫기(×). 툴바의 닫기와 같은 일을 한다.
    WindowClose,
    /// 작업 표시줄로 내린다.
    WindowMinimize,
    /// 모니터 작업 영역에 꽉 채웠다 되돌린다.
    WindowMaximize,
    Tool(Tool),
    NumberValue,
    Smoothing,
    RotateLeft,
    RotateRight,
    Undo,
    Redo,
    Copy,
    Save,
    SaveAs,
    Swatch(usize),
    /// 팔레트를 열어 지금 색을 바꾼다.
    PaletteOpen,
    /// 굵기 미리보기 점 — 누르면 자주 쓰는 값으로 돈다.
    ThicknessDot,
    ThicknessSlider,
    AlphaSlider,
    Tab(usize),
    TabClose(usize),
}

struct Hot {
    item: Item,
    rect: SkRect,
    tip: String,
    enabled: bool,
}

/// 탭 하나 = 캡처 한 장.
///
/// 문서뿐 아니라 "그 탭을 떠날 때 보고 있던 상태"까지 같이 들고 있다. 탭을
/// 오갈 때마다 줌과 스크롤, 고른 주석이 초기화되면 작업하던 자리를 매번 다시
/// 찾아야 한다.
struct Tab {
    doc: Document,
    canvas: Canvas,
    view: ViewState,
    title: String,
}

/// 편집 창이 호스트에 요청하는 것.
pub enum Request {
    Copy(CpuImage),
    /// OCR 로 뽑아낸 글자를 클립보드에 올린다.
    CopyText(String),
    /// 지정 영역의 그림을 작업 스레드에서 OCR 처리하도록 넘긴다.
    ExtractText { id: u64, image: CpuImage },
    Save(CpuImage),
    SaveAs(CpuImage),
    /// 편집 창에서 바꾼 값 중 다음에도 쓰여야 하는 것 (굵기 · 팔레트 ·
    /// 최근 색 · 다듬기). 설정 파일은 캡처 쪽만 쓰므로 거기로 돌려보낸다.
    PrefsChanged(qc_core::app::settings::EditorPrefs),
    /// 열린 탭이 하나도 남지 않았다. 호스트는 여기서 프로세스를 접는다.
    Idle,
    None,
}

pub struct EditorWindow {
    window: WindowId,
    /// 창 크기를 들고 있는다. 그릴 때마다 플랫폼에 묻지 않으려는 것이다.
    size: (u32, u32),
    fonts: SharedFonts,

    tabs: Vec<Tab>,
    active: usize,

    tool: Tool,
    /// 견본 여덟 칸. 칸마다 오른쪽 클릭으로 바꿀 수 있다.
    palette: Vec<tiny_skia::Color>,
    /// 지금 고른 색. 견본 칸 중 하나일 수도, 선택기에서 직접 고른 색일
    /// 수도 있으므로 번호가 아니라 색 자체를 들고 있는다.
    color: tiny_skia::Color,
    /// 최근 선택기에서 고른 색들.
    recent_colors: Vec<tiny_skia::Color>,
    /// 선 굵기(px). 1~48을 연속으로 쓴다.
    thickness: f32,
    next_number: i32,
    smoothing: f32,
    /// 바뀐 값 중 캡처 쪽에 돌려보낼 것이 쌓여 있는지.
    prefs_dirty: bool,

    hots: Vec<Hot>,
    hover: Option<Item>,
    pressed: Option<Item>,
    hover_at: (f32, f32),

    /// 만드는 중인 도형.
    drafting: Option<Shape>,
    /// 끌어 만들기 시작할 때 **처음 누른 자리**.
    ///
    /// 「중심에서 그리기」(Ctrl)는 `p0` 를 반대쪽으로 밀어내므로, 도형이
    /// 들고 있는 `p0` 로는 기준을 되찾을 수 없다. 누른 자리를 따로 둔다.
    draft_anchor: Option<Point>,
    /// 고른 도형을 끌고 있다 — (도형 번호, 마지막 커서 위치).
    moving: Option<(usize, Point)>,
    /// 핸들을 끌고 있다 — (도형 번호, 핸들 번호).
    resizing: Option<(usize, usize)>,
    /// 자르기 영역을 끌고 있다.
    cropping: Option<(Point, Point)>,
    /// 텍스트 추출(OCR) 영역을 끌고 있다.
    ocr_selecting: Option<(Point, Point)>,
    /// 오른쪽에 붙어 열리는 텍스트 추출 결과 패널.
    ocr_panel: Option<OcrPanel>,
    /// OCR 요청 일련번호. 늦게 도착한 이전 결과를 가르는 데 쓴다.
    ocr_seq: u64,
    /// 가운데 버튼으로 화면을 끌고 있다.
    panning: Option<(f32, f32)>,
    /// 스크롤바 손잡이를 끌고 있다 — (가로인가, 손잡이 안에서 잡은 자리).
    sb_drag: Option<(bool, f32)>,
    /// 제목 표시줄을 잡고 창을 옮기는 중 — (누를 때의 포인터 **화면** 좌표,
    /// 그때의 창 자리). 창 좌표를 쓰면 창이 따라 움직이는 바람에 매 이벤트
    /// 기준점이 달라져 창이 손에서 미끄러진다.
    drag: Option<((i32, i32), Rect)>,
    /// 가장자리를 잡고 크기를 바꾸는 중 — (어느 쪽, 포인터 화면 좌표, 창 자리).
    /// 도형 핸들을 끄는 `resizing` 과 다른 것이다.
    win_resize: Option<(Edge, (i32, i32), Rect)>,
    /// 제목줄을 마지막으로 누른 시각. 두 번 누른 것을 가리는 데만 쓴다 —
    /// `MouseDown` 에 누른 횟수가 실려 오지 않아 우리가 센다.
    last_title_click: Option<std::time::Instant>,
    /// 최대화 전의 자리. `Some` 이면 지금 최대화 상태다.
    ///
    /// OS 의 최대화를 쓰지 않는 이유는 [`qc_ui::Ui::minimize`] 머리말에
    /// 적었다. 되돌릴 자리를 우리가 들고 있어야 한다.
    restore_rect: Option<Rect>,
    /// 글자를 입력 중인 도형.
    editing_text: Option<usize>,

    status: String,
    pub closed: bool,
}

impl EditorWindow {
    pub fn new(ui: &mut Ui, fonts: SharedFonts, settings: &Settings) -> Result<EditorWindow, String> {
        // **커서가 있는 모니터**에 띄운다. `screen_rect()` 는 모든 모니터를
        // 합친 가상 화면이라, 그 72% 로 열면 모니터가 셋일 때 4147px 짜리
        // 창이 세 화면에 걸쳐 뜬다. 실제로 그렇게 떴다 — 장식을 떼기 전에는
        // 최대화나 스냅으로 빠져나올 수 있었는데 이제 그 길도 없다.
        let at = ui.pointer_position();
        let screen = ui.monitor_rect_at(at.0, at.1);
        // 화면의 72%로 열되, **툴바가 들어갈 만큼**은 확보한다. 데스크톱
        // 글꼴이 크면 단추도 같이 커져서 72%로는 모자랄 수 있고, 그러면
        // 오른쪽 묶음(복사·저장·닫기)이 색 견본 위에 겹쳐 그려진다.
        let width = ((screen.width() as f32 * 0.72) as i32)
            .max(toolbar_min_width() as i32)
            .min(screen.width());
        let height = ((screen.height() as f32 * 0.78) as i32).max(min_h());
        let rect = Rect::from_xywh(
            screen.left + (screen.width() - width) / 2,
            screen.top + (screen.height() - height) / 2,
            width,
            height,
        );
        // 장식 없는 창. 제목 표시줄·테두리·크기 조절까지 우리가 맡는다
        // (`draw_title_bar` · `edge_at`). 설정 창과 같은 길이다 — OS 가
        // 그려 주는 테두리를 섞으면 창 하나에 테마가 둘이 된다.
        let window = ui
            .create_window(WindowOptions::new(WindowKind::Frameless, rect, "quriEditor"))?
            .id();
        // Windows 11 은 가만두면 창 모서리를 깎는다. 안에서 각지게 그려 놓고
        // 바깥 모서리만 둥글면 우리가 그린 테두리가 모서리에서 잘려 보인다.
        // X11 에서는 아무 일도 하지 않는다.
        ui.set_square_corners(window);
        ui.show(window);

        Ok(EditorWindow {
            window,
            size: (width as u32, height as u32),
            fonts,
            tabs: Vec::new(),
            active: 0,
            // 마지막에 쥐었던 도구와 색으로 연다. 캡처할 때마다 선택
            // 도구·첫 견본으로 돌아가면, 펜을 쓰는 사람은 열 때마다 같은
            // 두 번의 클릭을 되풀이하게 된다.
            tool: Tool::from_key(&settings.last_tool).unwrap_or(Tool::Select),
            palette: settings.palette_colors(),
            // 투명도까지 담긴 색이다. 비어 있거나 해석이 안 되면 팔레트
            // 첫 칸으로 떨어진다(처음 실행).
            color: qc_core::render::color::parse_hex(&settings.last_color)
                .or_else(|| settings.palette_colors().first().copied())
                .unwrap_or(theme::swatches()[0]),
            recent_colors: settings.recent_colors_parsed(),
            thickness: settings.stroke_thickness,
            next_number: 1,
            smoothing: (settings.stroke_smoothing as f32 / 100.0).clamp(0.0, 1.0),
            prefs_dirty: false,
            hots: Vec::new(),
            hover: None,
            pressed: None,
            hover_at: (0.0, 0.0),
            drafting: None,
            draft_anchor: None,
            moving: None,
            resizing: None,
            cropping: None,
            ocr_selecting: None,
            ocr_panel: None,
            ocr_seq: 0,
            panning: None,
            sb_drag: None,
            drag: None,
            win_resize: None,
            last_title_click: None,
            restore_rect: None,
            editing_text: None,
            status: String::new(),
            closed: false,
        })
    }


    /// 캡처 한 장을 새 탭으로 연다.
    pub fn open_image(&mut self, ui: &mut Ui, image: CpuImage, title: &str) -> Result<(), String> {
        if self.tabs.len() >= MAX_TABS {
            // 편집하지 않은 가장 오래된 탭부터 밀어낸다.
            match self.tabs.iter().position(|t| !t.doc.dirty()) {
                Some(i) => {
                    qc_debug!("탭이 꽉 차 편집하지 않은 탭 하나를 닫습니다");
                    self.tabs.remove(i);
                    self.adjust_ocr_region_after_remove(i);
                    if self.active > i { self.active -= 1; }
                }
                None => {
                    // 전부 편집 중이다. 버려도 되는지 묻는다.
                    let ok = self.ask(
                        ui,
                        "탭이 꽉 찼습니다",
                        &format!("탭 {MAX_TABS}개가 모두 편집 중입니다.\n가장 오래된 탭을 버리고 새 캡처를 열까요?"),
                        "버리고 열기",
                    );
                    if !ok {
                        return Err("탭이 꽉 찼습니다".into());
                    }
                    self.tabs.remove(0);
                    self.adjust_ocr_region_after_remove(0);
                    self.active = self.active.saturating_sub(1);
                }
            }
        }

        let doc = Document::new(image);
        let canvas = Canvas::new(&doc).ok_or("그림을 올리지 못했습니다")?;
        let mut view = ViewState::default();
        let (cw, ch) = self.canvas_size();
        canvas.fit(&doc, &mut view, cw, ch, false);

        self.tabs.push(Tab { doc, canvas, view, title: title.to_string() });
        self.active = self.tabs.len() - 1;
        self.next_number = self.tabs[self.active].doc.next_number();
        self.status = format!("{title} — 열었습니다");

        ui.show(self.window);
        ui.raise(self.window);
        self.redraw(ui);
        Ok(())
    }

    pub fn window(&self) -> WindowId {
        self.window
    }

    fn ocr_panel_width(&self) -> f32 {
        let vw = self.size.0 as f32;
        let max_w = (vw - theme::px(180.0)).max(0.0);
        theme::px(320.0).min(vw * 0.45).max(theme::px(220.0)).min(max_w)
    }

    fn ocr_panel_area(&self) -> Option<SkRect> {
        self.ocr_panel.as_ref()?;
        let pw = self.ocr_panel_width();
        if pw < 40.0 {
            return None;
        }
        let top = self.top_offset();
        let h = (self.size.1 as f32 - status_h() - top).max(1.0);
        Some(w::rect(self.size.0 as f32 - pw, top, pw, h))
    }

    fn canvas_area(&self) -> Rect {
        let top = self.top_offset();
        let right = match self.ocr_panel_area() {
            Some(p) => p.left().round() as i32,
            None => self.size.0 as i32,
        };
        Rect::new(
            0,
            top as i32,
            right.max(1),
            (self.size.1 as f32 - status_h()) as i32,
        )
    }

    fn close_ocr_panel(&mut self) {
        if self.ocr_panel.take().is_some() {
            self.clamp_pan();
            self.status = "텍스트 추출 패널을 닫았습니다".into();
        }
    }

    fn adjust_ocr_region_after_remove(&mut self, removed: usize) {
        if let Some(p) = &mut self.ocr_panel {
            p.source_region = match p.source_region {
                Some((t, _)) if t == removed => None,
                Some((t, r)) if t > removed => Some((t - 1, r)),
                other => other,
            };
        }
    }

    /// 작업 스레드에서 끝난 텍스트 추출 결과를 패널에 반영한다.
    pub fn on_ocr_result(&mut self, ui: &mut Ui, id: u64, result: Result<String, String>) {
        let Some(panel) = &mut self.ocr_panel else { return };
        if panel.request_id != id {
            return; // 이미 더 새 영역을 뽑았으므로 이전 결과는 버린다
        }
        match &result {
            Ok(text) if text.is_empty() => {
                self.status = "선택한 영역에서 글자를 찾지 못했습니다".into();
            }
            Ok(text) => {
                let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                self.status = format!("텍스트 추출 완료 ({chars}자 · Ctrl+C 로 복사)");
            }
            Err(_) => {
                self.status = "텍스트를 추출하지 못했습니다".into();
            }
        }
        panel.set_result(result);
        self.redraw(ui);
    }

    /// 캔버스가 시작하는 높이. 위에 쌓이는 줄의 합이다 — 제목 표시줄은 늘
    /// 있고, 탭 줄은 탭이 둘 이상일 때만 있다.
    ///
    /// **그리기와 히트테스트가 모두 이 하나를 본다.** 둘로 나누면 보이는
    /// 자리와 눌리는 자리가 어긋나고, 그 버그가 제일 찾기 어렵다.
    fn top_offset(&self) -> f32 {
        let tabs = if self.tabs.len() > 1 { tabbar_h() } else { 0.0 };
        title_h() + tabs + toolbar_h()
    }

    /// 포인터가 창 가장자리의 크기 조절 띠 위에 있나.
    ///
    /// 창 크기는 `ui` 에 묻는다 — `self.size` 는 `Resized` 가 와야 갱신되는데,
    /// 끌기 도중에는 한 박자 늦는다.
    fn edge_at(&self, ui: &Ui, x: f32, y: f32) -> Option<Edge> {
        let (w, h) = ui.size(self.window);
        let (w, h) = (w as f32, h as f32);
        if x < 0.0 || y < 0.0 || x >= w || y >= h {
            return None;
        }
        let t = resize_edge();
        let (l, r) = (x < t, x >= w - t);
        let (u, d) = (y < t, y >= h - t);
        Some(match (l, r, u, d) {
            (true, _, true, _) => Edge::TopLeft,
            (_, true, true, _) => Edge::TopRight,
            (true, _, _, true) => Edge::BottomLeft,
            (_, true, _, true) => Edge::BottomRight,
            (true, ..) => Edge::Left,
            (_, true, ..) => Edge::Right,
            (_, _, true, _) => Edge::Top,
            (_, _, _, true) => Edge::Bottom,
            _ => return None,
        })
    }

    /// 지금 무언가를 끌고 있나. 끌고 있는 동안에는 커서를 건드리지 않는다 —
    /// 선을 긋다가 가장자리에 닿았다고 포인터가 ↔ 로 바뀌면 어지럽다.
    fn busy(&self) -> bool {
        self.drafting.is_some()
            || self.moving.is_some()
            || self.resizing.is_some()
            || self.cropping.is_some()
            || self.ocr_selecting.is_some()
            || self.ocr_panel.as_ref().is_some_and(OcrPanel::is_dragging)
            || self.panning.is_some()
            || self.sb_drag.is_some()
            || self.pressed.is_some()
    }

    fn canvas_size(&self) -> (f32, f32) {
        let a = self.canvas_area();
        (a.width().max(1) as f32, a.height().max(1) as f32)
    }

    fn tab(&self) -> Option<&Tab> { self.tabs.get(self.active) }

    /// 지금 고른 것이 자유선이면 그 번호. 다듬기 슬라이더가 살아 있는지
    /// 판단하는 데 쓴다.
    fn selected_stroke(&self) -> Option<usize> {
        let t = self.tab()?;
        let i = t.view.selected?;
        t.doc.shapes().get(i).filter(|s| s.kind.is_stroke()).map(|_| i)
    }

    // -----------------------------------------------------------------------
    // 이벤트
    // -----------------------------------------------------------------------

    /// 중립 이벤트 하나를 처리한다.
    ///
    /// 마우스 이동을 모으는 일은 호스트가 한다(`host.rs`) — 이벤트를 꺼내는
    /// 쪽이 큐를 쥐고 있으므로 거기서 하는 편이 자연스럽고, 창마다 따로
    /// 모을 필요도 없다.
    pub fn handle_event(&mut self, ui: &mut Ui, event: &Event) -> Request {
        if event.window() != self.window {
            return Request::None;
        }
        match *event {
            Event::Expose { .. } => self.redraw(ui),

            Event::Resized { width, height, .. } => {
                if (width, height) != self.size {
                    self.size = (width, height);
                    if let Some(s) = ui.surface(self.window) {
                        s.resize(width, height);
                    }
                    // 줌은 그대로 두고 자리만 추스른다. 창을 키웠다고
                    // 보던 배율이 바뀌면 작업하던 자리를 다시 찾아야 한다.
                    //
                    // 전에는 가운데로 되돌렸는데, 확대해서 한쪽을 보고 있던
                    // 중이면 창을 조금 건드릴 때마다 보던 자리를 잃었다.
                    // 가두기만 하면 다 들어갈 때는 알아서 가운데로 간다.
                    self.clamp_pan();
                    self.redraw(ui);
                }
            }

            // 제목 표시줄의 × 는 이제 우리 것이라 여기로 오지 않는다. 남는
            // 것은 Alt+F4 와 작업 표시줄에서 닫는 길이고, 뜻은 같다.
            Event::CloseRequested { .. } => return self.close_window(ui),

            Event::KeyDown { key, mods, text, .. } => return self.on_key(ui, key, mods, text),

            Event::MouseMove { x, y, mods, .. } => self.on_motion(ui, x, y, mods),

            Event::MouseDown { x, y, button, mods, .. } => {
                return self.on_button_press(ui, button, x, y, mods)
            }

            Event::MouseUp { x, y, button, .. } => return self.on_button_release(ui, button, x, y),

            Event::Wheel { x, y, delta, mods, .. } => return self.on_wheel(ui, x, y, delta, mods),

            _ => {}
        }
        Request::None
    }

    /// `mods` 는 **지금 짚고 있는 덧쇠**다. 누를 때 한 번 보고 마는 것이
    /// 아니라 움직일 때마다 보기 때문에, 그리다 말고 Shift 를 눌러 정사각형으로
    /// 맞췄다가 떼면 다시 자유롭게 늘어난다.
    fn on_motion(&mut self, ui: &mut Ui, x: f32, y: f32, mods: Modifiers) {
        self.hover_at = (x, y);

        // 창을 옮기거나 크기를 바꾸는 중이면 그 일만 한다. 포인터를 잡아
        // 두었으므로 창 바깥으로 나가도 여기로 들어온다 — 그래서 창 안
        // 좌표(x, y)가 아니라 **화면 좌표**로 거리를 센다.
        if let Some((edge, grab, start)) = self.win_resize {
            let now = ui.pointer_position();
            ui.move_resize(self.window, edge.apply(start, now.0 - grab.0, now.1 - grab.1));
            return;
        }
        if let Some((grab, start)) = self.drag {
            let now = ui.pointer_position();
            let (dx, dy) = (now.0 - grab.0, now.1 - grab.1);

            // 꽉 찬 창을 **실제로 끌기 시작했으면** 여기서 원래 크기로
            // 되돌리고, 커서가 제목줄의 같은 비율 자리에 남도록 창을 붙인다.
            // 되돌리지 않으면 화면만 한 창이 통째로 끌려다니다가 나중에
            // 「되돌리기」를 누를 때 엉뚱한 데로 튄다.
            //
            // 문턱을 두는 것은 손떨림 때문이다. 1px 만 흔들려도 풀리면
            // 제목줄을 누르는 것조차 조심스러워진다.
            const DRAG_SLOP: i32 = 4;
            if self.restore_rect.is_some() && (dx.abs() > DRAG_SLOP || dy.abs() > DRAG_SLOP) {
                if let Some(prev) = self.restore_rect.take() {
                    let frac = if start.width() > 0 {
                        ((grab.0 - start.left) as f32 / start.width() as f32).clamp(0.0, 1.0)
                    } else {
                        0.5
                    };
                    let nx = grab.0 - (frac * prev.width() as f32) as i32;
                    let moved = Rect::from_xywh(nx, start.top, prev.width(), prev.height());
                    // 기준점을 새 자리로 갈아 끼운다. 안 바꾸면 다음 이동에서
                    // 꽉 찬 크기 기준으로 다시 계산해 창이 튄다.
                    self.drag = Some((grab, moved));
                    ui.move_resize(
                        self.window,
                        Rect::from_xywh(moved.left + dx, moved.top + dy, moved.width(), moved.height()),
                    );
                    return;
                }
            }

            // 크기는 그대로 두고 자리만 옮긴다.
            ui.move_resize(
                self.window,
                Rect::from_xywh(start.left + dx, start.top + dy, start.width(), start.height()),
            );
            return;
        }

        let area = self.canvas_area();
        let in_canvas = x >= area.left as f32
            && x < area.right as f32
            && y >= area.top as f32
            && y < area.bottom as f32;

        // 가장자리에 올라와 있으면 크기 조절 커서, 영역 선택 도구로 캔버스 위에
        // 있으면 십자 커서로 알려 준다.
        if !self.busy() {
            let c = self.edge_at(ui, x, y).map(Edge::cursor).unwrap_or_else(|| {
                if in_canvas && matches!(self.tool, Tool::Crop | Tool::Ocr) {
                    Cursor::Crosshair
                } else {
                    Cursor::Default
                }
            });
            ui.set_cursor(self.window, c);
        }

        // 텍스트 추출 패널에서 텍스트 선택이나 스크롤바를 끄는 중
        if self.ocr_panel.as_ref().is_some_and(OcrPanel::is_dragging) {
            let changed = self
                .ocr_panel
                .as_mut()
                .is_some_and(|p| p.on_mouse_move(&self.fonts, x, y));
            if changed {
                self.redraw(ui);
            }
            return;
        }

        if self.sb_drag.is_some() {
            self.drag_scrollbar(x, y);
            self.redraw(ui);
            return;
        }

        if let Some((px, py)) = self.panning {
            if let Some(t) = self.tabs.get_mut(self.active) {
                t.view.pan_x += x - px;
                t.view.pan_y += y - py;
            }
            self.panning = Some((x, y));
            self.clamp_pan();
            self.redraw(ui);
            return;
        }

        if let Some((a, _)) = self.ocr_selecting {
            let p = self.canvas_point(x, y);
            self.ocr_selecting = Some((a, p));
            self.redraw(ui);
            return;
        }

        if in_canvas {
            let p = self.canvas_point(x, y);
            if let Some(d) = &mut self.drafting {
                match self.draft_anchor {
                    Some(a) => d.set_drag_end_modified(a, p, mods.shift, mods.ctrl),
                    None => d.set_drag_end(p),
                }
                self.redraw(ui);
                return;
            }
            if let Some((i, last)) = self.moving {
                let (dx, dy) = (p.x - last.x, p.y - last.y);
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if let Some(mut s) = t.doc.shapes().get(i).cloned() {
                        s.translate(dx, dy);
                        t.doc.update_interactive(i, s);
                    }
                }
                self.moving = Some((i, p));
                self.redraw(ui);
                return;
            }
            if let Some((i, h)) = self.resizing {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if let Some(mut s) = t.doc.shapes().get(i).cloned() {
                        s.drag_handle(h, p);
                        t.doc.update_interactive(i, s);
                    }
                }
                self.redraw(ui);
                return;
            }
            if let Some((a, _)) = self.cropping {
                self.cropping = Some((a, p));
                self.redraw(ui);
                return;
            }
        }

        // 슬라이더를 누른 채 움직이는 중
        if self.pressed == Some(Item::Smoothing) {
            self.drag_smoothing(x);
            self.redraw(ui);
            return;
        }
        if self.pressed == Some(Item::ThicknessSlider) {
            self.drag_thickness(x);
            self.redraw(ui);
            return;
        }
        if self.pressed == Some(Item::AlphaSlider) {
            self.drag_alpha(x);
            self.redraw(ui);
            return;
        }

        // 텍스트 추출 패널 위 호버 갱신
        if self.ocr_panel_area().is_some_and(|r| w::hit(r, x, y)) {
            let had_hover = self.hover.take().is_some();
            let changed = self
                .ocr_panel
                .as_mut()
                .is_some_and(|p| p.on_mouse_move(&self.fonts, x, y));
            if had_hover || changed {
                self.redraw(ui);
            }
            return;
        }

        let h = self.hit(x, y);
        // 같은 것 위에서 움직일 때 다시 그리는 것은 **툴팁이 커서를 따라가야
        // 해서**다. 툴팁이 없는 것 위에서는 그릴 이유가 없다 — 제목 표시줄은
        // 창 너비를 통째로 덮고 있어서, 가리지 않으면 거기를 지나가는 동안
        // 매 이동마다 캔버스까지 새로 그린다.
        let follows_tooltip = match self.hover {
            Some(it) => self.hots.iter().any(|t| t.item == it && !t.tip.is_empty()),
            None => false,
        };
        if h != self.hover {
            self.hover = h;
            self.redraw(ui);
        } else if follows_tooltip {
            self.redraw(ui);
        }
    }

    fn on_wheel(&mut self, ui: &mut Ui, x: f32, y: f32, delta: i32, mods: qc_ui::Modifiers) -> Request {
        if self.ocr_panel_area().is_some_and(|r| w::hit(r, x, y)) {
            if let Some(panel) = &mut self.ocr_panel {
                panel.on_wheel(delta);
            }
            self.redraw(ui);
            return Request::None;
        }
        let area = self.canvas_area();
        let in_canvas = x >= area.left as f32
            && x < area.right as f32
            && y >= area.top as f32
            && y < area.bottom as f32;
        if !in_canvas {
            if y >= area.top as f32 {
                return Request::None;
            }
            // 툴바 위에서 휠을 돌리면 굵기가 바뀐다. 슬라이더를 정확히
            // 집지 않아도 되는 빠른 길이다.
            self.set_thickness(self.thickness + delta as f32);
            self.redraw(ui);
            return self.prefs_request();
        }
        if let Some(t) = self.tabs.get_mut(self.active) {
            // 휠 자체가 줌이라 이동은 덧쇠를 짚는다.
            if mods.ctrl {
                t.view.pan_y += delta as f32 * 60.0;
            } else if mods.shift {
                t.view.pan_x += delta as f32 * 60.0;
            } else {
                let factor = if delta > 0 { 1.12 } else { 1.0 / 1.12 };
                t.canvas.zoom_at(&mut t.view, factor, x, y - area.top as f32);
            }
        }
        self.clamp_pan();
        self.update_zoom_status();
        self.redraw(ui);
        Request::None
    }

    fn on_button_press(
        &mut self,
        ui: &mut Ui,
        button: MouseButton,
        x: f32,
        y: f32,
        mods: qc_ui::Modifiers,
    ) -> Request {
        let _ = mods;
        let area = self.canvas_area();
        let in_panel = self.ocr_panel_area().is_some_and(|r| w::hit(r, x, y));
        let in_canvas = x >= area.left as f32
            && x < area.right as f32
            && y >= area.top as f32
            && y < area.bottom as f32;

        // 가장자리가 **무엇보다 먼저다.** 띠가 캔버스와 툴바 위에 겹쳐 있어서
        // 뒤로 밀면 영영 잡히지 않는다.
        //
        // 포인터를 잡아 두는 것이 핵심이다. 안 잡으면 창 바깥으로 나가는
        // 순간 이동 이벤트가 끊겨 크기가 그 자리에 멈춘다. OS 에 맡기는
        // 길(`WM_NCLBUTTONDOWN`/`_NET_WM_MOVERESIZE`)은 장식 없는 창에서
        // 듣지 않는다 — 설정 창에서 이미 셋 다 해 보고 접었다.
        if button == MouseButton::Left {
            if let Some(edge) = self.edge_at(ui, x, y) {
                if ui.grab_input(self.window) {
                    // 꽉 찬 창의 가장자리를 끌면 더는 최대화가 아니다.
                    // 기억해 둔 자리를 버리지 않으면 단추가 「되돌리기」로
                    // 남아 있다가 엉뚱한 자리로 튄다.
                    self.restore_rect = None;
                    self.win_resize = Some((edge, ui.pointer_position(), ui.window_rect(self.window)));
                }
                self.pressed = None;
                return Request::None;
            }
        }

        // 텍스트 추출 패널 클릭 처리
        if in_panel {
            if button == MouseButton::Left {
                self.commit_text();
                let fonts = self.fonts.clone();
                if let Some(panel) = &mut self.ocr_panel {
                    let _ = panel.on_mouse_down(&fonts, x, y);
                }
                self.redraw(ui);
            }
            return Request::None;
        }

        // 스크롤바가 먼저다. 캔버스 위에 떠 있으니 그림 그리기에 먹히면
        // 잡을 수가 없다.
        if button == MouseButton::Left && in_canvas && self.press_scrollbar(x, y) {
            self.redraw(ui);
            return Request::None;
        }

        match button {
            MouseButton::Middle => {
                self.panning = Some((x, y));
                return Request::None;
            }
            // 툴바의 색 견본은 오른쪽 클릭으로 그 칸의 색을 바꾼다.
            MouseButton::Right if !in_canvas => {
                match self.hit(x, y) {
                    Some(Item::Swatch(i)) => {
                        let at = self.popup_anchor(ui, Item::Swatch(i));
                        self.open_color_picker(ui, Some(i), at);
                        let r = self.prefs_request();
                        self.redraw(ui);
                        return r;
                    }
                    Some(Item::PaletteOpen) => {
                        let at = self.popup_anchor(ui, Item::PaletteOpen);
                        self.open_color_picker(ui, None, at);
                        let r = self.prefs_request();
                        self.redraw(ui);
                        return r;
                    }
                    _ => return Request::None,
                }
            }
            MouseButton::Right if in_canvas => {
                // 오른쪽 버튼 — 고른 것 해제, 만들던 것 취소.
                self.cancel_drafting();
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.view.selected = None;
                }
                self.redraw(ui);
                return Request::None;
            }
            MouseButton::Left => {}
            _ => return Request::None,
        }

        // 제목 표시줄·툴바·탭 영역
        if !in_canvas {
            let hit = self.hit(x, y);
            // 제목 표시줄을 잡으면 **우리가 끈다.** 가장자리와 같은 방식이다.
            if hit == Some(Item::TitleBar) {
                // 두 번 눌렀나. 장식을 떼면서 OS 가 해 주던 「제목줄 더블클릭
                // = 최대화」가 같이 사라졌다. 여기서 되살린다.
                //
                // 간격은 `qc_ui::tray` 의 두 번 클릭 판정과 같은 값을 쓴다.
                // 트레이와 창에서 기준이 다르면 손이 헷갈린다.
                let now = std::time::Instant::now();
                let twice = self
                    .last_title_click
                    .is_some_and(|t| now.duration_since(t) < qc_ui::DOUBLE_CLICK);
                self.last_title_click = Some(now);
                if twice {
                    // 끌기로 넘어가지 않게 여기서 끝낸다. 안 그러면 두 번째
                    // 누름이 곧바로 끌기가 되어 창이 손에 붙는다.
                    self.last_title_click = None;
                    self.toggle_maximize(ui);
                    self.pressed = None;
                    self.redraw(ui);
                    return Request::None;
                }

                // 꽉 찬 창이라도 **여기서는 풀지 않는다.** 누르자마자 풀면
                // 두 가지가 깨진다. 두 번 누르기의 첫 누름이 최대화를 풀어
                // 버려 두 번째가 다시 최대화해 제자리걸음이 되고, 제목줄을
                // 그냥 한 번 누르기만 해도 창이 작아진다. 둘 다 실측으로
                // 확인했다. 푸는 것은 실제로 끌기 시작할 때다
                // (`on_mouse_move` 의 `drag` 가지).
                if ui.grab_input(self.window) {
                    self.drag = Some((ui.pointer_position(), ui.window_rect(self.window)));
                }
                self.pressed = None;
                return Request::None;
            }
            self.pressed = hit;
            if self.pressed == Some(Item::Smoothing) {
                self.drag_smoothing(x);
            }
            if self.pressed == Some(Item::ThicknessSlider) {
                self.drag_thickness(x);
            }
            if self.pressed == Some(Item::AlphaSlider) {
                self.drag_alpha(x);
            }
            self.redraw(ui);
            return Request::None;
        }

        // 캔버스
        self.commit_text();
        if let Some(panel) = &mut self.ocr_panel {
            panel.focused = false;
        }
        let p = self.canvas_point(x, y);
        let origin = (0.0, area.top as f32);

        match self.tool {
            Tool::Crop => {
                self.cropping = Some((p, p));
            }
            Tool::Ocr => {
                self.ocr_selecting = Some((p, p));
            }
            Tool::Select => {
                let Some(t) = self.tabs.get_mut(self.active) else { return Request::None };
                // 이미 고른 것의 핸들을 먼저 본다. 핸들이 도형 위에 겹쳐
                // 있으므로 순서를 바꾸면 핸들을 영영 못 잡는다.
                if let Some(sel) = t.view.selected {
                    if let Some(shape) = t.doc.shapes().get(sel) {
                        if let Some(h) = t.canvas.handle_at(shape, &t.view, x, y, origin) {
                            t.doc.begin_interactive();
                            self.resizing = Some((sel, h));
                            return Request::None;
                        }
                    }
                }
                let tol = 6.0 / t.view.zoom;
                match t.doc.hit_test(p, tol) {
                    Some(i) => {
                        t.view.selected = Some(i);
                        t.doc.begin_interactive();
                        self.moving = Some((i, p));
                    }
                    None => t.view.selected = None,
                }
                self.redraw(ui);
            }
            Tool::Text => {
                let shape = self.new_shape(ShapeKind::Text, p);
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.add_shape(shape);
                    let i = t.doc.shapes().len() - 1;
                    t.view.selected = Some(i);
                    self.editing_text = Some(i);
                }
                self.status = "글자를 입력하세요 (Enter 확정 · Esc 취소)".into();
                self.redraw(ui);
            }
            Tool::Number => {
                let mut shape = self.new_shape(ShapeKind::Number, p);
                shape.number = self.next_number;
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.add_shape(shape);
                }
                self.next_number += 1;
                self.redraw(ui);
            }
            tool => {
                if let Some(kind) = tool.kind() {
                    let mut shape = self.new_shape(kind, p);
                    if kind.is_stroke() {
                        shape.points.push(p);
                    }
                    self.drafting = Some(shape);
                    self.draft_anchor = Some(p);
                }
            }
        }
        Request::None
    }

    fn on_button_release(&mut self, ui: &mut Ui, button: MouseButton, x: f32, y: f32) -> Request {
        // 창을 끌거나 늘이던 것을 놓는다. 잡아 둔 포인터를 여기서 돌려주지
        // 않으면 다른 창이 영영 마우스를 못 받는다.
        //
        // **왼쪽 버튼만 본다.** 아무 버튼이나 받으면, 제목 표시줄을 왼쪽으로
        // 끄는 중에 오른쪽 버튼을 눌렀다 떼는 것만으로 끌기가 끝나고 grab 이
        // 풀린다 — 왼쪽은 여전히 쥐고 있는데 창이 따라오지 않는다.
        // 히스토리 창도 같은 규칙이다.
        if button == MouseButton::Left {
            let was_resize = self.win_resize.take().is_some();
            let was_drag = self.drag.take().is_some();
            if was_resize || was_drag {
                ui.release_input();
                return Request::None;
            }
        }
        if self.sb_drag.take().is_some() {
            self.redraw(ui);
            return Request::None;
        }
        if button == MouseButton::Middle {
            self.panning = None;
            return Request::None;
        }
        if button != MouseButton::Left {
            return Request::None;
        }

        // 텍스트 추출 패널 클릭·선택 확정
        if self.ocr_panel.as_ref().is_some_and(OcrPanel::is_dragging) {
            let action = self
                .ocr_panel
                .as_mut()
                .map(|p| p.on_mouse_up(x, y))
                .unwrap_or(PanelAction::None);
            match action {
                PanelAction::CopyText(text) => {
                    if let Some(p) = &mut self.ocr_panel {
                        p.set_notice("클립보드에 복사했습니다");
                    }
                    self.status = "추출한 텍스트를 클립보드에 복사했습니다".into();
                    self.redraw(ui);
                    return Request::CopyText(text);
                }
                PanelAction::Close => {
                    self.close_ocr_panel();
                    self.redraw(ui);
                    return Request::None;
                }
                PanelAction::None => {
                    self.redraw(ui);
                    return Request::None;
                }
            }
        }

        // 툴바 클릭 확정
        if let Some(pressed) = self.pressed.take() {
            let up = self.hit(x, y);
            if up == Some(pressed) || pressed == Item::Smoothing {
                let r = self.activate(ui, pressed);
                self.redraw(ui);
                return r;
            }
            self.redraw(ui);
        }

        // 캔버스에서 끌던 것 확정
        self.draft_anchor = None;
        if let Some(mut shape) = self.drafting.take() {
            let keep = match shape.kind {
                k if k.is_stroke() => shape.points.len() >= 2,
                _ => (shape.p1.x - shape.p0.x).abs() >= 3.0 || (shape.p1.y - shape.p0.y).abs() >= 3.0,
            };
            if keep {
                if shape.kind.is_stroke() {
                    shape.smoothing = self.smoothing;
                }
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.add_shape(shape);
                    t.view.selected = Some(t.doc.shapes().len() - 1);
                }
            }
            self.redraw(ui);
        }

        if self.moving.take().is_some() || self.resizing.take().is_some() {
            if let Some(t) = self.tabs.get_mut(self.active) {
                t.doc.end_interactive();
            }
            self.redraw(ui);
        }

        if let Some((a, b)) = self.cropping.take() {
            let r = Rect::from_points(a.x as i32, a.y as i32, b.x as i32, b.y as i32);
            if r.width() >= 4 && r.height() >= 4 {
                let (cw, ch) = self.canvas_size();
                if let Some(t) = self.tabs.get_mut(self.active) {
                    let bounds = Rect::from_xywh(0, 0, t.canvas.image_size().0 as i32, t.canvas.image_size().1 as i32);
                    t.doc.set_crop(r.intersect(&bounds));
                    t.canvas.fit(&t.doc, &mut t.view, cw, ch, false);
                }
                self.tool = Tool::Select;
                self.status = "잘랐습니다 (Ctrl+Z로 되돌립니다)".into();
            }
            self.redraw(ui);
        }

        if let Some((a, b)) = self.ocr_selecting.take() {
            let r = Rect::from_points(a.x as i32, a.y as i32, b.x as i32, b.y as i32);
            let extracted = self.tab().and_then(|t| {
                let vis = t.canvas.effective_crop(&t.doc);
                let clipped = r.intersect(&vis);
                if clipped.width() < 4 || clipped.height() < 4 {
                    return None;
                }
                let img = t.canvas.crop_source(clipped);
                img.is_valid().then_some((clipped, img))
            });
            if let Some((region, image)) = extracted {
                self.ocr_seq += 1;
                let id = self.ocr_seq;
                let active = self.active;
                match &mut self.ocr_panel {
                    Some(p) => p.set_loading(id, active, region),
                    None => self.ocr_panel = Some(OcrPanel::loading(id, active, region)),
                }
                self.clamp_pan();
                self.status = "텍스트를 추출하는 중…".into();
                self.redraw(ui);
                return Request::ExtractText { id, image };
            }
            self.redraw(ui);
        }
        Request::None
    }

    fn canvas_point(&self, x: f32, y: f32) -> Point {
        let area = self.canvas_area();
        match self.tab() {
            Some(t) => t.canvas.view_to_image(&t.view, x, y - area.top as f32),
            None => Point::new(0.0, 0.0),
        }
    }

    fn new_shape(&self, kind: ShapeKind, at: Point) -> Shape {
        let (r, g, b) = qc_core::render::color::to_rgb8(self.color);
        let a = qc_core::render::color::alpha8(self.color);
        Shape {
            kind,
            p0: at,
            p1: at,
            color: [r, g, b, a],
            filled: self.tool.filled(),
            thickness: self.thickness,
            // 글자와 모자이크 블록도 굵기를 따라간다. 굵게 그리는 사람은
            // 글자도 크게 쓰고 블록도 굵게 쓰려는 것이 보통이다.
            font_size: 14.0 + self.thickness * 1.6,
            smoothing: self.smoothing,
            block: (6.0 + self.thickness * 1.2).round() as u32,
            ..Default::default()
        }
    }

    fn cancel_drafting(&mut self) {
        self.drafting = None;
        self.draft_anchor = None;
        self.cropping = None;
        self.ocr_selecting = None;
        if self.moving.take().is_some() || self.resizing.take().is_some() {
            if let Some(t) = self.tabs.get_mut(self.active) {
                t.doc.end_interactive();
                t.doc.undo();
            }
        }
    }

    fn drag_smoothing(&mut self, x: f32) {
        let Some(h) = self.hots.iter().find(|h| h.item == Item::Smoothing) else { return };
        let t = ((x - h.rect.left() - 7.0) / (h.rect.width() - 14.0)).clamp(0.0, 1.0);
        self.smoothing = t;
        // 자유선을 고른 채로 슬라이더를 끌면 **그 선에만** 적용한다.
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if let Some(i) = tab.view.selected {
                if let Some(mut s) = tab.doc.shapes().get(i).cloned() {
                    if s.kind.is_stroke() {
                        tab.doc.begin_interactive();
                        s.smoothing = t;
                        tab.doc.update_interactive(i, s);
                    }
                }
            }
        }
        self.status = format!("자유선 다듬기 {}", (t * 100.0).round() as i32);
    }

    fn update_zoom_status(&mut self) {
        let Some(t) = self.tab() else { return };
        let zoom = format!("{}%", (t.view.zoom * 100.0).round() as i32);
        // 가려진 데가 있으면 보는 길을 같이 적는다. 스크롤바가 있어도
        // 덧쇠를 짚는 쪽이 빠르고, 무엇보다 **있는 줄 알아야** 쓴다.
        let hidden = match self.scroll_metrics() {
            Some(((_, cw, vw), (_, ch, vh))) => cw > vw + 0.5 || ch > vh + 0.5,
            None => false,
        };
        self.status = if hidden {
            format!("{zoom}  ·  Ctrl+휠 상하 · Shift+휠 좌우 · 가운데 끌기")
        } else {
            zoom
        };
    }
}

// ---------------------------------------------------------------------------
// 확대했을 때 가려지는 쪽 보기 — 스크롤
// ---------------------------------------------------------------------------
//
// 휠은 확대/축소라서, 확대하고 나면 바깥으로 밀려난 부분을 볼 길이
// 가운데 버튼 끌기뿐이었다. 그것만으로는 **밀려난 게 있다는 사실조차**
// 보이지 않는다. 그래서 셋을 둔다.
//
//   · 스크롤바   — 지금 어디를 보고 있는지가 눈에 보인다. 끌 수도 있다.
//   · Shift+휠   — 좌우. (Ctrl+휠은 전부터 상하)
//   · 가두기     — 그림을 창 밖으로 완전히 내보낼 수 없다.
//
// 가두기가 없으면 스크롤바가 거짓말을 한다. 그림을 화면 밖까지 끌어낼 수
// 있으면 "스크롤할 수 있는 전체"가 끌어낸 만큼 계속 늘어나기 때문이다.

/// 슬라이더 손잡이. **둥근 점**이다.
///
/// 네모 막대였던 것을 둥글게 바꿨다. 셋이 나란히 붙어 있는 툴바에서 각진
/// 막대 셋은 눈금이나 구분선처럼 보여서, 집어서 끄는 것이라는 느낌이
/// 약했다.
///
/// **가로 반폭(`slider_knob()`)은 건드리지 않는다** — `drag_thickness` 등이
/// 누른 자리를 값으로 되돌릴 때 같은 숫자를 쓰고 있어서, 폭을 바꾸면 그리는
/// 자리와 집는 자리가 홈 양 끝에서 어긋난다. 지름이 곧 그 폭이다.
fn knob_dot(pm: &mut tiny_skia::Pixmap, cx: f32, cy: f32, half_w: f32, color: tiny_skia::Color) {
    let r = w::rect(cx - half_w, cy - half_w, half_w * 2.0, half_w * 2.0);
    w::fill_ellipse(pm, r, color);
    // 툴바 바탕색으로 한 줄 둘러, 손잡이가 홈에 눌어붙어 보이지 않게 한다.
    // 투명도 슬라이더처럼 홈에 체커보드가 깔린 자리에서 특히 그렇다.
    w::stroke_ellipse(pm, r, theme::toolbar_back(), 1.5);
}

/// 한 축의 자리를 가둔다. `pos` 는 보이는 자리 기준 내용의 시작점이다.
///
/// 내용이 더 크면 가장자리에 빈틈이 생기지 않는 범위로, 작으면 가운데로.
/// 작을 때 가운데로 돌려놓는 것은 축소하다 보면 그림이 구석에 처박히기
/// 때문이다 — 들어가고도 남는데 구석에 있을 이유가 없다.
fn clamp_axis(pos: f32, len: f32, view: f32) -> f32 {
    if len <= view {
        (view - len) / 2.0
    } else {
        pos.clamp(view - len, 0.0)
    }
}

/// 트랙 안에서 손잡이가 차지하는 (시작, 길이).
fn thumb_span(track: f32, content: f32, view: f32, pos: f32) -> (f32, f32) {
    let len = (track * (view / content).clamp(0.0, 1.0)).max(sb_min_thumb()).min(track);
    let scrollable = (content - view).max(1.0);
    let t = ((-pos) / scrollable).clamp(0.0, 1.0);
    ((track - len) * t, len)
}

impl EditorWindow {
    /// 가로·세로 각각 (내용 시작, 내용 길이, 보이는 길이). 캔버스 기준이다.
    fn scroll_metrics(&self) -> Option<((f32, f32, f32), (f32, f32, f32))> {
        let area = self.canvas_area();
        let t = self.tab()?;
        let crop = t.canvas.effective_crop(&t.doc);
        let (cx, cy) =
            t.canvas.image_to_view(&t.view, Point::new(crop.left as f32, crop.top as f32));
        Some((
            (cx, crop.width() as f32 * t.view.zoom, area.width() as f32),
            (cy, crop.height() as f32 * t.view.zoom, area.height() as f32),
        ))
    }

    /// 그림이 창 밖으로 달아나지 못하게 가둔다. 줌·이동 뒤에 부른다.
    fn clamp_pan(&mut self) {
        let area = self.canvas_area();
        let (vw, vh) = (area.width() as f32, area.height() as f32);
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let crop = t.canvas.effective_crop(&t.doc);
        // pan 은 그림 원점 기준이고 crop 은 그보다 안쪽일 수 있다. 잘라낸
        // 만큼을 빼고 더해 주지 않으면 자른 그림이 엉뚱하게 가둬진다.
        let (ox, oy) = (crop.left as f32 * t.view.zoom, crop.top as f32 * t.view.zoom);
        let (cw, ch) = (crop.width() as f32 * t.view.zoom, crop.height() as f32 * t.view.zoom);
        t.view.pan_x = clamp_axis(t.view.pan_x + ox, cw, vw) - ox;
        t.view.pan_y = clamp_axis(t.view.pan_y + oy, ch, vh) - oy;
    }

    /// 스크롤바 두 개의 자리. 필요 없는 쪽은 `None` — 다 보이는데 띠를
    /// 그려 둘 이유가 없다.
    fn scrollbar_rects(&self) -> (Option<SkRect>, Option<SkRect>) {
        let Some(((_, cw, vw), (_, ch, vh))) = self.scroll_metrics() else {
            return (None, None);
        };
        let area = self.canvas_area();
        let (l, t) = (area.left as f32, area.top as f32);
        // 서로 겹치지 않게 모서리를 비워 둔다.
        let (need_h, need_v) = (cw > vw + 0.5, ch > vh + 0.5);
        let corner_h = if need_v { sb_thick() + sb_pad() } else { 0.0 };
        let corner_v = if need_h { sb_thick() + sb_pad() } else { 0.0 };
        let hz = need_h.then(|| {
            w::rect(
                l + sb_pad(),
                t + vh - sb_thick() - sb_pad(),
                (vw - sb_pad() * 2.0 - corner_h).max(1.0),
                sb_thick(),
            )
        });
        let vt = need_v.then(|| {
            w::rect(
                l + vw - sb_thick() - sb_pad(),
                t + sb_pad(),
                sb_thick(),
                (vh - sb_pad() * 2.0 - corner_v).max(1.0),
            )
        });
        (hz, vt)
    }

    fn draw_scrollbars(&self, pm: &mut tiny_skia::Pixmap) {
        let Some(((cx, cw, vw), (cy, ch, vh))) = self.scroll_metrics() else { return };
        let (hz, vt) = self.scrollbar_rects();
        let track = theme::with_alpha(theme::bg_sunken(), 0.55);
        // 알약 모양이던 것을 네모로 바꿨다. 손잡이 끝만 둥글면 홈의 끝과
        // 맞물리는 자리가 어긋나 보이고, 각진 창 안에서 혼자 둥글다.
        if let Some(r) = hz {
            w::fill_rect(pm, r, track);
            let (off, len) = thumb_span(r.width(), cw, vw, cx);
            w::fill_rect(pm, w::rect(r.left() + off, r.top(), len, r.height()), theme::border_strong());
        }
        if let Some(r) = vt {
            w::fill_rect(pm, r, track);
            let (off, len) = thumb_span(r.height(), ch, vh, cy);
            w::fill_rect(pm, w::rect(r.left(), r.top() + off, r.width(), len), theme::border_strong());
        }
    }

    /// 스크롤바를 눌렀나. 손잡이면 잡은 자리를, 트랙이면 그 자리로 옮기고
    /// 손잡이 가운데를 잡은 것으로 친다.
    fn press_scrollbar(&mut self, x: f32, y: f32) -> bool {
        let Some(((cx, cw, vw), (cy, ch, vh))) = self.scroll_metrics() else { return false };
        let (hz, vt) = self.scrollbar_rects();
        for (horizontal, r, content, view, pos) in [
            (true, hz, cw, vw, cx),
            (false, vt, ch, vh, cy),
        ] {
            let Some(r) = r else { continue };
            // 과녁만 안쪽으로 넓혀 본다. 자리 계산은 그려진 띠 기준 그대로다.
            let grow = (sb_grab() - sb_thick()).max(0.0);
            let target = if horizontal {
                w::rect(r.left(), r.top() - grow, r.width(), r.height() + grow)
            } else {
                w::rect(r.left() - grow, r.top(), r.width() + grow, r.height())
            };
            if !w::hit(target, x, y) {
                continue;
            }
            let (track_start, track_len, click) = if horizontal {
                (r.left(), r.width(), x)
            } else {
                (r.top(), r.height(), y)
            };
            let (off, len) = thumb_span(track_len, content, view, pos);
            let local = click - track_start;
            let grab = if local >= off && local < off + len {
                local - off // 손잡이를 잡았다 — 잡은 자리를 지킨다
            } else {
                len / 2.0 // 트랙을 눌렀다 — 손잡이를 그리로 가져온다
            };
            self.sb_drag = Some((horizontal, grab));
            self.drag_scrollbar(x, y);
            return true;
        }
        false
    }

    /// 손잡이를 끄는 중. 손잡이 위치를 거꾸로 풀어 pan 으로 돌린다.
    fn drag_scrollbar(&mut self, x: f32, y: f32) {
        let Some((horizontal, grab)) = self.sb_drag else { return };
        let Some(((_, cw, vw), (_, ch, vh))) = self.scroll_metrics() else { return };
        let (hz, vt) = self.scrollbar_rects();
        let (r, content, view) = if horizontal { (hz, cw, vw) } else { (vt, ch, vh) };
        let Some(r) = r else { return };
        let (track_start, track_len, at) =
            if horizontal { (r.left(), r.width(), x) } else { (r.top(), r.height(), y) };
        // 손잡이 길이는 지금 자리와 무관하다 — 0.0 은 자리 표시다.
        let (_, len) = thumb_span(track_len, content, view, 0.0);
        let room = (track_len - len).max(1.0);
        let t = ((at - grab - track_start) / room).clamp(0.0, 1.0);
        let pos = -t * (content - view).max(0.0);

        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let crop = tab.canvas.effective_crop(&tab.doc);
        if horizontal {
            tab.view.pan_x = pos - crop.left as f32 * tab.view.zoom;
        } else {
            tab.view.pan_y = pos - crop.top as f32 * tab.view.zoom;
        }
        self.clamp_pan();
    }
}

// ---------------------------------------------------------------------------
// 키보드
// ---------------------------------------------------------------------------

impl EditorWindow {
    fn on_key(
        &mut self,
        ui: &mut Ui,
        key: Key,
        mods: qc_ui::Modifiers,
        text: Option<char>,
    ) -> Request {
        let ctrl = mods.ctrl;
        let shift = mods.shift;
        // 글쇠를 하나로 묶어 본다. 대소문자는 Shift로 갈리니 소문자로 맞춘다.
        let ch = match key {
            Key::Char(c) => Some(c.to_ascii_lowercase()),
            _ => None,
        };

        // 글자 입력 중에는 거의 모든 키를 가로챈다.
        if let Some(i) = self.editing_text {
            match key {
                Key::Escape => {
                    // 비어 있으면 통째로 버린다. 빈 텍스트가 남으면 나중에
                    // 왜 거기에 보이지 않는 도형이 있는지 알 수 없다.
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        if t.doc.shapes().get(i).map(|s| s.text.is_empty()).unwrap_or(false) {
                            t.doc.remove_shape(i);
                            t.view.selected = None;
                        }
                    }
                    self.editing_text = None;
                    self.status = "입력을 취소했습니다".into();
                }
                Key::Enter => self.commit_text(),
                Key::Backspace => {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        if let Some(mut s) = t.doc.shapes().get(i).cloned() {
                            s.text.pop();
                            t.doc.update_interactive(i, s);
                        }
                    }
                }
                _ if !ctrl => {
                    if let Some(c) = text {
                        if !c.is_control() {
                            if let Some(t) = self.tabs.get_mut(self.active) {
                                if let Some(mut s) = t.doc.shapes().get(i).cloned() {
                                    s.text.push(c);
                                    t.doc.update_interactive(i, s);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            self.redraw(ui);
            return Request::None;
        }

        if ctrl {
            let r = match (key, ch) {
                (_, Some('z')) => { self.undo(); Request::None }
                (_, Some('y')) => { self.redo(); Request::None }
                (_, Some('a')) if self.ocr_panel.as_ref().is_some_and(|p| p.focused) => {
                    if let Some(p) = &mut self.ocr_panel {
                        p.select_all();
                    }
                    Request::None
                }
                (_, Some('c')) => {
                    // 텍스트 추출 패널이 활성화되어 있거나 일부 텍스트를 골라 둔
                    // 상태에서는 이미지 대신 추출한 텍스트를 복사한다.
                    let ocr_text = self
                        .ocr_panel
                        .as_ref()
                        .filter(|p| p.focused || p.has_selection())
                        .and_then(|p| p.text_to_copy());
                    if let Some(text) = ocr_text {
                        if let Some(p) = &mut self.ocr_panel {
                            p.set_notice("클립보드에 복사했습니다");
                        }
                        self.status = "추출한 텍스트를 클립보드에 복사했습니다".into();
                        Request::CopyText(text)
                    } else {
                        self.request_copy()
                    }
                }
                (_, Some('s')) if shift => self.request_save_as(),
                (_, Some('s')) => self.request_save(),
                (_, Some('w')) => self.close_tab(ui, self.active),
                (_, Some('0')) => { self.zoom_reset(); Request::None }
                (_, Some('-')) => { self.zoom_step(1.0 / 1.2); Request::None }
                (_, Some('+')) | (_, Some('=')) => { self.zoom_step(1.2); Request::None }
                (Key::Tab, _) => {
                    self.cycle_tab(if shift { -1 } else { 1 });
                    Request::None
                }
                _ => Request::None,
            };
            self.redraw(ui);
            return r;
        }

        match key {
            Key::Escape => {
                // 텍스트 추출 드래그 → 패널 → 추출 도구 → 고른 도형 → 탭 닫기 순으로 푼다.
                if self.ocr_selecting.is_some() {
                    self.cancel_drafting();
                } else if self.ocr_panel.is_some() {
                    self.close_ocr_panel();
                } else if self.tool == Tool::Ocr {
                    self.set_tool(Tool::Select);
                } else {
                    let had = self.tab().and_then(|t| t.view.selected).is_some() || self.drafting.is_some();
                    self.cancel_drafting();
                    if had {
                        if let Some(t) = self.tabs.get_mut(self.active) {
                            t.view.selected = None;
                        }
                    } else {
                        return self.close_tab(ui, self.active);
                    }
                }
            }
            Key::Up if self.ocr_panel.as_ref().is_some_and(|p| p.focused) => {
                if let Some(p) = &mut self.ocr_panel {
                    p.scroll_by(-theme::px(36.0));
                }
            }
            Key::Down if self.ocr_panel.as_ref().is_some_and(|p| p.focused) => {
                if let Some(p) = &mut self.ocr_panel {
                    p.scroll_by(theme::px(36.0));
                }
            }
            Key::PageUp if self.ocr_panel.as_ref().is_some_and(|p| p.focused) => {
                if let Some(p) = &mut self.ocr_panel {
                    p.scroll_by(-theme::px(180.0));
                }
            }
            Key::PageDown if self.ocr_panel.as_ref().is_some_and(|p| p.focused) => {
                if let Some(p) = &mut self.ocr_panel {
                    p.scroll_by(theme::px(180.0));
                }
            }
            Key::Delete | Key::Backspace => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if let Some(i) = t.view.selected.take() {
                        t.doc.remove_shape(i);
                        self.status = "주석을 지웠습니다".into();
                    }
                }
            }
            _ => match ch {
                // 도구
                Some('v') => self.set_tool(Tool::Select),
                // 같은 키를 다시 누르면 테두리 ⇄ 채우기로 넘어간다. 키를 더
                // 쓰지 않고도 네 가지에 다 닿는다.
                Some('r') => self.toggle_tool(Tool::Rectangle),
                Some('e') => self.toggle_tool(Tool::Ellipse),
                Some('l') => self.set_tool(Tool::Line),
                Some('a') => self.set_tool(Tool::Arrow),
                Some('p') => self.set_tool(Tool::Pen),
                Some('h') => self.set_tool(Tool::Highlighter),
                Some('t') => self.set_tool(Tool::Text),
                Some('n') => self.set_tool(Tool::Number),
                Some('m') => self.set_tool(Tool::Mosaic),
                Some('b') => self.set_tool(Tool::Blur),
                Some('c') => self.set_tool(Tool::Crop),
                Some('o') => self.set_tool(Tool::Ocr),
                // 색 — 숫자 키로 견본 칸을 고른다.
                Some(d @ '1'..='8') => {
                    let i = (d as u8 - b'1') as usize;
                    if let Some(c) = self.palette.get(i).copied() {
                        let keep = qc_core::render::color::alpha8(self.color);
                        self.set_color(qc_core::render::color::with_alpha8(c, keep), false);
                    }
                }
                // 굵기 — 한 칸씩(Shift와 함께면 다섯씩) 연속으로 바꾼다.
                // 전에는 미리 정해 둔 다섯 값 사이만 오갔다.
                Some('[') => {
                    let step = if shift { 5.0 } else { 1.0 };
                    self.set_thickness(self.thickness - step);
                }
                Some(']') => {
                    let step = if shift { 5.0 } else { 1.0 };
                    self.set_thickness(self.thickness + step);
                }
                _ => {}
            },
        }
        self.redraw(ui);
        Request::None
    }


    /// 그 도구를 고르되, 이미 그 도구(또는 짝)를 쥐고 있으면 짝으로 넘긴다.
    fn toggle_tool(&mut self, tool: Tool) {
        let next = match tool.fill_counterpart() {
            Some(other) if self.tool == tool => other,
            Some(_) if self.tool == tool.fill_counterpart().unwrap() => tool,
            _ => tool,
        };
        self.set_tool(next);
    }

    fn set_tool(&mut self, tool: Tool) {
        if self.tool != tool {
            self.prefs_dirty = true;
        }
        self.tool = tool;
        // 덧쇠를 쓸 수 있는 도구면 같이 알려 준다. 가운데 안내 상자를
        // 걷어낸 뒤로 이것 말고는 알려 줄 자리가 없다.
        self.status = match tool.modifier_hint() {
            Some(h) => format!("{} ({})  ·  {h}", tool.label(), tool.accel()),
            None => format!("{} ({})", tool.label(), tool.accel()),
        };
    }

    /// 색·굵기를 바꿨을 때 고른 도형에도 반영한다. 안 하면 "색을 바꿨는데
    /// 아무 일도 안 일어난다"가 된다.
    fn apply_style_to_selection(&mut self) {
        let (r, g, b) = qc_core::render::color::to_rgb8(self.color);
        let a = qc_core::render::color::alpha8(self.color);
        let thickness = self.thickness;
        if let Some(t) = self.tabs.get_mut(self.active) {
            if let Some(i) = t.view.selected {
                if let Some(mut s) = t.doc.shapes().get(i).cloned() {
                    s.color = [r, g, b, a];
                    s.thickness = thickness;
                    s.font_size = 14.0 + thickness * 1.6;
                    s.block = (6.0 + thickness * 1.2).round() as u32;
                    t.doc.replace_shape(i, s);
                }
            }
        }
    }

    /// 굵기를 바꾼다. 범위를 벗어나지 않게 자르고 고른 도형에도 반영한다.
    fn set_thickness(&mut self, value: f32) {
        use qc_core::app::settings::{MAX_THICKNESS, MIN_THICKNESS};
        let v = value.clamp(MIN_THICKNESS, MAX_THICKNESS);
        if (v - self.thickness).abs() < 0.01 {
            return;
        }
        self.thickness = v;
        self.prefs_dirty = true;
        self.status = format!("굵기 {:.0}px", v);
        self.apply_style_to_selection();
    }

    /// 색을 바꾼다. 선택기에서 고른 색은 최근 목록 앞에 둔다.
    fn set_color(&mut self, c: tiny_skia::Color, remember: bool) {
        use qc_core::app::settings::RECENT_COLORS;
        use qc_core::render::color;
        // `same` 은 투명도까지 본다.
        if !qc_core::render::color::same(self.color, c) {
            // 「지금 쥔 색」이 바뀌었다. 최근 목록에 넣을지(`remember`)와는
            // 별개로 기억해야 한다 — 견본 칸을 눌러 고른 색도 다음에 열 때
            // 그대로여야 한다.
            self.prefs_dirty = true;
        }
        self.color = c;
        if remember {
            self.recent_colors.retain(|o| !color::same(*o, c));
            self.recent_colors.insert(0, c);
            self.recent_colors.truncate(RECENT_COLORS);
            self.prefs_dirty = true;
        }
        self.status = format!("색 {}", color::to_hex(c));
        self.apply_style_to_selection();
    }

    /// 색 선택기를 띄운다. `slot`이 있으면 그 견본 칸을 고쳐 쓴다.
    fn open_color_picker(&mut self, ui: &mut Ui, slot: Option<usize>, at: (i32, i32)) {
        let initial = match slot {
            Some(i) => self.palette.get(i).copied().unwrap_or(self.color),
            None => self.color,
        };
        let picked = crate::colorpicker::run(ui, &self.fonts, initial, &self.recent_colors, at);
        let Some(c) = picked else { return };

        if let Some(i) = slot {
            if let Some(p) = self.palette.get_mut(i) {
                *p = c;
            }
            self.prefs_dirty = true;
        }
        self.set_color(c, true);
        // 선택기가 포인터·키보드를 잡았다 놓았다. 포커스를 되찾는다.
        ui.raise(self.window);
    }

    /// 바뀐 값을 캡처 쪽에 돌려보낼 꾸러미로 묶는다. 바뀐 것이 없으면 `None`.
    fn take_prefs(&mut self) -> Option<qc_core::app::settings::EditorPrefs> {
        if !self.prefs_dirty {
            return None;
        }
        self.prefs_dirty = false;
        use qc_core::render::color;
        Some(qc_core::app::settings::EditorPrefs {
            stroke_smoothing: Some((self.smoothing * 100.0).round() as i32),
            stroke_thickness: Some(self.thickness),
            palette: Some(self.palette.iter().map(|c| color::to_hex(*c)).collect()),
            recent_colors: Some(self.recent_colors.iter().map(|c| color::to_hex(*c)).collect()),
            last_tool: Some(self.tool.key().to_string()),
            last_color: Some(color::to_hex(self.color)),
        })
    }

    fn commit_text(&mut self) {
        let Some(i) = self.editing_text.take() else { return };
        if let Some(t) = self.tabs.get_mut(self.active) {
            if t.doc.shapes().get(i).map(|s| s.text.is_empty()).unwrap_or(false) {
                t.doc.remove_shape(i);
                t.view.selected = None;
            }
        }
        self.status.clear();
    }

    fn undo(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            if t.doc.undo() {
                t.view.selected = None;
                t.canvas.sync(&t.doc);
                self.status = "되돌렸습니다".into();
                return;
            }
        }
        self.status = "되돌릴 것이 없습니다".into();
    }

    fn redo(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            if t.doc.redo() {
                t.view.selected = None;
                t.canvas.sync(&t.doc);
                self.status = "다시 했습니다".into();
                return;
            }
        }
        self.status = "다시 할 것이 없습니다".into();
    }

    fn zoom_reset(&mut self) {
        let (cw, ch) = self.canvas_size();
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.view.zoom = 1.0;
            t.canvas.center(&t.doc, &mut t.view, cw, ch);
        }
        self.update_zoom_status();
    }

    fn zoom_step(&mut self, factor: f32) {
        let (cw, ch) = self.canvas_size();
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.canvas.zoom_at(&mut t.view, factor, cw / 2.0, ch / 2.0);
            t.view.zoom = t.view.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        }
        self.clamp_pan();
        self.update_zoom_status();
    }

    fn cycle_tab(&mut self, delta: i32) {
        if self.tabs.len() < 2 {
            return;
        }
        let n = self.tabs.len() as i32;
        self.active = ((self.active as i32 + delta).rem_euclid(n)) as usize;
        self.next_number = self.tabs[self.active].doc.next_number();
    }

    fn rotate(&mut self, delta: i32) {
        let (cw, ch) = self.canvas_size();
        if let Some(t) = self.tabs.get_mut(self.active) {
            rotate_document(&mut t.doc, delta);
            t.canvas.sync(&t.doc);
            t.view.selected = None;
            t.canvas.fit(&t.doc, &mut t.view, cw, ch, false);
        }
        if let Some(p) = &mut self.ocr_panel {
            if p.source_region.is_some_and(|(tab, _)| tab == self.active) {
                p.source_region = None;
            }
        }
        self.status = format!("{}° 돌렸습니다", if delta > 0 { "시계 90" } else { "반시계 90" });
    }

    // --- 호스트에 넘기는 요청 ---

    fn export_active(&self) -> Option<CpuImage> {
        let t = self.tab()?;
        t.canvas.export(&t.doc, &self.fonts)
    }

    fn request_copy(&mut self) -> Request {
        match self.export_active() {
            Some(img) => {
                self.status = "클립보드에 넣었습니다".into();
                Request::Copy(img)
            }
            None => Request::None,
        }
    }

    fn request_save(&mut self) -> Request {
        match self.export_active() {
            Some(img) => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.mark_clean();
                }
                Request::Save(img)
            }
            None => Request::None,
        }
    }

    fn request_save_as(&mut self) -> Request {
        match self.export_active() {
            Some(img) => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.mark_clean();
                }
                Request::SaveAs(img)
            }
            None => Request::None,
        }
    }

    /// 탭을 닫는다. 편집 중이면 묻는다.
    ///
    /// 마지막 탭을 닫으면 창을 숨기고 `Idle`을 돌려준다 — 호스트는 그때
    /// 프로세스를 접는다. 빈 창을 띄워 둔 채로 자원을 들고 있을 이유가 없다.
    pub fn close_tab(&mut self, ui: &mut Ui, index: usize) -> Request {
        if index >= self.tabs.len() {
            return Request::None;
        }
        if self.tabs[index].doc.dirty() {
            let text = format!(
                "'{}' 탭에 저장하지 않은 편집이 있습니다.\n그대로 닫을까요?",
                self.tabs[index].title
            );
            if !self.ask(ui, "저장하지 않은 편집", &text, "닫기") {
                return Request::None;
            }
        }
        self.tabs.remove(index);
        self.adjust_ocr_region_after_remove(index);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        if self.tabs.is_empty() {
            qc_info!("마지막 탭을 닫았습니다");
            ui.hide(self.window);
            self.closed = true;
            return Request::Idle;
        }
        self.next_number = self.tabs[self.active].doc.next_number();
        self.redraw(ui);
        Request::None
    }

    /// 되돌릴 수 없는 일을 하기 전에 묻는다. 「예」면 `true`.
    ///
    /// OS 대화상자가 아니라 **우리가 그리는 창**이다(`qc_ui::modal`). 편집
    /// 창은 장식을 떼고 테두리까지 직접 그리는데 확인 창만 Win32 회색
    /// 상자로 뜨면, 그 자리에서 프로그램이 둘로 쪼개져 보인다.
    fn ask(&mut self, ui: &mut Ui, title: &str, text: &str, yes: &str) -> bool {
        let fonts = self.fonts.clone();
        qc_ui::modal::confirm(ui, &fonts, Some(self.window), title, text, yes, "취소")
    }

    /// 편집 창을 통째로 닫는다.
    ///
    /// 툴바 맨 오른쪽 단추가 이것이다. 탭마다 닫기 단추가 따로 있으므로
    /// (`Item::TabClose`) 여기까지 탭 하나만 닫으면 창을 닫을 길이 없다.
    ///
    /// 저장하지 않은 탭은 **한 번만 묻는다.** 탭마다 물으면 다섯 개를
    /// 닫을 때 다섯 번 눌러야 한다.
    pub fn close_window(&mut self, ui: &mut Ui) -> Request {
        let dirty = self.tabs.iter().filter(|t| t.doc.dirty()).count();
        if dirty > 0 {
            let msg = if dirty == 1 {
                "저장하지 않은 편집이 있습니다.\n그대로 닫을까요?".to_string()
            } else {
                format!("저장하지 않은 탭이 {dirty}개 있습니다.\n그대로 닫을까요?")
            };
            if !self.ask(ui, "저장하지 않은 편집", &msg, "닫기") {
                return Request::None;
            }
        }
        qc_info!("편집 창을 닫습니다 (탭 {}개)", self.tabs.len());
        self.tabs.clear();
        self.active = 0;
        ui.hide(self.window);
        self.closed = true;
        Request::Idle
    }

    fn activate(&mut self, ui: &mut Ui, item: Item) -> Request {
        match item {
            // 끌기는 누르는 순간 이미 시작됐다. 여기서 할 일이 없다.
            Item::TitleBar => Request::None,
            Item::WindowClose => self.close_window(ui),
            Item::WindowMinimize => {
                ui.minimize(self.window);
                Request::None
            }
            Item::WindowMaximize => {
                self.toggle_maximize(ui);
                Request::None
            }
            Item::Tool(t) => {
                self.set_tool(t);
                Request::None
            }
            Item::NumberValue => {
                // 1~99 중에서 고른다. 목록 창을 따로 띄우지 않고 열 단위로
                // 올린다 — 매뉴얼을 쓰다 "다음은 10번부터"가 필요한 정도다.
                self.next_number = if self.next_number >= 91 { 1 } else { self.next_number + 10 };
                self.status = format!("다음 번호 {}", self.next_number);
                Request::None
            }
            Item::Smoothing => {
                self.drag_smoothing(self.hover_at.0);
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.doc.end_interactive();
                }
                self.prefs_dirty = true;
                self.prefs_request()
            }
            Item::RotateLeft => { self.rotate(-90); Request::None }
            Item::RotateRight => { self.rotate(90); Request::None }
            Item::Undo => { self.undo(); Request::None }
            Item::Redo => { self.redo(); Request::None }
            Item::Copy => self.request_copy(),
            Item::Save => self.request_save(),
            Item::SaveAs => self.request_save_as(),
            Item::Swatch(i) => {
                if let Some(c) = self.palette.get(i).copied() {
                    // 견본은 "무슨 색"만 정한다. 맞춰 둔 투명도는 그대로 둔다.
                    let keep = qc_core::render::color::alpha8(self.color);
                    self.set_color(qc_core::render::color::with_alpha8(c, keep), false);
                }
                Request::None
            }
            Item::PaletteOpen => {
                let at = self.popup_anchor(ui, Item::PaletteOpen);
                self.open_color_picker(ui, None, at);
                self.prefs_request()
            }
            // 자주 쓰는 굵기를 차례로 돈다. 슬라이더로 아무 값이나 줄 수
            // 있지만, 3px·8px 같은 흔한 값은 한 번에 닿는 편이 빠르다.
            Item::ThicknessDot => {
                const PRESETS: [f32; 7] = [1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0];
                let next = PRESETS
                    .iter()
                    .find(|v| **v > self.thickness + 0.01)
                    .copied()
                    .unwrap_or(PRESETS[0]);
                self.set_thickness(next);
                self.prefs_request()
            }
            Item::ThicknessSlider => {
                self.drag_thickness(self.hover_at.0);
                self.prefs_request()
            }
            Item::AlphaSlider => {
                self.drag_alpha(self.hover_at.0);
                Request::None
            }
            Item::Tab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                    self.next_number = self.tabs[i].doc.next_number();
                }
                Request::None
            }
            Item::TabClose(i) => self.close_tab(ui, i),
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Item> {
        self.hots
            .iter()
            .find(|h| h.enabled && w::hit(h.rect, x, y))
            .map(|h| h.item)
    }
}

/// 문서를 90도 돌린다. 배경뿐 아니라 **주석 좌표도 같이 돌린다.**
///
/// 좌표를 그대로 두고 그릴 때만 돌리면 히트테스트·핸들·마스킹이 전부 회전을
/// 알아야 한다. 한 번 돌려 두면 그 네 군데가 회전을 모르는 채로 돌아간다.
fn rotate_document(doc: &mut Document, delta: i32) {
    let (w, h) = (doc.width(), doc.height());
    // 지금까지의 회전을 반영한 "보이는 크기"가 기준이다.
    let (vw, vh) = if doc.rotation() % 180 == 0 { (w, h) } else { (h, w) };
    let cw = if delta > 0 { 1 } else { 3 }; // 반시계 = 시계 3번

    doc.rotate(delta);

    // DocState를 직접 고칠 수 없으므로 도형을 하나씩 바꿔 넣는다.
    // (rotate가 이미 Undo 스냅샷을 남겼으므로 여기서는 남기지 않는다)
    let mut shapes: Vec<Shape> = doc.shapes().to_vec();
    let mut size = (vw, vh);
    for _ in 0..cw {
        for s in &mut shapes {
            rotate_shape_90(s, size.0, size.1);
        }
        size = (size.1, size.0);
    }
    doc.begin_interactive();
    for (i, s) in shapes.into_iter().enumerate() {
        doc.update_interactive(i, s);
    }
    doc.end_interactive();
}

/// (x, y) → (h - y, x) : 시계 방향 90도.
fn rotate_shape_90(s: &mut Shape, _w: u32, h: u32) {
    let f = |p: Point| Point::new(h as f32 - p.y, p.x);
    s.p0 = f(s.p0);
    s.p1 = f(s.p1);
    for p in &mut s.points {
        *p = f(*p);
    }
}

// ---------------------------------------------------------------------------
// 그리기
//
// 배치와 히트테스트를 한 함수에서 한다. 레이아웃을 따로 두면 두 곳이
// 어긋나서 "보이는 자리와 눌리는 자리가 다른" 버그가 나는데, 그게 제일
// 찾기 어렵다. 그려 나가면서 `hots`에 같은 사각형을 등록한다.
// ---------------------------------------------------------------------------

impl EditorWindow {
    pub fn redraw(&mut self, ui: &mut Ui) {
        if self.tabs.is_empty() {
            return;
        }
        let (w, h) = ui.size(self.window);
        let (vw, vh) = (w as f32, h as f32);
        self.hots.clear();

        // 표면의 픽스맵을 잠시 꺼내 쓴다. 그려 나가는 동안 `self`를
        // 통째로 빌려야 해서, 표면 빌림과 겹치지 않게 떼어 둔다.
        let mut pm = match ui.surface(self.window) {
            Some(s) => std::mem::replace(s.pixmap(), tiny_skia::Pixmap::new(1, 1).unwrap()),
            None => return,
        };
        pm.fill(theme::bg());

        // **캔버스를 맨 먼저 그린다.**
        //
        // `Canvas::render` 는 `area` 를 **원점으로만** 쓰고 거기에 맞춰
        // 자르지는 않는다. 확대해서 위로 밀어 놓으면 그림과 주석이
        // `area.top` 위로 삐져나가는데, 전에는 캔버스를 장식보다 **나중에**
        // 그려서 그 삐져나간 부분이 툴바와 탭 줄을 통째로 덮었다.
        //
        // 자르개(Mask)를 만들어 넘기거나 임시 픽스맵에 그렸다 옮기는 길도
        // 있지만, 둘 다 다시 그릴 때마다 값을 치른다. 순서를 뒤집으면
        // 공짜다 — 최근 캡처 창도 같은 이유로 칸을 먼저 그리고 머리글을
        // 나중에 얹는다.
        //
        // **`hots` 등록 순서는 그대로다.** 이 블록은 누를 자리를 등록하지
        // 않으므로 옮겨도 `hit()` 이 고르는 차례가 바뀌지 않는다.
        let area = self.canvas_area();
        {
            let active = self.active;
            let crop_preview = self.cropping.map(|(a, b)| {
                Rect::from_points(a.x as i32, a.y as i32, b.x as i32, b.y as i32)
            });
            let ocr_preview = self.ocr_selecting.map(|(a, b)| {
                Rect::from_points(a.x as i32, a.y as i32, b.x as i32, b.y as i32)
            });
            let ocr_highlight = self
                .ocr_panel
                .as_ref()
                .and_then(|p| p.source_region)
                .filter(|(tab, _)| *tab == active)
                .map(|(_, r)| r);
            let draft = self.drafting.clone();
            if let Some(t) = self.tabs.get(active) {
                t.canvas.render(
                    &mut pm,
                    &t.doc,
                    &t.view,
                    area,
                    &self.fonts,
                    draft.as_ref(),
                    crop_preview,
                    ocr_preview,
                    ocr_highlight,
                );
            }
        }

        // 제목 표시줄이 맨 위. 탭 줄과 툴바가 그만큼 내려간다 —
        // `top_offset()` 이 같은 셈을 하고 있고, 캔버스는 그것을 본다.
        self.draw_title_bar(&mut pm, vw);
        let mut y = title_h();
        if self.tabs.len() > 1 {
            self.draw_tabbar(&mut pm, y, vw);
            y += tabbar_h();
        }
        self.draw_toolbar(&mut pm, y, vw);

        // 캔버스 위에 얹는다 — 그림에 가려지면 안 된다.
        self.draw_scrollbars(&mut pm);

        // 텍스트 추출 결과 패널(열려 있을 때만 오른쪽에 도킹)
        if let Some(panel_rect) = self.ocr_panel_area() {
            let fonts = self.fonts.clone();
            if let Some(panel) = &mut self.ocr_panel {
                panel.draw(&mut pm, &fonts, panel_rect);
            }
        }

        self.draw_status(&mut pm, vh, vw);

        // 툴팁은 마지막에 — 무엇 위에도 올라와야 한다.
        if let Some(item) = self.hover {
            if self.pressed.is_none() {
                if let Some(h) = self.hots.iter().find(|h| h.item == item) {
                    if !h.tip.is_empty() {
                        let tip = h.tip.clone();
                        w::tooltip(&mut pm, &self.fonts, h.rect.left(), h.rect.bottom() + theme::px(6.0), &tip);
                    }
                }
            }
        }

        // 창 둘레 테두리. **맨 마지막에 긋는다** — 제목 표시줄과 상태줄이
        // 가장자리까지 칠하므로 먼저 그으면 덮인다.
        //
        // OS 테두리를 뺐으니 이것이 없으면 창의 끝이 어디인지 보이지 않는다.
        // 어두운 캡처 위에 겹쳤을 때 특히 그렇다.
        w::stroke_rect(&mut pm, w::rect(0.0, 0.0, vw, vh), theme::border_strong(), 1.0);

        if let Some(s) = ui.surface(self.window) {
            *s.pixmap() = pm;
            s.present_all();
        }
    }

    /// 우리가 그리는 제목 표시줄. 아이콘 · 제목 · 닫기(×) 셋뿐이다.
    ///
    /// 최소화·최대화는 두지 않았다. 창 관리자가 관리하는 창이라 작업 표시줄
    /// 쪽에서 최소화할 수 있고, 최대화는 가장자리를 끄는 것으로 갈음한다 —
    /// 단추를 늘리면 제목이 들어갈 자리가 그만큼 줄어든다.
    /// 모니터 작업 영역에 꽉 채웠다 되돌린다.
    ///
    /// `monitor_rect_at` 이 주는 것은 **작업 영역**이라 작업 표시줄·독을
    /// 덮지 않는다. 지금 창 가운데가 있는 모니터를 기준으로 한다 — 포인터로
    /// 잡으면 단추를 누른 자리와 창이 있는 자리가 다를 때 엉뚱한 모니터로
    /// 날아간다.
    fn toggle_maximize(&mut self, ui: &mut Ui) {
        match self.restore_rect.take() {
            Some(r) => ui.move_resize(self.window, r),
            None => {
                let now = ui.window_rect(self.window);
                let cx = now.left + now.width() / 2;
                let cy = now.top + now.height() / 2;
                let full = ui.monitor_rect_at(cx, cy);
                // 이미 꽉 차 있으면 되돌릴 자리가 없어진다. 그냥 둔다.
                if full.width() <= 0 || full.height() <= 0 || full == now {
                    return;
                }
                self.restore_rect = Some(now);
                ui.move_resize(self.window, full);
            }
        }
    }

    fn draw_title_bar(&mut self, pm: &mut tiny_skia::Pixmap, vw: f32) {
        let h = title_h();
        w::fill_rect(pm, w::rect(0.0, 0.0, vw, h), theme::bg_raised());
        w::separator(pm, 0.0, vw, h - 1.0);

        // **닫기를 먼저 등록한다.** `hit()` 은 목록에서 먼저 맞는 것을 고르는데
        // 닫기 사각형은 제목 표시줄 사각형 **안에** 들어 있다. 거꾸로 두면
        // × 를 눌러도 제목 표시줄이 먼저 맞아 창이 끌리기만 하고 영영 닫히지
        // 않는다 — 설정 창에서 실제로 그렇게 한 번 내놨다.
        let bw = title_btn_w();
        let cr = w::rect(vw - bw, 0.0, bw, h);
        let mr = w::rect(vw - bw * 2.0, 0.0, bw, h);
        let nr = w::rect(vw - bw * 3.0, 0.0, bw, h);
        // 툴팁은 달지 않는다. 제목줄 바로 아래가 툴바라 말풍선이 단추들을
        // 덮고, 세 기호가 무엇인지는 설명이 필요 없다.
        self.hots.push(Hot { item: Item::WindowClose, rect: cr, tip: String::new(), enabled: true });
        self.hots.push(Hot { item: Item::WindowMaximize, rect: mr, tip: String::new(), enabled: true });
        self.hots.push(Hot { item: Item::WindowMinimize, rect: nr, tip: String::new(), enabled: true });
        self.hots.push(Hot { item: Item::TitleBar, rect: w::rect(0.0, 0.0, vw, h), tip: String::new(), enabled: true });

        // 아이콘. 두 OS 가 같은 .ico 하나를 쓴다(`qc_core::app::icon`).
        let side = theme::px(16.0);
        // 설정·히스토리 창과 같은 들여쓰기다. 셋을 나란히 띄웠을 때
        // 아이콘과 제목의 시작선이 한 줄로 맞아야 한다.
        //
        // 22(본문 여백)가 아니라 14 인 이유: 오른쪽 끝 단추는 폭이 44 라
        // 기호 **중심**이 가장자리에서 22 에 서는데, 왼쪽을 22 로 두면
        // 16px 아이콘의 **왼쪽 끝**이 거기 서서 중심이 30 이 된다. 8px 이
        // 어긋나 "살짝 오른쪽" 으로 읽힌다.
        let pad = theme::px(14.0);
        let img = qc_core::app::icon::render(side as u32);
        if let Some(src) = qc_core::render::pixels::image_to_pixmap(&img) {
            pm.draw_pixmap(
                pad as i32,
                ((h - side) / 2.0) as i32,
                src.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::identity(),
                None,
            );
        }

        // 제목은 창 이름 하나로는 모자라다. 탭이 여럿일 때 어느 캡처를 보고
        // 있는지가 작업 표시줄이 아니라 여기에 나와야 한다.
        let title = match self.tab() {
            Some(t) => format!("{} — quriEditor", t.title),
            None => "quriEditor".to_string(),
        };
        let tx = pad + side + theme::px(10.0);
        let size = theme::font_size();
        let shown = self.fonts.ellipsize(&title, size, true, (nr.left() - tx - pad).max(1.0));
        let m = self.fonts.metrics(size, true);
        self.fonts.draw(pm, &shown, tx, (h - (m.ascent + m.descent)) / 2.0 + m.ascent,
            size, true, theme::text());

        // 최소화(─)와 최대화(□). 올렸을 때만 옅은 바탕이 깔린다 — 닫기만
        // 빨갛고 나머지 둘은 평범해야, 어느 것이 되돌릴 수 없는 일인지
        // 눈으로 바로 갈린다.
        for (item, r) in [(Item::WindowMinimize, nr), (Item::WindowMaximize, mr)] {
            let hot = self.hover == Some(item);
            let down = self.pressed == Some(item);
            if hot || down {
                w::fill_rect(pm, r, if down { theme::bg_sunken() } else { theme::bg_hover() });
            }
            let fg = if hot || down { theme::text() } else { theme::text_dim() };
            // 기호 모양은 `widgets` 한 곳에 있다. 설정·히스토리 창도 같은
            // 것을 쓴다 — 셋을 나란히 띄웠을 때 어긋나면 바로 보인다.
            match item {
                Item::WindowMinimize => w::minimize_glyph(pm, r, fg),
                _ => w::maximize_glyph(pm, r, fg, self.restore_rect.is_some(), theme::bg_raised()),
            }
        }

        // 닫기(×). 평소에는 네모를 그리지 않다가 올리면 **빨갛게** 켜진다 —
        // 창을 닫는 단추를 늘 눈에 띄게 둘 이유가 없고, 올렸을 때는 무엇이
        // 일어날지 분명해야 한다.
        let hot = self.hover == Some(Item::WindowClose);
        let down = self.pressed == Some(Item::WindowClose);
        if hot || down {
            let c = if down { theme::shade(theme::danger(), 0.82) } else { theme::danger() };
            w::fill_rect(pm, cr, c);
        }
        let fg = if hot || down { theme::text_on_accent() } else { theme::text_dim() };
        let x_sz = theme::font_size_large();
        let xw = self.fonts.measure("×", x_sz, false);
        let xm = self.fonts.metrics(x_sz, false);
        self.fonts.draw(pm, "×", cr.left() + (bw - xw) / 2.0,
            (h - (xm.ascent + xm.descent)) / 2.0 + xm.ascent, x_sz, false, fg);
    }

    fn draw_tabbar(&mut self, pm: &mut tiny_skia::Pixmap, top: f32, vw: f32) {
        w::fill_rect(pm, w::rect(0.0, top, vw, tabbar_h()), theme::bg_sunken());
        let count = self.tabs.len().max(1);
        let tab_w = ((vw - theme::px(8.0)) / count as f32).min(theme::px(220.0)).max(theme::px(90.0));
        let close_w = theme::px(20.0);

        for i in 0..self.tabs.len() {
            let x = 4.0 + i as f32 * (tab_w + 2.0);
            let r = w::rect(x, top + theme::px(3.0), tab_w, tabbar_h() - theme::px(4.0));
            let active = i == self.active;
            let hovered = self.hover == Some(Item::Tab(i));
            let bg = if active {
                theme::bg_raised()
            } else if hovered {
                theme::bg_hover()
            } else {
                theme::rgba(0, 0, 0, 0)
            };
            w::fill_rect(pm, r, bg);
            if active {
                w::fill_rect(pm, w::rect(x + 6.0, top + tabbar_h() - 3.0, tab_w - 12.0, 2.0), theme::accent());
            }

            // 편집한 탭은 제목 앞에 •
            let dirty = self.tabs[i].doc.dirty();
            let title = format!("{}{}", if dirty { "• " } else { "" }, self.tabs[i].title);
            let shown = self.fonts.ellipsize(&title, theme::font_size_small(), false, tab_w - close_w - theme::px(16.0));
            let fg = if active { theme::text() } else { theme::text_dim() };
            self.fonts.draw_top_left(pm, &shown, x + theme::px(8.0), top + theme::px(8.0), theme::font_size_small(), false, fg);

            // 닫기 ×
            let cr = w::rect(x + tab_w - close_w - theme::px(4.0), top + theme::px(7.0), close_w, close_w);
            if self.hover == Some(Item::TabClose(i)) {
                w::fill_rect(pm, cr, theme::bg_active());
            }
            let cx = cr.left() + cr.width() / 2.0;
            let cy = cr.top() + cr.height() / 2.0;
            let s = 4.0;
            w::line(pm, cx - s, cy - s, cx + s, cy + s, theme::text_dim(), 1.4);
            w::line(pm, cx + s, cy - s, cx - s, cy + s, theme::text_dim(), 1.4);

            // 닫기 ×를 탭보다 **먼저** 넣는다. cr 이 r 안에 통째로 들어 있어서
            // hit() 의 find() 가 먼저 맞는 것을 고르는 이상, 거꾸로 두면 × 를
            // 눌러도 탭이 활성화될 뿐 영영 닫히지 않는다 — 제목 표시줄의
            // 닫기/표시줄 순서와 같은 함정이다.
            self.hots.push(Hot { item: Item::TabClose(i), rect: cr, tip: "탭 닫기  Ctrl+W".into(), enabled: true });
            self.hots.push(Hot { item: Item::Tab(i), rect: r, tip: self.tabs[i].title.clone(), enabled: true });
        }
    }

    /// 툴바. 배치 순서까지 Windows 판과 같다.
    ///
    /// ```text
    /// [도구 13개(번호 고르개 포함)] | [회전·되돌리기] | [색 8] | [굵기 5] | [다듬기 슬라이더]
    ///                                                      … 오른쪽 끝 → [복사][저장][다른이름][닫기]
    /// ```
    fn draw_toolbar(&mut self, pm: &mut tiny_skia::Pixmap, top: f32, vw: f32) {
        w::fill_rect(pm, w::rect(0.0, top, vw, toolbar_h()), theme::toolbar_back());
        w::separator(pm, 0.0, vw, top + toolbar_h() - 1.0);

        let by = top + (toolbar_h() - btn()) / 2.0;
        let sy = top + (toolbar_h() - swatch()) / 2.0;
        let mut x = edge_pad();

        // 1) 도구. 번호 고르개는 번호 도구 바로 옆에 둔다 — 떨어뜨려 놓으면
        //    둘이 한 쌍인 줄 모른다.
        for tool in TOOLS {
            let r = w::rect(x, by, btn(), btn());
            self.icon_button(pm, r, tool.icon(), Item::Tool(tool), self.tool == tool, true,
                format!("{}  {}", tool.label(), tool.accel()));
            x += btn() + btn_gap();

            if tool == Tool::Number {
                let nr = w::rect(x, by, btn(), btn());
                self.icon_button(pm, nr, Icon::NumberValue(self.next_number), Item::NumberValue,
                    false, true, "다음에 찍을 번호 (눌러서 10씩)".into());
                x += btn() + btn_gap();
            }
        }

        // 2) 회전 · 되돌리기
        x += sep();
        let can_undo = self.tab().map(|t| t.doc.can_undo()).unwrap_or(false);
        let can_redo = self.tab().map(|t| t.doc.can_redo()).unwrap_or(false);
        for (item, icon, tip, enabled) in [
            (Item::RotateLeft, Icon::RotateLeft, "왼쪽으로 90° 돌리기", true),
            (Item::RotateRight, Icon::RotateRight, "오른쪽으로 90° 돌리기", true),
            (Item::Undo, Icon::Undo, "되돌리기  Ctrl+Z", can_undo),
            (Item::Redo, Icon::Redo, "다시하기  Ctrl+Y", can_redo),
        ] {
            let r = w::rect(x, by, btn(), btn());
            self.icon_button(pm, r, icon, item, false, enabled, tip.into());
            x += btn() + btn_gap();
        }

        // 3) 색 견본 — 상자는 공통으로 그리고 안쪽만 자기 색으로 칠한다.
        //    칸은 **오른쪽 클릭으로 바꿀 수 있다.** 여덟 색 고정으로는
        //    캡처 안의 색을 맞출 수 없어서 열어 두었다.
        x += sep();
        // 오른쪽 묶음이 붙는 자리. 창이 좁으면 견본을 여기까지만 그린다 —
        // 그냥 그리면 복사·저장·닫기 단추 **밑에 깔려** 눌러도 안 먹는다.
        let right_edge =
            vw - edge_pad() - 4.0 * (btn() + btn_gap()) - sep();
        let palette = self.palette.clone();
        for (i, c) in palette.iter().enumerate() {
            if x + swatch() > right_edge {
                break;
            }
            let r = w::rect(x, sy, swatch(), swatch());
            let active = qc_core::render::color::same(self.color, *c);
            self.button_background(pm, r, active, self.hover == Some(Item::Swatch(i)));
            let inner = w::rect(r.left() + theme::px(3.0), r.top() + theme::px(3.0), r.width() - theme::px(6.0), r.height() - theme::px(6.0));
            w::fill_rect(pm, inner, *c);
            w::stroke_rect(pm, inner, theme::rgba(0xFF, 0xFF, 0xFF, 0x59), 1.0);
            self.hots.push(Hot {
                item: Item::Swatch(i),
                rect: r,
                tip: format!("{}  ·  키 {}  ·  오른쪽 클릭으로 바꾸기",
                    qc_core::render::color::to_hex(*c), i + 1),
                enabled: true,
            });
            x += swatch() + btn_gap();
        }

        // 팔레트 단추 — 지금 색을 선택기로 고른다. 견본은 접어도 이것은
        // 남긴다. 지금 색을 바꿀 길이 아예 없어지면 곤란하다.
        {
            x = x.min(right_edge - swatch());
            let r = w::rect(x, sy, swatch(), swatch());
            let in_palette = palette.iter().any(|c| qc_core::render::color::same(self.color, *c));
            self.button_background(pm, r, !in_palette, self.hover == Some(Item::PaletteOpen));
            let inner = w::rect(r.left() + theme::px(3.0), r.top() + theme::px(3.0), r.width() - theme::px(6.0), r.height() - theme::px(6.0));
            w::fill_rect(pm, inner, self.color);
            w::stroke_rect(pm, inner, theme::rgba(0xFF, 0xFF, 0xFF, 0x59), 1.0);
            // 오른쪽 아래에 작은 꺾쇠로 "열린다"는 표시.
            let (bx, byy) = (r.right() - theme::px(4.0), r.bottom() - theme::px(4.0));
            w::line(pm, bx - 5.0, byy - 1.0, bx - 1.0, byy - 1.0, theme::rgb(0xFF, 0xFF, 0xFF), 1.4);
            w::line(pm, bx - 1.0, byy - 5.0, bx - 1.0, byy - 1.0, theme::rgb(0xFF, 0xFF, 0xFF), 1.4);
            self.hots.push(Hot {
                item: Item::PaletteOpen,
                rect: r,
                tip: "색 고르기 (스포이드로 화면에서 뽑을 수 있습니다)".into(),
                enabled: true,
            });
            x += swatch() + btn_gap();
        }

        // 4) 굵기 — 점은 지금 굵기를 그대로 보여 주고(눌러서 흔한 값으로
        //    돈다), 슬라이더로 1~48을 연속으로 준다. 전에는 다섯 값만 있었다.
        x += sep();
        {
            let r = w::rect(x, by, btn(), btn());
            self.button_background(pm, r, false, self.hover == Some(Item::ThicknessDot));
            let rad = (self.thickness * 0.5 + 1.0).min(btn() / 2.0 - 3.0);
            let (ccx, ccy) = (r.left() + r.width() / 2.0, r.top() + r.height() / 2.0);
            w::fill_ellipse(pm, w::rect(ccx - rad, ccy - rad, rad * 2.0, rad * 2.0), theme::toolbar_icon());
            self.hots.push(Hot {
                item: Item::ThicknessDot,
                rect: r,
                tip: format!("굵기 {:.0}px  ·  눌러서 자주 쓰는 값으로  ·  [ ] 키로 한 칸씩", self.thickness),
                enabled: true,
            });
            x += btn() + btn_gap();
        }

        // 5) 오른쪽 묶음은 끝에서부터 역순으로 붙인다.
        //
        // 닫기(×)는 여기 두지 않는다. 바로 위 제목 표시줄 오른쪽 끝에 같은
        // × 가 있어서 **창 하나에 닫기가 둘**이었다. 세로로 거의 붙어 있어
        // 어느 쪽이 무엇을 닫는지(탭? 창?) 헷갈리기만 했다. 닫는 길은
        // 제목줄의 × 와 `Ctrl+W` 로 충분하다.
        let right_items: [(Item, Icon, &str, bool); 3] = [
            (Item::SaveAs, Icon::SaveAs, "다른 이름으로 저장  Ctrl+Shift+S", true),
            (Item::Save, Icon::Save, "설정한 폴더에 저장  Ctrl+S", true),
            (Item::Copy, Icon::Copy, "클립보드로 복사  Ctrl+C", true),
        ];
        let right_group = vw - edge_pad() - right_items.len() as f32 * (btn() + btn_gap());
        let mut rx = vw - edge_pad() - btn();
        for (item, icon, tip, enabled) in right_items {
            let r = w::rect(rx, by, btn(), btn());
            self.icon_button(pm, r, icon, item, false, enabled, tip.into());
            rx -= btn() + btn_gap();
        }

        // 5) 굵기 슬라이더 + 6) 다듬기 슬라이더. 둘 다 오른쪽 묶음 앞까지만
        //    쓰고, 자리가 모자라면 뒤쪽부터 접는다 — 버튼을 밀어내는 것보다 낫다.
        let thickness_track = {
            let avail = right_group - x - slider_value_w() - btn_gap() - sep();
            let track = thickness_track().min(avail);
            if track >= slider_track_min() {
                self.draw_thickness_slider(pm, w::rect(x, by, track, btn()));
                x += track + slider_value_w() + btn_gap();
                track
            } else {
                0.0
            }
        };
        let _ = thickness_track;

        // 5b) 투명도 슬라이더.
        {
            let avail = right_group - x - slider_value_w() - 10.0 - sep();
            let track = alpha_track().min(avail);
            if track >= slider_track_min() {
                x += sep();
                self.draw_alpha_slider(pm, w::rect(x, by, track, btn()));
                x += track + slider_value_w() + 10.0;
            }
        }

        // 6) 자유선 다듬기 슬라이더.
        //
        // 도구가 펜일 때만 내놓고 싶지만 그러면 쓸 수가 없다. 이미 그린 선을
        // 고치려면 먼저 선택 도구로 집어야 하는데, 그 순간 슬라이더가
        // 사라지기 때문이다. 그래서 늘 두고, 지금 아무 데도 먹지 않을 때만
        // 흐리게 그린다. 창이 좁으면 홈을 줄이고, 그래도 안 들어가면 접는다
        // — 버튼을 밀어내는 것보다 낫다.
        let avail = right_group - (x + sep()) - slider_value_w() - btn_gap();
        let track = slider_track_max().min(avail);
        if track >= slider_track_min() {
            x += sep();
            self.draw_smoothing_slider(pm, w::rect(x, by, track, btn()));
        }
    }

    /// 굵기 슬라이더. 손잡이 왼쪽이 강조색이고, 오른쪽에 숫자를 적는다.
    fn draw_thickness_slider(&mut self, pm: &mut tiny_skia::Pixmap, r: SkRect) {
        use qc_core::app::settings::{MAX_THICKNESS, MIN_THICKNESS};
        let hovered = self.hover == Some(Item::ThicknessSlider) || self.pressed == Some(Item::ThicknessSlider);
        let t = (self.thickness - MIN_THICKNESS) / (MAX_THICKNESS - MIN_THICKNESS);

        let cy = r.top() + r.height() / 2.0;
        let x0 = r.left() + slider_knob();
        let x1 = r.right() - slider_knob();
        let span = (x1 - x0).max(1.0);
        let knob_x = x0 + span * t.clamp(0.0, 1.0);

        let th = 3.0;
        w::fill_rect(pm, w::rect(x0, cy - th / 2.0, x1 - x0, th), theme::toolbar_icon_dim());
        if knob_x > x0 + 0.5 {
            w::fill_rect(pm, w::rect(x0, cy - th / 2.0, knob_x - x0, th), theme::toolbar_accent());
        }
        let knob = if hovered { theme::toolbar_accent() } else { theme::toolbar_icon() };
        knob_dot(pm, knob_x, cy, slider_knob(), knob);

        let text = format!("{:.0}", self.thickness);
        let fg = if hovered { theme::toolbar_icon() } else { theme::toolbar_icon_dim() };
        let m = self.fonts.metrics(theme::font_size_small(), false);
        self.fonts.draw(pm, &text, r.right() + theme::px(5.0),
            cy - (m.ascent + m.descent) / 2.0 + m.ascent, theme::font_size_small(), false, fg);

        self.hots.push(Hot {
            item: Item::ThicknessSlider,
            rect: r,
            tip: format!("선 굵기 {:.0}px (1~48)", self.thickness),
            enabled: true,
        });
    }

    /// 투명도 슬라이더. 홈 바탕에 체커보드를 깔아 "이게 투명도"임을
    /// 글자 없이 알 수 있게 한다 — 툴바에 슬라이더가 셋이라 서로 구분이
    /// 돼야 한다.
    fn draw_alpha_slider(&mut self, pm: &mut tiny_skia::Pixmap, r: SkRect) {
        use qc_core::render::color;
        let hovered = self.hover == Some(Item::AlphaSlider) || self.pressed == Some(Item::AlphaSlider);
        let a = self.color.alpha().clamp(0.0, 1.0);

        let cy = r.top() + r.height() / 2.0;
        let x0 = r.left() + slider_knob();
        let x1 = r.right() - slider_knob();
        let span = (x1 - x0).max(1.0);
        let knob_x = x0 + span * a;

        let th = 7.0;
        let track = w::rect(x0, cy - th / 2.0, x1 - x0, th);
        color::draw_checker(pm, track, 3.5);
        // 지나온 쪽만 지금 색으로 덮는다. 오른쪽으로 갈수록 진해진다.
        if knob_x > x0 + 0.5 {
            w::fill_rect(pm, w::rect(x0, cy - th / 2.0, knob_x - x0, th),
                color::with_alpha8(self.color, 255));
        }
        w::stroke_rect(pm, track, theme::rgba(0xFF, 0xFF, 0xFF, 0x30), 1.0);

        let knob = if hovered { theme::toolbar_accent() } else { theme::toolbar_icon() };
        knob_dot(pm, knob_x, cy, slider_knob(), knob);

        let text = format!("{}%", (a * 100.0).round() as i32);
        let fg = if hovered { theme::toolbar_icon() } else { theme::toolbar_icon_dim() };
        let m = self.fonts.metrics(theme::font_size_small(), false);
        self.fonts.draw(pm, &text, r.right() + theme::px(5.0),
            cy - (m.ascent + m.descent) / 2.0 + m.ascent, theme::font_size_small(), false, fg);

        self.hots.push(Hot {
            item: Item::AlphaSlider,
            rect: r,
            tip: format!("투명도 {}% — 0%면 안 보입니다", (a * 100.0).round() as i32),
            enabled: true,
        });
    }

    fn drag_alpha(&mut self, x: f32) {
        let Some(h) = self.hots.iter().find(|h| h.item == Item::AlphaSlider) else { return };
        let t = ((x - h.rect.left() - slider_knob()) / (h.rect.width() - slider_knob() * 2.0)).clamp(0.0, 1.0);
        self.set_alpha((t * 255.0).round() as u8);
    }

    /// 투명도만 바꾼다. 견본 칸의 색은 건드리지 않는다 — 칸은 "무슨 색"을,
    /// 이 슬라이더는 "얼마나 진하게"를 정한다.
    fn set_alpha(&mut self, a: u8) {
        use qc_core::render::color;
        if color::alpha8(self.color) == a {
            return;
        }
        self.color = color::with_alpha8(self.color, a);
        self.prefs_dirty = true;
        self.status = format!("투명도 {}%", (a as f32 / 255.0 * 100.0).round() as i32);
        self.apply_style_to_selection();
    }

    fn drag_thickness(&mut self, x: f32) {
        use qc_core::app::settings::{MAX_THICKNESS, MIN_THICKNESS};
        let Some(h) = self.hots.iter().find(|h| h.item == Item::ThicknessSlider) else { return };
        let t = ((x - h.rect.left() - slider_knob()) / (h.rect.width() - slider_knob() * 2.0)).clamp(0.0, 1.0);
        self.set_thickness(MIN_THICKNESS + t * (MAX_THICKNESS - MIN_THICKNESS));
    }

    /// 툴바 항목 아래쪽을 가리키는 좌표 (팝업을 거기에 띄운다).
    fn popup_anchor(&self, ui: &Ui, item: Item) -> (i32, i32) {
        let local = self
            .hots
            .iter()
            .find(|h| h.item == item)
            .map(|h| (h.rect.left(), h.rect.bottom() + theme::px(4.0)))
            .unwrap_or((40.0, self.top_offset()));
        ui.window_to_screen(self.window, local.0 as i32, local.1 as i32)
    }

    /// 바뀐 설정이 있으면 호스트에 넘긴다.
    fn prefs_request(&mut self) -> Request {
        match self.take_prefs() {
            Some(p) => Request::PrefsChanged(p),
            None => Request::None,
        }
    }

    /// 아직 못 넘긴 설정이 있으면 내준다. 호스트가 **루프마다** 묻는다.
    ///
    /// 전에는 바꾸는 자리마다 [`Self::prefs_request`] 를 돌려주게 되어
    /// 있었다. 그러다 보니 빠뜨린 자리가 생긴다 — 견본 칸을 눌러 색을
    /// 고르는 길(`Item::Swatch`)과 도구 단축키(`v` `p` `t` …)가 그랬다.
    /// 바꾸는 자리를 늘릴 때마다 돌려주는 것을 기억해야 하는 구조라
    /// 또 빠뜨리게 된다.
    ///
    /// **끄는 중에는 내주지 않는다.** 투명도·굵기 슬라이더를 끄는 동안
    /// 매 이벤트마다 값이 바뀌는데, 그때마다 소켓으로 보내고 설정 파일을
    /// 쓰면 한 번 끄는 데 수십 번이 된다. 손을 떼면 그때 한 번 나간다.
    pub fn pending_prefs(&mut self) -> Option<qc_core::app::settings::EditorPrefs> {
        if self.busy() {
            return None;
        }
        self.take_prefs()
    }

    /// 창을 접기 전에 남은 것을 꺼낸다. 끄는 중인지 보지 않는다 — 더
    /// 기다릴 다음이 없다.
    pub fn final_prefs(&mut self) -> Option<qc_core::app::settings::EditorPrefs> {
        self.take_prefs()
    }

    /// 다듬기 슬라이더. 지나온 쪽은 강조색, 남은 쪽은 흐리게 — 어디까지
    /// 왔는지 한눈에 보인다.
    fn draw_smoothing_slider(&mut self, pm: &mut tiny_skia::Pixmap, r: SkRect) {
        // 펜·형광펜을 쥐고 있거나 자유선을 골라 둔 때만 지금 영향을 준다.
        let live = matches!(self.tool, Tool::Pen | Tool::Highlighter) || self.selected_stroke().is_some();
        let hovered = self.hover == Some(Item::Smoothing) || self.pressed == Some(Item::Smoothing);
        let fill = if live { theme::toolbar_accent() } else { theme::toolbar_icon_dim() };

        let cy = r.top() + r.height() / 2.0;
        // 손잡이가 양 끝에서 홈 밖으로 나가지 않도록 안쪽으로 물려 둔다.
        let x0 = r.left() + slider_knob();
        let x1 = r.right() - slider_knob();
        let span = (x1 - x0).max(1.0);
        let knob_x = x0 + span * self.smoothing.clamp(0.0, 1.0);

        let th = 3.0;
        w::fill_rect(pm, w::rect(x0, cy - th / 2.0, x1 - x0, th), theme::toolbar_icon_dim());
        if knob_x > x0 + 0.5 {
            w::fill_rect(pm, w::rect(x0, cy - th / 2.0, knob_x - x0, th), fill);
        }

        let knob = if hovered && live {
            theme::toolbar_accent()
        } else if live {
            theme::toolbar_icon()
        } else {
            theme::toolbar_icon_dim()
        };
        knob_dot(pm, knob_x, cy, slider_knob(), knob);

        // 숫자는 홈 오른쪽 **바깥**에 — 히트 영역 안에 넣으면 그 위에서
        // 끌기 시작할 때 값이 끝으로 튄다.
        let text = format!("{}", (self.smoothing * 100.0).round() as i32);
        let fg = if hovered { theme::toolbar_icon() } else { theme::toolbar_icon_dim() };
        let m = self.fonts.metrics(theme::font_size_small(), false);
        self.fonts.draw(pm, &text, r.right() + theme::px(3.0),
            cy - (m.ascent + m.descent) / 2.0 + m.ascent, theme::font_size_small(), false, fg);

        self.hots.push(Hot {
            item: Item::Smoothing,
            rect: r,
            tip: format!("자유선 다듬기 {} — 0이면 그은 그대로", (self.smoothing * 100.0).round() as i32),
            enabled: true,
        });
    }

    /// 버튼 바탕. Windows 판과 같은 규칙 — 고른 것은 옅은 강조색으로 채우고
    /// 테두리를 두르고, 올려 둔 것은 흰색을 아주 옅게 깐다. 아이콘 자체는
    /// 두 경우 모두 같은 색이다(고른 것을 흰 글씨로 뒤집지 않는다).
    fn button_background(&self, pm: &mut tiny_skia::Pixmap, r: SkRect, active: bool, hovered: bool) {
        if active {
            w::fill_rect(pm, r, theme::toolbar_active());
            w::stroke_rect(pm, r, theme::toolbar_accent(), 1.2);
        } else if hovered {
            w::fill_rect(pm, r, theme::toolbar_hover());
        }
    }

    /// 아이콘 버튼 하나. 바탕을 깔고 그 위에 도형을 그린다.
    fn icon_button(
        &mut self,
        pm: &mut tiny_skia::Pixmap,
        r: SkRect,
        icon: Icon,
        item: Item,
        active: bool,
        enabled: bool,
        tip: String,
    ) {
        let hovered = enabled && (self.hover == Some(item) || self.pressed == Some(item));
        self.button_background(pm, r, active, hovered);
        // 할 수 없는 것(되돌릴 게 없는 Undo 등)은 흐리게. Windows 판과 같다.
        let color = if enabled { theme::toolbar_icon() } else { theme::toolbar_icon_dim() };
        icons::draw(pm, &self.fonts, icon, r, color, theme::ui_scale());
        self.hots.push(Hot { item, rect: r, tip, enabled });
    }

    fn draw_status(&mut self, pm: &mut tiny_skia::Pixmap, vh: f32, vw: f32) {
        let y = vh - status_h();
        w::fill_rect(pm, w::rect(0.0, y, vw, status_h()), theme::bg_raised());
        w::separator(pm, 0.0, vw, y);

        let left = if self.editing_text.is_some() {
            "글자 입력 중 — Enter 확정 · Esc 취소".to_string()
        } else {
            self.status.clone()
        };
        self.fonts.draw_top_left(pm, &left, theme::px(10.0), y + theme::px(4.0), theme::font_size_small(), false, theme::text_dim());

        if let Some(t) = self.tab() {
            let (iw, ih) = t.canvas.visible_size(&t.doc);
            let right = format!(
                "{}×{}   {}%   주석 {}개{}",
                iw, ih,
                (t.view.zoom * 100.0).round() as i32,
                t.doc.shapes().len(),
                if t.doc.dirty() { "   •편집함" } else { "" }
            );
            let tw = self.fonts.measure(&right, theme::font_size_small(), false);
            self.fonts.draw_top_left(
                pm, &right, vw - tw - 10.0, y + 4.0,
                theme::font_size_small(), false, theme::text_faint(),
            );
        }
    }
}


#[cfg(test)]
mod scroll_tests {
    use super::{clamp_axis, thumb_span, sb_min_thumb};

    #[test]
    fn 들어가면_가운데로() {
        // 보이는 자리가 400, 내용이 100 — 150 자리에 놓인다.
        assert_eq!(clamp_axis(-999.0, 100.0, 400.0), 150.0);
        assert_eq!(clamp_axis(0.0, 100.0, 400.0), 150.0);
    }

    #[test]
    fn 넘치면_빈틈이_생기지_않는다() {
        // 내용 1000, 보이는 자리 400 → 시작점은 -600 과 0 사이.
        assert_eq!(clamp_axis(50.0, 1000.0, 400.0), 0.0);
        assert_eq!(clamp_axis(-900.0, 1000.0, 400.0), -600.0);
        assert_eq!(clamp_axis(-300.0, 1000.0, 400.0), -300.0);
    }

    #[test]
    fn 손잡이가_끝에서_끝까지_간다() {
        let track = 200.0;
        let (off0, len) = thumb_span(track, 1000.0, 400.0, 0.0);
        assert_eq!(off0, 0.0);
        let (off1, _) = thumb_span(track, 1000.0, 400.0, -600.0);
        assert!((off1 + len - track).abs() < 0.01, "끝에 닿아야 한다: {off1}+{len}");
    }

    #[test]
    fn 아무리_확대해도_잡을_수_있다() {
        // 100배로 확대하면 비율대로는 손잡이가 2px 이 된다.
        let (_, len) = thumb_span(200.0, 40000.0, 400.0, 0.0);
        assert!(len >= sb_min_thumb(), "손잡이가 너무 작다: {len}");
    }
}

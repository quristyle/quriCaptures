//! 문서를 화면에 그리고, 좌표를 오가고, 최종 이미지를 굽는다.
//! Windows 판의 Canvas 자리 (Direct2D → tiny-skia).
//!
//! ## 좌표계가 둘이다
//!
//! - **이미지 좌표** — 주석이 사는 자리. 줌·스크롤과 무관하다.
//! - **화면 좌표** — 창 안쪽 픽셀.
//!
//! 둘 사이는 `zoom`과 `pan`만으로 오간다. 회전은 여기에 끼우지 않았다 —
//! 대신 회전할 때 **주석 좌표 자체를 돌려 둔다**(`Document::rotate`).
//! 그래야 히트테스트·핸들·마스킹이 전부 회전을 모르는 채로 돌아간다.
//! 변환 행렬에 회전을 섞으면 그 네 군데가 전부 회전을 알아야 한다.

use qc_core::image::{CpuImage, Rect};
use qc_core::render::{pixels, theme, widgets as w, SharedFonts};
use tiny_skia::{
    FillRule, FilterQuality, Paint, Pattern, Pixmap, PixmapPaint, PathBuilder, Shader, SpreadMode,
    Stroke, Transform,
};

use crate::document::{smooth_points, Document, Point, Shape, ShapeKind};

/// 탭 하나가 들고 있는 "보고 있던 상태".
#[derive(Clone, Copy, Debug)]
pub struct ViewState {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub selected: Option<usize>,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState { zoom: 1.0, pan_x: 0.0, pan_y: 0.0, selected: None }
    }
}

pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 8.0;
/// 핸들 한 변(화면 픽셀).
pub const HANDLE_SIZE: f32 = 9.0;

pub struct Canvas {
    /// 배경 이미지를 회전까지 적용해 올려 둔 것. 회전이 바뀔 때만 다시 만든다.
    base: Pixmap,
    base_rotation: i32,
    /// 모자이크·블러가 샘플링할 원본(회전 적용). 픽셀을 바로 읽어야 해서
    /// Pixmap과 따로 CpuImage로도 들고 있다.
    source: CpuImage,
}

impl Canvas {
    pub fn new(doc: &Document) -> Option<Canvas> {
        let source = rotate_image(doc.image(), doc.rotation());
        let base = pixels::image_to_pixmap(&source)?;
        Some(Canvas { base, base_rotation: doc.rotation(), source })
    }

    /// 회전이 바뀌었으면 배경을 다시 만든다.
    pub fn sync(&mut self, doc: &Document) {
        if self.base_rotation == doc.rotation() {
            return;
        }
        self.source = rotate_image(doc.image(), doc.rotation());
        if let Some(p) = pixels::image_to_pixmap(&self.source) {
            self.base = p;
        }
        self.base_rotation = doc.rotation();
    }

    pub fn image_size(&self) -> (u32, u32) {
        (self.source.width, self.source.height)
    }

    /// 회전이 반영된 원본 그림에서 지정 영역을 잘라낸다.
    ///
    /// OCR 이 주석(빨간 테두리·화살표 등)에 방해받지 않도록 원본 픽셀에서
    /// 바로 뽑는다.
    pub fn crop_source(&self, region: Rect) -> CpuImage {
        let bounds = Rect::from_xywh(0, 0, self.source.width as i32, self.source.height as i32);
        self.source.crop(region.intersect(&bounds))
    }

    /// 잘라낸 뒤의 보이는 크기.
    pub fn visible_size(&self, doc: &Document) -> (u32, u32) {
        let c = self.effective_crop(doc);
        (c.width().max(1) as u32, c.height().max(1) as u32)
    }

    /// 지금 보이는 그림의 자리. 자르기를 했으면 그 안쪽이다.
    ///
    /// 창 쪽에서 스크롤 범위를 셀 때도 쓴다 — 보이는 자리보다 얼마나
    /// 큰지를 알아야 스크롤바를 그릴지 정할 수 있다.
    pub fn effective_crop(&self, doc: &Document) -> Rect {
        if doc.crop().is_empty() {
            Rect::from_xywh(0, 0, self.source.width as i32, self.source.height as i32)
        } else {
            doc.crop()
                .intersect(&Rect::from_xywh(0, 0, self.source.width as i32, self.source.height as i32))
        }
    }

    // --- 좌표 변환 ---

    pub fn image_to_view(&self, view: &ViewState, p: Point) -> (f32, f32) {
        (p.x * view.zoom + view.pan_x, p.y * view.zoom + view.pan_y)
    }

    pub fn view_to_image(&self, view: &ViewState, x: f32, y: f32) -> Point {
        Point::new((x - view.pan_x) / view.zoom, (y - view.pan_y) / view.zoom)
    }

    /// 창 가운데에 그림을 맞춘다. 창을 처음 열거나 크기를 바꿨을 때.
    pub fn fit(&self, doc: &Document, view: &mut ViewState, vw: f32, vh: f32, allow_upscale: bool) {
        let (iw, ih) = self.visible_size(doc);
        if iw == 0 || ih == 0 || vw <= 0.0 || vh <= 0.0 {
            return;
        }
        let mut z = (vw / iw as f32).min(vh / ih as f32);
        if !allow_upscale {
            z = z.min(1.0);
        }
        view.zoom = z.clamp(ZOOM_MIN, ZOOM_MAX);
        self.center(doc, view, vw, vh);
    }

    pub fn center(&self, doc: &Document, view: &mut ViewState, vw: f32, vh: f32) {
        let c = self.effective_crop(doc);
        let (iw, ih) = (c.width() as f32, c.height() as f32);
        view.pan_x = (vw - iw * view.zoom) / 2.0 - c.left as f32 * view.zoom;
        view.pan_y = (vh - ih * view.zoom) / 2.0 - c.top as f32 * view.zoom;
    }

    /// 화면의 그 점을 제자리에 두고 확대/축소한다. 휠 줌이 손가락 아래를
    /// 기준으로 움직여야 자연스럽다.
    pub fn zoom_at(&self, view: &mut ViewState, factor: f32, sx: f32, sy: f32) {
        let before = self.view_to_image(view, sx, sy);
        view.zoom = (view.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        let after = self.view_to_image(view, sx, sy);
        view.pan_x += (after.x - before.x) * view.zoom;
        view.pan_y += (after.y - before.y) * view.zoom;
    }

    // --- 그리기 ---

    /// 캔버스 영역에 문서를 그린다. `area`는 창 안에서 캔버스가 차지하는 자리다.
    pub fn render(
        &self,
        target: &mut Pixmap,
        doc: &Document,
        view: &ViewState,
        area: Rect,
        fonts: &SharedFonts,
        preview: Option<&Shape>,
        crop_preview: Option<Rect>,
        ocr_preview: Option<Rect>,
        ocr_highlight: Option<Rect>,
    ) {
        // 캔버스 바깥은 바둑판으로 — "여기는 그림이 아니다"가 보여야 한다.
        draw_checkerboard(target, area);

        let crop = self.effective_crop(doc);
        let (dx, dy) = self.image_to_view(view, Point::new(crop.left as f32, crop.top as f32));
        let dw = crop.width() as f32 * view.zoom;
        let dh = crop.height() as f32 * view.zoom;
        let dest = w::rect(dx + area.left as f32, dy + area.top as f32, dw, dh);

        // 배경 이미지. 확대할 때는 최근접(원래 픽셀을 보려고 확대하는 것이다),
        // 축소할 때는 겹선형(그냥 깎으면 글자가 깨진다).
        let quality = if view.zoom >= 1.0 { FilterQuality::Nearest } else { FilterQuality::Bilinear };
        let transform = Transform::from_translate(
            area.left as f32 + view.pan_x,
            area.top as f32 + view.pan_y,
        )
        .pre_scale(view.zoom, view.zoom);

        let mut paint = Paint::default();
        paint.shader = Pattern::new(self.base.as_ref(), SpreadMode::Pad, quality, 1.0, transform);
        paint.anti_alias = false;
        target.fill_rect(dest, &paint, Transform::identity(), None);

        // 주석
        let origin = (area.left as f32, area.top as f32);
        for (i, shape) in doc.shapes().iter().enumerate() {
            self.draw_shape(target, shape, view, origin, fonts);
            if view.selected == Some(i) {
                self.draw_selection(target, shape, view, origin);
            }
        }
        if let Some(p) = preview {
            self.draw_shape(target, p, view, origin, fonts);
        }

        // 자르기 미리보기 — 잘려 나갈 자리를 어둡게 덮는다.
        if let Some(c) = crop_preview {
            let (cx, cy) = self.image_to_view(view, Point::new(c.left as f32, c.top as f32));
            let r = w::rect(
                cx + origin.0,
                cy + origin.1,
                c.width() as f32 * view.zoom,
                c.height() as f32 * view.zoom,
            );
            dim_outside(target, area, r);
            w::stroke_rect(target, r, theme::selection_border(), 1.5);
            let label = format!("{} × {}", c.width(), c.height());
            let tw = fonts.measure(&label, theme::font_size(), false);
            w::fill_rect(
                target,
                w::rect(r.left(), (r.top() - 24.0).max(area.top as f32 + 2.0), tw + 12.0, 20.0),
                theme::rgba(0x12, 0x14, 0x17, 0xDC),
            );
            fonts.draw_top_left(
                target, &label, r.left() + 6.0,
                (r.top() - 23.0).max(area.top as f32 + 3.0),
                theme::font_size(), false, theme::text(),
            );
        }

        // 텍스트 추출(OCR) 영역 선택 중 미리보기 — 자르기와 한눈에 구분되도록
        // 초록 테두리와 "텍스트 추출" 꼬리표를 쓴다.
        if let Some(c) = ocr_preview {
            let (cx, cy) = self.image_to_view(view, Point::new(c.left as f32, c.top as f32));
            let r = w::rect(
                cx + origin.0,
                cy + origin.1,
                c.width() as f32 * view.zoom,
                c.height() as f32 * view.zoom,
            );
            dim_outside(target, area, r);
            w::stroke_rect(target, r, theme::window_hint_border(), 1.8);
            let label = format!("텍스트 추출  {} × {}", c.width(), c.height());
            let tw = fonts.measure(&label, theme::font_size(), false);
            w::fill_rect(
                target,
                w::rect(r.left(), (r.top() - 24.0).max(area.top as f32 + 2.0), tw + 12.0, 20.0),
                theme::rgba(0x12, 0x14, 0x17, 0xE6),
            );
            fonts.draw_top_left(
                target, &label, r.left() + 6.0,
                (r.top() - 23.0).max(area.top as f32 + 3.0),
                theme::font_size(), false, theme::window_hint_border(),
            );
        } else if let Some(c) = ocr_highlight {
            // 추출 결과가 열려 있는 동안 원본의 어느 영역에서 뽑았는지 옅게 표시한다.
            let (cx, cy) = self.image_to_view(view, Point::new(c.left as f32, c.top as f32));
            let r = w::rect(
                cx + origin.0,
                cy + origin.1,
                c.width() as f32 * view.zoom,
                c.height() as f32 * view.zoom,
            );
            w::fill_rect(target, r, theme::with_alpha(theme::window_hint_border(), 0.10));
            w::stroke_rect(target, r, theme::window_hint_border(), 1.5);
        }
    }

    fn draw_shape(
        &self,
        target: &mut Pixmap,
        shape: &Shape,
        view: &ViewState,
        origin: (f32, f32),
        fonts: &SharedFonts,
    ) {
        let to_view = |p: Point| -> (f32, f32) {
            let (x, y) = self.image_to_view(view, p);
            (x + origin.0, y + origin.1)
        };
        let color = tiny_skia::Color::from_rgba8(shape.color[0], shape.color[1], shape.color[2], shape.color[3]);
        let width = (shape.thickness * view.zoom).max(1.0);

        match shape.kind {
            ShapeKind::Mosaic | ShapeKind::Blur => self.draw_mask(target, shape, view, origin),

            ShapeKind::Rectangle => {
                let (x0, y0) = to_view(shape.p0);
                let (x1, y1) = to_view(shape.p1);
                let r = w::rect(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                if shape.filled {
                    w::fill_rect(target, r, color);
                } else {
                    w::stroke_rect(target, r, color, width);
                }
            }

            ShapeKind::Ellipse => {
                let (x0, y0) = to_view(shape.p0);
                let (x1, y1) = to_view(shape.p1);
                let r = w::rect(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                if shape.filled {
                    w::fill_ellipse(target, r, color);
                } else {
                    w::stroke_ellipse(target, r, color, width);
                }
            }

            ShapeKind::Line => {
                let (x0, y0) = to_view(shape.p0);
                let (x1, y1) = to_view(shape.p1);
                w::line(target, x0, y0, x1, y1, color, width);
            }

            ShapeKind::Arrow => {
                let (x0, y0) = to_view(shape.p0);
                let (x1, y1) = to_view(shape.p1);
                draw_arrow(target, x0, y0, x1, y1, color, width);
            }

            ShapeKind::Pen | ShapeKind::Highlighter => {
                let pts = smooth_points(&shape.points, shape.smoothing);
                if pts.len() < 2 {
                    // 점 하나만 찍은 경우. 동그라미 하나라도 남겨야 한다.
                    if let Some(p) = pts.first() {
                        let (x, y) = to_view(*p);
                        w::fill_ellipse(target, w::rect(x - width / 2.0, y - width / 2.0, width, width), color);
                    }
                    return;
                }
                // 형광펜은 반투명하고 굵다. 겹친 자리가 더 진해지지 않도록
                // 자취 전체를 한 경로로 그린다.
                let (c, lw) = if shape.kind == ShapeKind::Highlighter {
                    (theme::with_alpha(color, 0.35), width * 3.0)
                } else {
                    (color, width)
                };
                let mut pb = PathBuilder::new();
                let (x0, y0) = to_view(pts[0]);
                pb.move_to(x0, y0);
                for p in &pts[1..] {
                    let (x, y) = to_view(*p);
                    pb.line_to(x, y);
                }
                if let Some(path) = pb.finish() {
                    let mut st = Stroke::default();
                    st.width = lw;
                    st.line_cap = tiny_skia::LineCap::Round;
                    st.line_join = tiny_skia::LineJoin::Round;
                    let mut paint = Paint::default();
                    paint.set_color(c);
                    paint.anti_alias = true;
                    target.stroke_path(&path, &paint, &st, Transform::identity(), None);
                }
            }

            ShapeKind::Text => {
                let (x, y) = to_view(shape.p0);
                let size = shape.font_size * view.zoom;
                if shape.text.is_empty() {
                    // 입력 중인 빈 텍스트. 자리를 알 수 있게 커서만 세운다.
                    w::line(target, x, y, x, y + size, color, 1.5);
                    return;
                }
                let m = fonts.metrics(size, false);
                // 어떤 배경 위에서도 읽히도록 뒤에 옅은 판을 깐다.
                let tw = fonts.measure(&shape.text, size, false);
                w::fill_rect(
                    target,
                    w::rect(x - 4.0, y - 2.0, tw + 8.0, m.ascent + m.descent + 4.0),
                    theme::rgba(0, 0, 0, 0x4D),
                );
                fonts.draw_top_left(target, &shape.text, x, y, size, false, color);
            }

            ShapeKind::Number => {
                let (x, y) = to_view(shape.p0);
                let r = shape.number_radius() * view.zoom;
                w::fill_ellipse(target, w::rect(x - r, y - r, r * 2.0, r * 2.0), color);
                w::stroke_ellipse(
                    target,
                    w::rect(x - r, y - r, r * 2.0, r * 2.0),
                    theme::rgba(0xFF, 0xFF, 0xFF, 0xC0),
                    (1.5 * view.zoom).max(1.0),
                );
                let text = shape.number.to_string();
                let size = r * 1.15;
                let tw = fonts.measure(&text, size, true);
                let m = fonts.metrics(size, true);
                fonts.draw(
                    target, &text,
                    x - tw / 2.0, y - (m.ascent + m.descent) / 2.0 + m.ascent,
                    size, true, theme::contrasting_text(color),
                );
            }
        }
    }

    /// 모자이크와 블러. **원본에서 샘플링해 그릴 뿐** 원본을 고치지 않는다.
    /// 그래서 지웠다가 되돌려도 화질이 그대로 돌아온다.
    fn draw_mask(&self, target: &mut Pixmap, shape: &Shape, view: &ViewState, origin: (f32, f32)) {
        let b = shape.bounds().intersect(&Rect::from_xywh(
            0, 0, self.source.width as i32, self.source.height as i32,
        ));
        if b.is_empty() {
            return;
        }
        let block = shape.block.max(2) as i32;

        match shape.kind {
            ShapeKind::Mosaic => {
                let mut y = b.top;
                while y < b.bottom {
                    let mut x = b.left;
                    while x < b.right {
                        let cell = Rect::new(x, y, (x + block).min(b.right), (y + block).min(b.bottom));
                        let c = average_color(&self.source, cell);
                        let (vx, vy) = self.image_to_view(view, Point::new(cell.left as f32, cell.top as f32));
                        w::fill_rect(
                            target,
                            w::rect(
                                vx + origin.0,
                                vy + origin.1,
                                cell.width() as f32 * view.zoom + 1.0,
                                cell.height() as f32 * view.zoom + 1.0,
                            ),
                            tiny_skia::Color::from_rgba8(c[0], c[1], c[2], 255),
                        );
                        x += block;
                    }
                    y += block;
                }
            }
            ShapeKind::Blur => {
                // 상자 흐림을 이미지 해상도에서 계산한 뒤 화면 배율로 올린다.
                // 화면에서 바로 흐리면 줌에 따라 흐린 정도가 달라져서,
                // 저장한 결과와 보이는 것이 어긋난다.
                let blurred = box_blur(&self.source, b, (block as u32).max(2));
                if let Some(pm) = pixels::image_to_pixmap(&blurred) {
                    let (vx, vy) = self.image_to_view(view, Point::new(b.left as f32, b.top as f32));
                    let transform = Transform::from_translate(vx + origin.0, vy + origin.1)
                        .pre_scale(view.zoom, view.zoom);
                    let mut paint = PixmapPaint::default();
                    paint.quality = FilterQuality::Bilinear;
                    target.draw_pixmap(0, 0, pm.as_ref(), &paint, transform, None);
                }
            }
            _ => {}
        }
    }

    fn draw_selection(&self, target: &mut Pixmap, shape: &Shape, view: &ViewState, origin: (f32, f32)) {
        let b = shape.bounds();
        let (x0, y0) = self.image_to_view(view, Point::new(b.left as f32, b.top as f32));
        let (x1, y1) = self.image_to_view(view, Point::new(b.right as f32, b.bottom as f32));
        w::stroke_rect(
            target,
            w::rect(x0 + origin.0, y0 + origin.1, x1 - x0, y1 - y0),
            theme::with_alpha(theme::selection_border(), 0.8),
            1.0,
        );
        for i in 0..shape.handle_count() {
            let p = shape.handle_point(i);
            let (hx, hy) = self.image_to_view(view, p);
            let r = w::rect(
                hx + origin.0 - HANDLE_SIZE / 2.0,
                hy + origin.1 - HANDLE_SIZE / 2.0,
                HANDLE_SIZE,
                HANDLE_SIZE,
            );
            w::fill_ellipse(target, r, theme::rgb(0xFF, 0xFF, 0xFF));
            w::stroke_ellipse(target, r, theme::selection_border(), 2.0);
        }
    }

    /// 화면의 그 점이 선택한 도형의 핸들 위인지.
    pub fn handle_at(&self, shape: &Shape, view: &ViewState, x: f32, y: f32, origin: (f32, f32)) -> Option<usize> {
        (0..shape.handle_count()).find(|&i| {
            let p = shape.handle_point(i);
            let (hx, hy) = self.image_to_view(view, p);
            (hx + origin.0 - x).abs() <= HANDLE_SIZE && (hy + origin.1 - y).abs() <= HANDLE_SIZE
        })
    }

    /// 저장·복사에 쓸 최종 이미지를 굽는다.
    ///
    /// 화면에 그리는 것과 **같은 코드**를 줌 1, 팬 0으로 돌린다. 내보내기용
    /// 경로를 따로 두면 화면과 결과가 어긋나는데, 그 차이는 저장한 뒤에야
    /// 보여서 알아차리기 어렵다.
    pub fn export(&self, doc: &Document, fonts: &SharedFonts) -> Option<CpuImage> {
        let crop = self.effective_crop(doc);
        if crop.is_empty() {
            return None;
        }
        let mut out = Pixmap::new(crop.width() as u32, crop.height() as u32)?;

        let view = ViewState {
            zoom: 1.0,
            pan_x: -crop.left as f32,
            pan_y: -crop.top as f32,
            selected: None,
        };

        // 배경
        let mut paint = Paint::default();
        paint.shader = Pattern::new(
            self.base.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Nearest,
            1.0,
            Transform::from_translate(view.pan_x, view.pan_y),
        );
        paint.anti_alias = false;
        let full = w::rect(0.0, 0.0, crop.width() as f32, crop.height() as f32);
        out.fill_rect(full, &paint, Transform::identity(), None);

        for shape in doc.shapes() {
            self.draw_shape(&mut out, shape, &view, (0.0, 0.0), fonts);
        }
        Some(pixels::pixmap_to_image(&out))
    }
}

/// 이미지를 90도 단위로 돌린다.
fn rotate_image(src: &CpuImage, degrees: i32) -> CpuImage {
    let d = degrees.rem_euclid(360);
    if d == 0 || !src.is_valid() {
        let mut c = src.clone();
        c.compact();
        return c;
    }
    let (w, h) = (src.width, src.height);
    let (nw, nh) = if d == 180 { (w, h) } else { (h, w) };
    let mut out = CpuImage::new(nw, nh);
    for y in 0..h {
        let row = src.row(y);
        for x in 0..w {
            let (nx, ny) = match d {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x), // 270
            };
            let s = (x as usize) * 4;
            let drow = out.row_mut(ny);
            let dd = (nx as usize) * 4;
            drow[dd..dd + 4].copy_from_slice(&row[s..s + 4]);
        }
    }
    out
}

/// 한 칸의 평균 색.
fn average_color(img: &CpuImage, cell: Rect) -> [u8; 3] {
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for y in cell.top.max(0)..cell.bottom.min(img.height as i32) {
        let row = img.row(y as u32);
        for x in cell.left.max(0)..cell.right.min(img.width as i32) {
            let i = (x as usize) * 4;
            r += row[i] as u32;
            g += row[i + 1] as u32;
            b += row[i + 2] as u32;
            n += 1;
        }
    }
    let n = n.max(1);
    [(r / n) as u8, (g / n) as u8, (b / n) as u8]
}

/// 상자 흐림. 가로·세로를 따로 두 번 돌려 O(n·r)을 O(n)으로 줄인다.
fn box_blur(src: &CpuImage, region: Rect, radius: u32) -> CpuImage {
    let mut img = src.crop(region);
    if !img.is_valid() || radius == 0 {
        return img;
    }
    let r = radius.min(img.width.max(1) / 2).min(img.height.max(1) / 2).max(1) as i32;
    let (w, h) = (img.width as i32, img.height as i32);

    // 가로
    let mut tmp = img.clone();
    for y in 0..h {
        let row = img.row(y as u32).to_vec();
        let out = tmp.row_mut(y as u32);
        for x in 0..w {
            let (mut sr, mut sg, mut sb, mut n) = (0u32, 0u32, 0u32, 0u32);
            for k in (x - r).max(0)..=(x + r).min(w - 1) {
                let i = (k as usize) * 4;
                sr += row[i] as u32;
                sg += row[i + 1] as u32;
                sb += row[i + 2] as u32;
                n += 1;
            }
            let n = n.max(1);
            let o = (x as usize) * 4;
            out[o] = (sr / n) as u8;
            out[o + 1] = (sg / n) as u8;
            out[o + 2] = (sb / n) as u8;
            out[o + 3] = 255;
        }
    }
    // 세로
    for x in 0..w {
        let mut col = Vec::with_capacity(h as usize);
        for y in 0..h {
            let i = (x as usize) * 4;
            let row = tmp.row(y as u32);
            col.push([row[i], row[i + 1], row[i + 2]]);
        }
        for y in 0..h {
            let (mut sr, mut sg, mut sb, mut n) = (0u32, 0u32, 0u32, 0u32);
            for k in (y - r).max(0)..=(y + r).min(h - 1) {
                let c = col[k as usize];
                sr += c[0] as u32;
                sg += c[1] as u32;
                sb += c[2] as u32;
                n += 1;
            }
            let n = n.max(1);
            let row = img.row_mut(y as u32);
            let o = (x as usize) * 4;
            row[o] = (sr / n) as u8;
            row[o + 1] = (sg / n) as u8;
            row[o + 2] = (sb / n) as u8;
            row[o + 3] = 255;
        }
    }
    img
}

/// 그림 바깥을 바둑판으로. 투명한 자리와 캔버스 여백을 구분해 준다.
fn draw_checkerboard(target: &mut Pixmap, area: Rect) {
    const CELL: i32 = 12;
    let a = theme::rgb(0x23, 0x25, 0x28);
    let b = theme::rgb(0x1C, 0x1E, 0x21);
    w::fill_rect(
        target,
        w::rect(area.left as f32, area.top as f32, area.width() as f32, area.height() as f32),
        a,
    );
    let mut y = area.top;
    let mut row = 0;
    while y < area.bottom {
        let mut x = area.left + if row % 2 == 0 { 0 } else { CELL };
        while x < area.right {
            w::fill_rect(
                target,
                w::rect(
                    x as f32,
                    y as f32,
                    (CELL.min(area.right - x)) as f32,
                    (CELL.min(area.bottom - y)) as f32,
                ),
                b,
            );
            x += CELL * 2;
        }
        y += CELL;
        row += 1;
    }
}

/// 사각형 바깥을 어둡게. 자르기 미리보기에 쓴다.
fn dim_outside(target: &mut Pixmap, area: Rect, keep: tiny_skia::Rect) {
    let dim = theme::rgba(0, 0, 0, 0x8C);
    let (al, at, ar, ab) = (area.left as f32, area.top as f32, area.right as f32, area.bottom as f32);
    w::fill_rect(target, w::rect(al, at, ar - al, keep.top() - at), dim);
    w::fill_rect(target, w::rect(al, keep.bottom(), ar - al, ab - keep.bottom()), dim);
    w::fill_rect(target, w::rect(al, keep.top(), keep.left() - al, keep.height()), dim);
    w::fill_rect(target, w::rect(keep.right(), keep.top(), ar - keep.right(), keep.height()), dim);
}

fn draw_arrow(target: &mut Pixmap, x0: f32, y0: f32, x1: f32, y1: f32, color: tiny_skia::Color, width: f32) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    // 머리 크기를 선 굵기에 비례시킨다. 고정 크기로 두면 굵은 선에서
    // 머리가 파묻히고 가는 선에서는 과하게 커 보인다.
    //
    // `clamp(8.0, len * 0.5)`로 쓰면 안 된다. 선이 16px보다 짧으면
    // min > max가 되어 **패닉한다** — 화살표는 끌기 시작 순간 길이가 0이라
    // 그릴 때마다 걸렸고, panic=abort라 편집 창이 그 자리에서 사라졌다.
    // min/max를 차례로 거는 쪽은 순서가 뒤집혀도 안전하다.
    let head = (width * 3.6).min(len * 0.5).max(1.0);
    let (ux, uy) = (dx / len, dy / len);
    let bx = x1 - ux * head;
    let by = y1 - uy * head;
    w::line(target, x0, y0, bx, by, color, width);

    let (px, py) = (-uy, ux);
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(bx + px * head * 0.45, by + py * head * 0.45);
    pb.line_to(bx - px * head * 0.45, by - py * head * 0.45);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        target.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    let _ = Shader::SolidColor(color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Point, Shape, ShapeKind};
    use qc_core::image::CpuImage;

    /// 아주 짧은 화살표가 패닉하지 않아야 한다.
    ///
    /// `clamp(8.0, len * 0.5)`로 머리 크기를 잡던 때 여기서 죽었다. 화살표는
    /// 끌기 시작 순간 길이가 0이라 **그릴 때마다** 걸렸고, panic=abort라
    /// 편집 창이 그 자리에서 사라졌다. 길이를 0부터 훑어 다시 나지 않게 막는다.
    #[test]
    fn short_arrow_does_not_panic() {
        let mut pm = Pixmap::new(64, 64).unwrap();
        for len in 0..40 {
            let l = len as f32 * 0.5;
            draw_arrow(&mut pm, 10.0, 10.0, 10.0 + l, 10.0, theme::text(), 3.0);
            draw_arrow(&mut pm, 10.0, 10.0, 10.0, 10.0 + l, theme::text(), 12.0);
        }
    }

    /// 속을 채운 도형이 정말 채워져 나와야 한다.
    ///
    /// `filled` 값은 모델에는 늘 있었지만 툴바에서 고를 길이 없어 한 번도
    /// 참이 된 적이 없었다. 도구로 꺼내면서 그리기 경로가 실제로 그 값을
    /// 보는지 숫자로 확인한다.
    #[test]
    fn filled_shapes_are_actually_filled() {
        let Some(fonts) = qc_core::render::FontSet::load() else { return };
        let mut white = CpuImage::new(20, 20);
        for y in 0..20 {
            for px in white.row_mut(y).chunks_exact_mut(4) {
                px.copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        for (kind, filled, want_center_dark) in [
            (ShapeKind::Rectangle, true, true),
            (ShapeKind::Rectangle, false, false),
            (ShapeKind::Ellipse, true, true),
            (ShapeKind::Ellipse, false, false),
        ] {
            let mut doc = Document::new(white.clone());
            doc.add_shape(Shape {
                kind,
                p0: Point::new(2.0, 2.0),
                p1: Point::new(18.0, 18.0),
                color: [0, 0, 0, 255],
                thickness: 1.0,
                filled,
                ..Default::default()
            });
            let canvas = Canvas::new(&doc).unwrap();
            let out = canvas.export(&doc, &fonts).unwrap();
            let (r, _, _) = out.pixel(10, 10);
            let dark = r < 64;
            assert_eq!(dark, want_center_dark, "{kind:?} filled={filled} 가운데 r={r}");
        }
    }

    /// 반투명한 색이 결과물에 실제로 반투명하게 들어가야 한다.
    ///
    /// 색을 고르는 곳부터 내보내는 곳까지 알파가 한 군데라도 떨어지면
    /// "투명도를 줬는데 결과는 불투명"이 된다. 눈으로는 알아채기 어려워
    /// 숫자로 못 박는다.
    #[test]
    fn alpha_actually_blends_into_the_export() {
        let Some(fonts) = qc_core::render::FontSet::load() else { return };

        // 흰 바탕에 50% 검정 사각형을 덮으면 가운데가 중간 회색이어야 한다.
        let mut white = CpuImage::new(20, 20);
        for y in 0..20 {
            for px in white.row_mut(y).chunks_exact_mut(4) {
                px.copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let mut doc = Document::new(white);
        doc.add_shape(Shape {
            kind: ShapeKind::Rectangle,
            p0: Point::new(2.0, 2.0),
            p1: Point::new(18.0, 18.0),
            color: [0, 0, 0, 128],
            filled: true,
            ..Default::default()
        });
        let canvas = Canvas::new(&doc).unwrap();
        let out = canvas.export(&doc, &fonts).unwrap();

        let (r, g, b) = out.pixel(10, 10);
        assert!(
            (100..=155).contains(&r) && r == g && g == b,
            "50% 검정을 흰 바탕에 덮으면 중간 회색이어야 하는데 ({r},{g},{b})"
        );

        // 완전히 불투명하면 그대로 검정이어야 한다 — 알파가 거꾸로 붙지 않았는지.
        let mut doc2 = Document::new(out.clone());
        doc2.add_shape(Shape {
            kind: ShapeKind::Rectangle,
            p0: Point::new(2.0, 2.0),
            p1: Point::new(18.0, 18.0),
            color: [0, 0, 0, 255],
            filled: true,
            ..Default::default()
        });
        let canvas2 = Canvas::new(&doc2).unwrap();
        let out2 = canvas2.export(&doc2, &fonts).unwrap();
        assert_eq!(out2.pixel(10, 10), (0, 0, 0));
    }

    /// 도형을 그리는 경로 전체가 빈 문서·0 크기에서도 버텨야 한다.
    #[test]
    fn draws_every_shape_kind_at_zero_size() {
        let doc = Document::new(CpuImage::new(8, 8));
        let canvas = Canvas::new(&doc).unwrap();
        let fonts = match qc_core::render::FontSet::load() {
            Some(f) => f,
            None => return, // 글꼴 없는 환경에서는 건너뛴다
        };
        let mut pm = Pixmap::new(64, 64).unwrap();
        let view = ViewState::default();

        for kind in [
            ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Line, ShapeKind::Arrow,
            ShapeKind::Pen, ShapeKind::Highlighter, ShapeKind::Text, ShapeKind::Number,
            ShapeKind::Mosaic, ShapeKind::Blur,
        ] {
            let shape = Shape {
                kind,
                p0: Point::new(4.0, 4.0),
                p1: Point::new(4.0, 4.0),
                points: vec![Point::new(4.0, 4.0)],
                text: "가".into(),
                number: 1,
                ..Default::default()
            };
            canvas.draw_shape(&mut pm, &shape, &view, (0.0, 0.0), &fonts);
        }
    }
}

//! 주석 모델과 Undo. Windows 판의 Document 자리.
//!
//! ## 종류별 클래스를 두지 않은 이유
//!
//! 주석을 `Shape` 한 구조체로 합쳤다. Undo 때문이다 — 아래 `DocState`를
//! 통째로 복사해 스냅샷을 쌓는 방식이라 값 타입이어야 하고, 주석 수는 많아야
//! 수십 개라 구조체가 조금 뚱뚱한 건 문제가 되지 않는다. 종류마다 타입을
//! 나누면 복제 코드를 직접 써야 하고 거기서 버그가 난다.
//!
//! ## 비파괴 편집
//!
//! 배경 이미지는 캡처 결과 그대로 두고 **절대 고치지 않는다.** 모자이크조차
//! 원본에서 샘플링해 그릴 뿐이라, 지웠다가 되돌려도 화질이 상하지 않는다.

use qc_core::image::{CpuImage, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Number,
    Mosaic,
    Blur,
}

impl ShapeKind {
    /// 아래 그림을 가리는 종류인지. 이것들은 색·굵기 대신 블록 크기를 쓴다.
    pub fn is_mask(self) -> bool {
        matches!(self, ShapeKind::Mosaic | ShapeKind::Blur)
    }
    /// 점 목록으로 이루어진 종류인지.
    pub fn is_stroke(self) -> bool {
        matches!(self, ShapeKind::Pen | ShapeKind::Highlighter)
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
    pub fn dist(&self, o: Point) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

/// 주석 하나. 좌표는 전부 **이미지 좌표**다 (줌·스크롤과 무관).
#[derive(Clone, Debug)]
pub struct Shape {
    pub kind: ShapeKind,
    /// 사각형·타원·마스킹·텍스트·번호: p0/p1이 경계 상자.
    /// 직선·화살표: p0에서 p1로.
    pub p0: Point,
    pub p1: Point,
    /// 펜·형광펜의 자취.
    pub points: Vec<Point>,
    pub color: [u8; 4],
    pub thickness: f32,
    pub font_size: f32,
    pub filled: bool,
    pub text: String,
    pub number: i32,
    /// 모자이크 블록 크기(이미지 픽셀).
    pub block: u32,
    /// 자취를 얼마나 펴서 그릴지 (0.0~1.0).
    ///
    /// 점 목록 자체는 건드리지 않고 **그릴 때만** 적용한다. 그래야 값을
    /// 올렸다 내려도 원래 자취가 그대로 남는다 — 한 번 버린 점은 되돌릴 수
    /// 없다. 도형마다 따로 들고 있으므로 툴바의 값을 바꿔도 이미 그린 선은
    /// 그대로다.
    pub smoothing: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Shape {
            kind: ShapeKind::Rectangle,
            p0: Point::default(),
            p1: Point::default(),
            points: Vec::new(),
            color: [0xFF, 0x3B, 0x30, 0xFF],
            thickness: 3.0,
            font_size: 20.0,
            filled: false,
            text: String::new(),
            number: 0,
            block: 12,
            smoothing: 0.35,
        }
    }
}

impl Shape {
    /// 축 정렬 경계 상자. 선 굵기를 감안해 조금 넓힌다.
    pub fn bounds(&self) -> Rect {
        let pad = (self.thickness * 0.5 + 2.0).ceil() as i32;
        if self.kind.is_stroke() {
            if self.points.is_empty() {
                return Rect::default();
            }
            let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in &self.points {
                l = l.min(p.x);
                t = t.min(p.y);
                r = r.max(p.x);
                b = b.max(p.y);
            }
            return Rect::new(l as i32 - pad, t as i32 - pad, r.ceil() as i32 + pad, b.ceil() as i32 + pad);
        }
        if self.kind == ShapeKind::Number {
            let r = self.number_radius();
            return Rect::new(
                (self.p0.x - r) as i32 - 2,
                (self.p0.y - r) as i32 - 2,
                (self.p0.x + r).ceil() as i32 + 2,
                (self.p0.y + r).ceil() as i32 + 2,
            );
        }
        Rect::new(
            self.p0.x.min(self.p1.x) as i32 - pad,
            self.p0.y.min(self.p1.y) as i32 - pad,
            self.p0.x.max(self.p1.x).ceil() as i32 + pad,
            self.p0.y.max(self.p1.y).ceil() as i32 + pad,
        )
    }

    pub fn number_radius(&self) -> f32 {
        self.font_size * 0.95
    }

    /// 이 점이 도형을 집었다고 볼 수 있는지. `tol`은 이미지 좌표 단위.
    pub fn hit_test(&self, p: Point, tol: f32) -> bool {
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow => point_segment_dist(p, self.p0, self.p1) <= tol + self.thickness,
            ShapeKind::Pen | ShapeKind::Highlighter => self
                .points
                .windows(2)
                .any(|w| point_segment_dist(p, w[0], w[1]) <= tol + self.thickness),
            ShapeKind::Number => p.dist(self.p0) <= self.number_radius() + tol,
            ShapeKind::Ellipse => {
                let b = self.bounds();
                let (cx, cy) = ((b.left + b.right) as f32 / 2.0, (b.top + b.bottom) as f32 / 2.0);
                let (rx, ry) = (b.width() as f32 / 2.0, b.height() as f32 / 2.0);
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let d = ((p.x - cx) / rx).powi(2) + ((p.y - cy) / ry).powi(2);
                if self.filled {
                    d <= 1.0
                } else {
                    // 테두리만 그린 타원은 선 근처만 잡는다. 가운데를 눌러도
                    // 잡히면 그 아래 도형을 영영 고를 수 없다.
                    let inner = ((p.x - cx) / (rx - tol - self.thickness).max(1.0)).powi(2)
                        + ((p.y - cy) / (ry - tol - self.thickness).max(1.0)).powi(2);
                    d <= 1.2 && inner >= 1.0
                }
            }
            _ => {
                let b = self.bounds();
                let inside = b.contains(p.x as i32, p.y as i32);
                if self.filled || self.kind.is_mask() || self.kind == ShapeKind::Text {
                    inside
                } else {
                    // 테두리 근처만.
                    let inner = Rect::new(
                        b.left + (tol + self.thickness) as i32,
                        b.top + (tol + self.thickness) as i32,
                        b.right - (tol + self.thickness) as i32,
                        b.bottom - (tol + self.thickness) as i32,
                    );
                    inside && !inner.contains(p.x as i32, p.y as i32)
                }
            }
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.p0.x += dx;
        self.p0.y += dy;
        self.p1.x += dx;
        self.p1.y += dy;
        for p in &mut self.points {
            p.x += dx;
            p.y += dy;
        }
    }

    /// 만드는 중 드래그로 끝점을 갱신한다.
    pub fn set_drag_end(&mut self, p: Point) {
        if self.kind.is_stroke() {
            // 같은 자리를 여러 번 넣지 않는다. 가만히 있는 동안에도 이동
            // 이벤트가 오므로 그대로 쌓으면 점이 수천 개가 된다.
            if self.points.last().map(|l| l.dist(p) >= 1.0).unwrap_or(true) {
                self.points.push(p);
            }
            self.p1 = p;
        } else {
            self.p1 = p;
        }
    }

    // --- 크기 조절 핸들 ---
    //
    // 선·화살표는 양 끝 2개, 나머지는 네 모서리 4개다. 번호 스티커는
    // 모서리를 끌면 글자 크기가 바뀐다 (원이라 가로세로를 따로 줄 수 없다).

    pub fn handle_count(&self) -> usize {
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow => 2,
            ShapeKind::Number => 1,
            _ => 4,
        }
    }

    pub fn handle_point(&self, i: usize) -> Point {
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow => {
                if i == 0 { self.p0 } else { self.p1 }
            }
            ShapeKind::Number => {
                let r = self.number_radius();
                Point::new(self.p0.x + r * 0.71, self.p0.y + r * 0.71)
            }
            _ => {
                let b = self.bounds();
                let pad = (self.thickness * 0.5 + 2.0).ceil() as i32;
                let (l, t) = ((b.left + pad) as f32, (b.top + pad) as f32);
                let (r, bo) = ((b.right - pad) as f32, (b.bottom - pad) as f32);
                match i {
                    0 => Point::new(l, t),
                    1 => Point::new(r, t),
                    2 => Point::new(l, bo),
                    _ => Point::new(r, bo),
                }
            }
        }
    }

    pub fn drag_handle(&mut self, i: usize, p: Point) {
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow => {
                if i == 0 {
                    self.p0 = p;
                } else {
                    self.p1 = p;
                }
            }
            ShapeKind::Number => {
                // 모서리를 끌면 글자 크기가 바뀐다.
                let d = p.dist(self.p0) / 0.71;
                self.font_size = (d / 0.95).clamp(10.0, 160.0);
            }
            ShapeKind::Pen | ShapeKind::Highlighter => {
                // 자취는 통째로 비례해서 늘린다. 점을 하나씩 끌 수는 없다.
                let b = self.bounds();
                let (cx, cy) = (b.left as f32, b.top as f32);
                let (w0, h0) = (b.width().max(1) as f32, b.height().max(1) as f32);
                let sx = ((p.x - cx) / w0).clamp(0.05, 20.0);
                let sy = ((p.y - cy) / h0).clamp(0.05, 20.0);
                for q in &mut self.points {
                    q.x = cx + (q.x - cx) * sx;
                    q.y = cy + (q.y - cy) * sy;
                }
            }
            _ => {
                let (mut l, mut t) = (self.p0.x.min(self.p1.x), self.p0.y.min(self.p1.y));
                let (mut r, mut b) = (self.p0.x.max(self.p1.x), self.p0.y.max(self.p1.y));
                match i {
                    0 => { l = p.x; t = p.y; }
                    1 => { r = p.x; t = p.y; }
                    2 => { l = p.x; b = p.y; }
                    _ => { r = p.x; b = p.y; }
                }
                self.p0 = Point::new(l, t);
                self.p1 = Point::new(r, b);
            }
        }
    }
}

fn point_segment_dist(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0001 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.dist(Point::new(a.x + t * dx, a.y + t * dy))
}

/// 한 시점의 문서 상태 전체. Undo는 이걸 통째로 쌓는다.
#[derive(Clone, Default, Debug)]
pub struct DocState {
    pub shapes: Vec<Shape>,
    /// 비어 있으면 자르지 않음 (이미지 좌표).
    pub crop: Rect,
    /// 0 / 90 / 180 / 270 (시계방향).
    pub rotation: i32,
}

pub struct Document {
    image: CpuImage,
    state: DocState,
    undo: Vec<DocState>,
    redo: Vec<DocState>,
    dirty: bool,
    interactive: bool,
}

/// 스냅샷이 무한정 쌓이지 않게 상한을 둔다. 주석 수십 개짜리 상태라 개당
/// 수 KB 수준이지만 펜 자취가 길면 커질 수 있다.
const MAX_UNDO: usize = 100;

impl Document {
    pub fn new(image: CpuImage) -> Document {
        Document {
            image,
            state: DocState::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            interactive: false,
        }
    }

    pub fn image(&self) -> &CpuImage { &self.image }
    pub fn width(&self) -> u32 { self.image.width }
    pub fn height(&self) -> u32 { self.image.height }
    pub fn shapes(&self) -> &[Shape] { &self.state.shapes }
    pub fn crop(&self) -> Rect { self.state.crop }
    pub fn rotation(&self) -> i32 { self.state.rotation }
    pub fn dirty(&self) -> bool { self.dirty }
    pub fn mark_clean(&mut self) { self.dirty = false; }

    fn push_undo(&mut self) {
        if self.interactive {
            return; // 드래그 한 동작은 스냅샷 하나로 묶는다
        }
        self.undo.push(self.state.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    pub fn add_shape(&mut self, shape: Shape) {
        self.push_undo();
        self.state.shapes.push(shape);
        self.dirty = true;
    }

    pub fn replace_shape(&mut self, i: usize, shape: Shape) {
        if i >= self.state.shapes.len() {
            return;
        }
        self.push_undo();
        self.state.shapes[i] = shape;
        self.dirty = true;
    }

    pub fn remove_shape(&mut self, i: usize) {
        if i >= self.state.shapes.len() {
            return;
        }
        self.push_undo();
        self.state.shapes.remove(i);
        self.dirty = true;
    }

    pub fn set_crop(&mut self, crop: Rect) {
        self.push_undo();
        self.state.crop = crop;
        self.dirty = true;
    }

    pub fn rotate(&mut self, delta: i32) {
        self.push_undo();
        self.state.rotation = (self.state.rotation + delta).rem_euclid(360);
        self.dirty = true;
    }

    /// 드래그처럼 한 동작이 여러 번 갱신될 때: 시작할 때 한 번만 스냅샷을
    /// 남기고 이후 갱신은 스냅샷 없이 덮어쓴다.
    pub fn begin_interactive(&mut self) {
        if self.interactive {
            return;
        }
        self.undo.push(self.state.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.interactive = true;
    }

    pub fn update_interactive(&mut self, i: usize, shape: Shape) {
        if i < self.state.shapes.len() {
            self.state.shapes[i] = shape;
            self.dirty = true;
        }
    }

    pub fn end_interactive(&mut self) {
        self.interactive = false;
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.state, prev));
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.state, next));
        self.dirty = true;
        true
    }

    /// 위에 있는 것부터 검사해 맞는 주석의 번호를 돌려준다.
    pub fn hit_test(&self, p: Point, tol: f32) -> Option<usize> {
        (0..self.state.shapes.len())
            .rev()
            .find(|&i| self.state.shapes[i].hit_test(p, tol))
    }

    /// 다음 번호 스티커에 쓸 숫자.
    pub fn next_number(&self) -> i32 {
        self.state
            .shapes
            .iter()
            .filter(|s| s.kind == ShapeKind::Number)
            .map(|s| s.number)
            .max()
            .unwrap_or(0)
            + 1
    }
}

/// 자취를 펴서 그리기 위한 점 목록을 만든다.
///
/// 두 단계다. **이동 평균**이 잔떨림을 없애고, **RDP 솎기**가 큰 흐름 자체를
/// 편다. 둘이 서로 다른 것을 지워서, 하나만 써서는 양쪽 끝이 다 나오지 않는다
/// — 평균만 쓰면 크게 휜 선이 그대로 남고, 솎기만 쓰면 잔떨림이 각진 꺾임으로
/// 남는다.
pub fn smooth_points(points: &[Point], amount: f32) -> Vec<Point> {
    if points.len() < 3 || amount <= 0.01 {
        return points.to_vec();
    }
    let a = amount.clamp(0.0, 1.0);

    // 1단계: 이동 평균. 창 크기를 1~9로 키운다.
    let window = (1.0 + a * 8.0).round() as usize;
    let half = window / 2;
    let mut averaged = Vec::with_capacity(points.len());
    for i in 0..points.len() {
        let lo = i.saturating_sub(half);
        let hi = (i + half + 1).min(points.len());
        let n = (hi - lo) as f32;
        let (mut sx, mut sy) = (0.0, 0.0);
        for p in &points[lo..hi] {
            sx += p.x;
            sy += p.y;
        }
        averaged.push(Point::new(sx / n, sy / n));
    }
    // 양 끝은 평균 때문에 안쪽으로 당겨진다. 원래 자리로 돌려놓는다 —
    // 선을 그은 시작점과 끝점이 어긋나면 손이 간 자리와 달라 보인다.
    if let (Some(f), Some(l)) = (points.first(), points.last()) {
        averaged[0] = *f;
        let n = averaged.len() - 1;
        averaged[n] = *l;
    }

    // 2단계: RDP 솎기. 허용 오차를 0.5~6px로 키운다.
    let epsilon = 0.5 + a * 5.5;
    rdp(&averaged, epsilon)
}

/// Ramer–Douglas–Peucker. 선의 모양을 유지하면서 점을 솎는다.
fn rdp(points: &[Point], epsilon: f32) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let first = points[0];
    let last = points[points.len() - 1];
    let mut max_d = 0.0;
    let mut index = 0;
    for (i, p) in points.iter().enumerate().take(points.len() - 1).skip(1) {
        let d = point_segment_dist(*p, first, last);
        if d > max_d {
            max_d = d;
            index = i;
        }
    }
    if max_d > epsilon {
        let mut left = rdp(&points[..=index], epsilon);
        let right = rdp(&points[index..], epsilon);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![first, last]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_roundtrip() {
        let mut doc = Document::new(CpuImage::new(100, 100));
        doc.add_shape(Shape { kind: ShapeKind::Rectangle, ..Default::default() });
        assert_eq!(doc.shapes().len(), 1);
        assert!(doc.undo());
        assert_eq!(doc.shapes().len(), 0);
        assert!(doc.redo());
        assert_eq!(doc.shapes().len(), 1);
    }

    #[test]
    fn interactive_collapses_to_one_snapshot() {
        let mut doc = Document::new(CpuImage::new(100, 100));
        doc.add_shape(Shape::default());
        doc.begin_interactive();
        for i in 0..10 {
            let mut s = doc.shapes()[0].clone();
            s.p1 = Point::new(i as f32, i as f32);
            doc.update_interactive(0, s);
        }
        doc.end_interactive();
        doc.undo();
        // 드래그 전 상태로 한 번에 돌아간다.
        assert_eq!(doc.shapes()[0].p1, Point::new(0.0, 0.0));
    }

    #[test]
    fn smoothing_keeps_endpoints() {
        let pts: Vec<Point> = (0..20).map(|i| Point::new(i as f32, (i % 3) as f32)).collect();
        let out = smooth_points(&pts, 0.8);
        assert_eq!(out.first(), pts.first());
        assert_eq!(out.last(), pts.last());
        assert!(out.len() <= pts.len());
    }

    #[test]
    fn numbers_increment() {
        let mut doc = Document::new(CpuImage::new(10, 10));
        assert_eq!(doc.next_number(), 1);
        doc.add_shape(Shape { kind: ShapeKind::Number, number: 1, ..Default::default() });
        assert_eq!(doc.next_number(), 2);
    }
}

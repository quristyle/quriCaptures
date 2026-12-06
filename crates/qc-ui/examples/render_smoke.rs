//! 렌더러·글꼴·창 생성이 실제로 동작하는지 눈으로 확인하는 데모.
//! `cargo run -p qc-ui --example render_smoke -- [--shot 파일]`
use qc_core::image::Rect;
use qc_core::render::{font::FontSet, pixels, theme, widgets as w};
use qc_ui::x11::{window, Surface, X11, X11WindowKind as WindowKind, X11WindowOptions as WindowOptions};
use tiny_skia::Color;
use x11rb::connection::Connection;
use x11rb::protocol::Event;

fn main() {
    qc_core::common::logger::Logger::init("smoke");
    qc_core::common::logger::Logger::set_stderr(true);
    let shot: Option<String> = std::env::args().skip(1).skip_while(|a| a != "--shot").nth(1);

    let x11 = X11::connect().expect("X11");
    let fonts = FontSet::load().expect("글꼴");
    let rect = Rect::from_xywh(120, 120, 560, 360);
    let win = window::create(&x11, WindowOptions::new(WindowKind::Normal, rect, "quriCapture 렌더 확인")).unwrap();
    window::map(&x11, win);
    let mut s = Surface::new(x11.clone(), win, 560, 360).unwrap();

    draw(&mut s, &fonts);
    s.present_all();

    if let Some(path) = shot {
        let img = pixels::pixmap_to_image(&s.pixmap);
        qc_core::io::image_encoder::encode_to_file(
            &img, std::path::Path::new(&path), qc_core::io::ImageFormat::Png, 95).unwrap();
        println!("저장: {path}");
        return;
    }
    loop {
        match x11.conn.wait_for_event() {
            Ok(Event::Expose(_)) => s.present_all(),
            Ok(Event::KeyPress(_)) | Ok(Event::ButtonPress(_)) => break,
            Ok(Event::ClientMessage(_)) => break,
            Err(_) => break,
            _ => {}
        }
    }
}

fn draw(s: &mut Surface, fonts: &FontSet) {
    let pm = &mut s.pixmap;
    pm.fill(theme::bg());
    fonts.draw_top_left(pm, "quriCapture — 렌더러 확인", 20.0, 16.0, theme::font_size_large(), true, theme::text());
    fonts.draw_top_left(pm, "한글 · English · 漢字 · 123 ×÷…", 20.0, 44.0, theme::font_size(), false, theme::text_dim());

    w::button(pm, fonts, w::rect(20.0, 80.0, 110.0, 32.0), "보통", w::State::Normal, &Default::default());
    w::button(pm, fonts, w::rect(140.0, 80.0, 110.0, 32.0), "올림", w::State::Hover, &Default::default());
    w::button(pm, fonts, w::rect(260.0, 80.0, 110.0, 32.0), "저장",
        w::State::Normal, &w::ButtonStyle { accent: true, ..Default::default() });
    w::button(pm, fonts, w::rect(380.0, 80.0, 110.0, 32.0), "지우기",
        w::State::Normal, &w::ButtonStyle { danger: true, ..Default::default() });

    w::checkbox(pm, fonts, w::rect(20.0, 126.0, 220.0, 24.0), "클립보드로 복사", true, w::State::Normal);
    w::checkbox(pm, fonts, w::rect(260.0, 126.0, 220.0, 24.0), "커서 포함", false, w::State::Normal);

    w::text_field(pm, fonts, w::rect(20.0, 162.0, 300.0, 32.0), "~/Pictures/quriCapture", "", true, Some(8));
    w::combo(pm, fonts, w::rect(330.0, 162.0, 160.0, 32.0), "PNG", w::State::Normal, false);

    w::slider(pm, w::rect(20.0, 212.0, 230.0, 24.0), 0.35, w::State::Normal);
    fonts.draw_top_left(pm, "자유선 다듬기 35", 262.0, 216.0, theme::font_size(), false, theme::text_dim());

    for (i, c) in theme::swatches().iter().enumerate() {
        w::swatch(pm, w::rect(20.0 + i as f32 * 30.0, 250.0, 26.0, 26.0), *c, i == 0, i == 3);
    }
    for (i, t) in theme::THICKNESSES.iter().enumerate() {
        w::thickness_swatch(pm, w::rect(280.0 + i as f32 * 30.0, 250.0, 26.0, 26.0), *t, i == 2, false);
    }

    w::separator(pm, 20.0, 540.0, 290.0);
    // 생긴 것을 보는 그림이니 반지름도 진짜를 따른다 — 8.0 을 박아 두면 여기만
    // 둥근 패널이 나와 실제 창과 다르게 보인다.
    w::drop_shadow(pm, w::rect(20.0, 302.0, 200.0, 40.0), theme::radius(), 7.0);
    w::fill_rounded(pm, w::rect(20.0, 302.0, 200.0, 40.0), theme::radius(), theme::bg_raised());
    fonts.draw_top_left(pm, "그림자 + 패널", 34.0, 313.0, theme::font_size(), false, theme::text());
    w::tooltip(pm, fonts, 250.0, 310.0, "툴팁: 영역 선택  Super+Shift+S");
    let _ = Color::BLACK;
}

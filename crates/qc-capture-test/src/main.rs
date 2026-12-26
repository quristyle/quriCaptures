//! 캡처 코어 검증 CLI.
//!
//! 사람 눈 없이 "캡처가 제대로 됐는지"를 판정하려고 만들었다. 찍은 뒤
//! **평균 밝기 · 완전한 검정 비율 · 색 다양성**을 같이 뱉는다. 검정 100%가
//! 나오면 그 백엔드로는 그 화면을 못 잡은 것이므로 바로 알 수 있다.
//!
//! GUI 없이 도는 유일한 프로그램이라, 캡처 코어만 떼어 재는 자리이기도 하다.

use std::path::PathBuf;
use std::process::ExitCode;

use qc_core::image::{BackendKind, Rect};
use qc_capture::{Capture, CaptureOptions, CaptureTarget, WindowHandle};
#[cfg(unix)]
use qc_ui::x11::X11;
use qc_core::common::logger::{Level, Logger};
use qc_core::io::{image_encoder, ImageFormat};

const USAGE: &str = "\
qc-capture-test — quriCapture 캡처 코어 검증 도구

사용법:
  qc-capture-test --list                         모니터 / 창 / 백엔드 목록
  qc-capture-test --all [--out FILE]             전체 화면 (모든 모니터 합성)
  qc-capture-test --monitor N [--repeat K]       모니터 하나, K회 반복 측정
  qc-capture-test --region X,Y,W,H               화면 좌표의 영역
  qc-capture-test --foreground                   지금 활성 창
  qc-capture-test --window \"제목조각\"             제목/클래스로 창 찾기
  qc-capture-test --window-id 0x1234567          창 id로 직접

옵션:
  --out FILE        결과를 파일로 (확장자로 형식을 정한다. 기본: 저장 안 함)
  --backend NAME    백엔드를 못 박는다
                    X11      shm | getimage | composite
                    Windows  wgc | dxgi | gdi
  --cursor          커서를 이미지에 포함한다
  --repeat K        K회 반복해 평균/최소/최대를 낸다
  --verbose         내부 구간 계측을 함께 출력한다
  --help            이 도움말

진단용:
  --doctor                 안 될 때 한 번에 확인한다 (세션 · 트레이 · 단축키)
  --mods [--release]       지금 눌려 있는 수식 키를 보여 준다 (--release면 풀어 준다)
  --grab-test COMBO        그 조합을 직접 잡고 들어오는 이벤트를 찍는다
                           (잡은 뒤 그 조합을 직접 눌러 보면 된다)
  --watch-keys             루트 창에 오는 키 이벤트를 받아 본다

설치용:
  --write-icon SIZE FILE   그 크기의 아이콘을 PNG로 쓴다 (install.sh가 쓴다)
";

struct Args {
    list: bool,
    target: Option<CaptureTarget>,
    window_title: Option<String>,
    out: Option<PathBuf>,
    backend: Option<BackendKind>,
    cursor: bool,
    repeat: u32,
    verbose: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        list: false,
        target: None,
        window_title: None,
        out: None,
        backend: None,
        cursor: false,
        repeat: 1,
        verbose: false,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        let mut next = |what: &str| -> Result<String, String> {
            i += 1;
            argv.get(i).cloned().ok_or_else(|| format!("{what} 뒤에 값이 없습니다"))
        };
        match arg {
            "--help" | "-h" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "--list" => a.list = true,
            "--all" => a.target = Some(CaptureTarget::Virtual),
            "--monitor" => {
                let v = next("--monitor")?;
                let n: usize = v.parse().map_err(|_| format!("모니터 번호가 숫자가 아닙니다: {v}"))?;
                a.target = Some(CaptureTarget::Monitor(n));
            }
            "--region" => {
                let v = next("--region")?;
                let nums: Vec<i32> = v
                    .split(',')
                    .map(|s| s.trim().parse::<i32>().map_err(|_| format!("좌표가 숫자가 아닙니다: {s}")))
                    .collect::<Result<_, _>>()?;
                if nums.len() != 4 {
                    return Err("--region은 X,Y,W,H 네 개가 필요합니다".into());
                }
                a.target = Some(CaptureTarget::Region(Rect::from_xywh(nums[0], nums[1], nums[2], nums[3])));
            }
            "--foreground" | "--active" => a.target = Some(CaptureTarget::Window(WindowHandle(0))),
            "--window" => {
                a.window_title = Some(next("--window")?);
            }
            "--window-id" => {
                let v = next("--window-id")?;
                let id = if let Some(hex) = v.strip_prefix("0x") {
                    u32::from_str_radix(hex, 16)
                } else {
                    v.parse()
                }
                .map_err(|_| format!("창 id를 해석하지 못했습니다: {v}"))?;
                a.target = Some(CaptureTarget::Window(WindowHandle(id as u64)));
            }
            "--out" | "-o" => a.out = Some(PathBuf::from(next("--out")?)),
            "--backend" => {
                let v = next("--backend")?;
                a.backend = Some(match v.to_ascii_lowercase().as_str() {
                    "shm" | "mit-shm" => BackendKind::Shm,
                    "getimage" | "xgetimage" => BackendKind::GetImage,
                    "composite" | "xcomposite" => BackendKind::Composite,
                    "wgc" => BackendKind::Wgc,
                    "dxgi" | "dupl" => BackendKind::DxgiDupl,
                    "gdi" | "bitblt" => BackendKind::Gdi,
                    other => return Err(format!("모르는 백엔드입니다: {other}")),
                });
            }
            "--cursor" => a.cursor = true,
            "--repeat" => {
                let v = next("--repeat")?;
                a.repeat = v.parse().map_err(|_| format!("반복 횟수가 숫자가 아닙니다: {v}"))?;
            }
            "--verbose" | "-v" => a.verbose = true,
            other => return Err(format!("모르는 옵션입니다: {other}")),
        }
        i += 1;
    }
    Ok(a)
}

fn main() -> ExitCode {
    Logger::init("captest");

    let argv: Vec<String> = std::env::args().skip(1).collect();

    // 진단용 곁다리.
    if argv.first().map(|s| s == "--watch-keys").unwrap_or(false) {
        return watch_keys();
    }
    if argv.first().map(|s| s == "--doctor").unwrap_or(false) {
        return doctor();
    }
    if argv.first().map(|s| s == "--mods").unwrap_or(false) {
        return show_modifiers(argv.iter().any(|a| a == "--release"));
    }
    if argv.first().map(|s| s == "--grab-test").unwrap_or(false) {
        return grab_test(argv.get(1).map(String::as_str).unwrap_or(""));
    }

    // 설치 스크립트용 곁다리. 아이콘을 코드로 그리므로 테마에 넣을 PNG도
    // 여기서 뽑는다 — 바이너리 말고 따로 들고 다닐 그림 파일이 없다.
    if argv.first().map(|s| s == "--write-icon").unwrap_or(false) {
        let size: u32 = argv.get(1).and_then(|s| s.parse().ok()).unwrap_or(48);
        let Some(path) = argv.get(2) else {
            eprintln!("--write-icon SIZE FILE");
            return ExitCode::from(2);
        };
        return match qc_core::app::icon::png(size)
            .and_then(|b| image_encoder::write_atomic(std::path::Path::new(path), &b))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("아이콘을 쓰지 못했습니다: {e}");
                ExitCode::FAILURE
            }
        };
    }
    Logger::set_stderr(true);

    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if args.verbose {
        Logger::set_min_level(Level::Debug);
    }

    // 캡처 엔진은 창 층이 쥔 연결 위에 올라앉는다 (`qc_capture` 머리말).
    let ui = match qc_ui::Ui::new() {
        Ok(u) => u,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut service = match Capture::new(&ui) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };

    if args.list {
        print_list(&service);
        if args.target.is_none() && args.window_title.is_none() {
            return ExitCode::SUCCESS;
        }
    }

    // 창을 제목으로 찾는 경우는 여기서 대상이 정해진다.
    let target = match (&args.window_title, args.target) {
        (Some(title), _) => match service.find_by_title(title) {
            Some(info) => {
                println!("창을 찾았습니다: {}", info.label());
                CaptureTarget::Window(info.window)
            }
            None => {
                eprintln!("'{title}'에 맞는 창이 없습니다. --list로 확인하세요.");
                return ExitCode::FAILURE;
            }
        },
        (None, Some(CaptureTarget::Window(WindowHandle(0)))) => {
            match service.active_or_pointer_window(&[]) {
                Some(info) => {
                    println!("활성 창: {}", info.label());
                    CaptureTarget::Window(info.window)
                }
                None => {
                    eprintln!("활성 창을 찾지 못했습니다.");
                    return ExitCode::FAILURE;
                }
            }
        }
        (None, Some(t)) => t,
        (None, None) => {
            if args.list {
                return ExitCode::SUCCESS;
            }
            eprintln!("무엇을 찍을지 정하지 않았습니다.\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let opts = CaptureOptions { include_cursor: args.cursor, force_backend: args.backend };

    let mut times = Vec::new();
    let mut last = None;
    for round in 0..args.repeat.max(1) {
        match service.capture(target, opts) {
            Ok(r) => {
                times.push(r.elapsed_ms);
                if args.verbose {
                    println!("  {:>2}회차 {:.2}ms — {}", round + 1, r.elapsed_ms, r.timings);
                }
                last = Some(r);
            }
            Err(e) => {
                eprintln!("캡처 실패: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    let Some(result) = last else {
        return ExitCode::FAILURE;
    };

    let stats = result.image.stats();
    println!();
    println!("대상      {}", result.rect);
    println!("백엔드    {}", result.backend.name());
    println!(
        "크기      {}×{} ({:.1} MB)",
        result.image.width,
        result.image.height,
        result.image.byte_len() as f64 / (1024.0 * 1024.0)
    );
    if times.len() > 1 {
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        let min = times.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = times.iter().cloned().fold(0.0, f64::max);
        println!("시간      평균 {avg:.2}ms / 최소 {min:.2}ms / 최대 {max:.2}ms ({}회)", times.len());
    } else {
        println!("시간      {:.2}ms — {}", result.elapsed_ms, result.timings);
    }
    println!("평균 밝기 {:.1} / 255", stats.mean_luma);
    println!("검정 비율 {:.2}%", stats.black_ratio * 100.0);
    println!("색 다양성 {}가지", stats.distinct_colors);

    if let Some(c) = &result.caveat {
        println!("참고      {c}");
    }

    // 사람 눈 없이 내리는 판정.
    let verdict = if stats.black_ratio > 0.999 {
        "❌ 전부 검정 — 이 백엔드로는 이 화면을 못 잡았습니다"
    } else if stats.distinct_colors <= 2 {
        "⚠️  색이 거의 없습니다 — 화면이 꺼져 있거나 단색일 수 있습니다"
    } else {
        "✅ 정상으로 보입니다"
    };
    println!("판정      {verdict}");

    if let Some(path) = &args.out {
        let format = image_encoder::decode_format_hint(path).unwrap_or(ImageFormat::Png);
        match image_encoder::encode_to_file(&result.image, path, format, 92) {
            Ok(()) => println!("저장      {} [{}]", path.display(), format.label()),
            Err(e) => {
                eprintln!("저장 실패: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    if stats.black_ratio > 0.999 {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn print_list(service: &Capture) {
    #[cfg(unix)]
    print_x11_details();

    println!();
    println!("백엔드 (좋은 순서)");
    for b in service.available_backends() {
        println!("  {}", b.name());
    }

    println!();
    println!("모니터");
    for m in service.monitors() {
        println!("  [{}] {:<10} {}  {:.0} DPI", m.index, m.name, m.rect, m.dpi());
    }

    println!();
    println!("창 (위에서 아래 순서, 최대 20개)");
    for w in service.visible_windows(&[]).into_iter().take(20) {
        println!("  0x{:08x} {:<28} {}", w.window.0, truncate(&w.class, 28), w.rect);
        if !w.title.is_empty() {
            println!("               {}", truncate(&w.title, 70));
        }
    }
    println!();
}

/// X 서버 쪽 자세한 사정. **진단에만 쓴다.**
///
/// 여기만은 중립 API 로 덮지 않는다 — 픽셀 배치와 확장 유무는 "무엇이 왜
/// 느린가" 를 알아내는 자리이고, 그 답이 OS 마다 전혀 다른 말로 나온다.
/// Windows 에서 같은 자리는 WGC·DXGI 를 쓸 수 있는지와 어댑터 이름이다.
#[cfg(unix)]
fn print_x11_details() {
    let Ok(x11) = X11::connect() else {
        println!("X 서버에 따로 물어보지 못했습니다");
        return;
    };
    println!("X 서버");
    println!("  화면        {}×{} 깊이 {}", x11.width, x11.height, x11.root_depth);
    println!(
        "  픽셀 배치   {}bpp R<<{} G<<{} B<<{}{}",
        x11.layout.bits_per_pixel,
        x11.layout.red_shift,
        x11.layout.green_shift,
        x11.layout.blue_shift,
        if x11.layout.is_plain_bgrx() { " (BGRX 빠른 경로)" } else { "" }
    );
    println!(
        "  확장        MIT-SHM={} XFIXES={} RANDR={} COMPOSITE={}",
        yn(x11.ext.shm),
        yn(x11.ext.xfixes),
        yn(x11.ext.randr),
        yn(x11.ext.composite)
    );
    println!(
        "  합성 관리자 {}",
        if qc_capture::x11_diag::compositor_running(&x11) { "돌고 있음" } else { "없음" }
    );
    if let Some((maj, min)) = qc_capture::x11_diag::randr_version(&x11) {
        println!("  RandR       {maj}.{min}");
    }
}

#[cfg(unix)]
fn yn(b: bool) -> &'static str { if b { "예" } else { "아니오" } }

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

#[cfg(unix)]
// ---------------------------------------------------------------------------
// 단축키 진단
//
// "등록은 됐다는데 눌러도 안 먹는다"가 X11 전역 단축키에서 제일 흔한 증상이다.
// 원인이 여러 갈래라(수식 비트 · 잠금 조합 · 다른 클라이언트의 선점 · 걸린
// 수식 키 · 세션이 화면에 안 올라와 있음) 눈으로는 가를 수 없어서 도구로 본다.
//
// ## 키를 흘려 넣는 길은 일부러 없앴다
//
// 처음에는 XTEST로 조합을 직접 주입해 확인했다. **그러다 세션을 먹통으로
// 만들었다.** Super를 주입했는데 떼기가 제대로 먹지 않아 눌린 채로 걸렸고,
// GNOME은 Super가 눌려 있으면 오버레이 처리를 위해 키보드를 통째로 잡는다 —
// 그 순간부터 모든 프로그램의 전역 단축키가 죽고 화면도 검게 읽히며,
// 재부팅 말고는 빠져나올 길이 없었다.
//
// 얻는 것(사람 손 없이 눌러 보기)보다 잃는 것(남의 세션을 잠금)이 훨씬 크다.
// 지금은 **푸는 쪽만** 남겼다 — `--mods --release`는 KeyRelease만 보내므로
// 누르지 않은 키를 떼는 셈이라 무해하고, 오히려 걸린 키에서 빠져나오는
// 길이 된다. 누르는 것은 사람이 직접 한다(`--grab-test`로 잡아 두고).
// ---------------------------------------------------------------------------

fn keycode_for(x11: &qc_ui::x11::SharedX11, keysym: u32) -> Option<u8> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    let setup = x11.conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let r = x11.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
    let per = r.keysyms_per_keycode as usize;
    r.keysyms
        .chunks(per)
        .position(|c| c.iter().take(2).any(|&s| s == keysym))
        .map(|i| min + i as u8)
}

#[cfg(unix)]
/// 루트 창에 오는 키 이벤트를 그대로 찍는다. 어떤 수식 비트가 실려 오는지
/// 눈으로 보려는 것 — 잠금 키가 섞이면 여기서 바로 드러난다.
fn watch_keys() -> ExitCode {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask};
    use x11rb::protocol::Event;

    let Ok(x11) = X11::connect() else { return ExitCode::FAILURE };
    let _ = x11.conn.change_window_attributes(
        x11.root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
    );
    let _ = x11.conn.flush();
    println!("루트 창의 키 이벤트를 지켜봅니다 (Ctrl+C로 끝냅니다)");
    loop {
        match x11.conn.wait_for_event() {
            Ok(Event::KeyPress(e)) => println!(
                "  KeyPress   keycode={} state=0x{:02X} event=0x{:x} root=0x{:x}",
                e.detail, u16::from(e.state), e.event, e.root
            ),
            Ok(Event::KeyRelease(e)) => println!(
                "  KeyRelease keycode={} state=0x{:02X}", e.detail, u16::from(e.state)
            ),
            Ok(_) => {}
            Err(_) => return ExitCode::FAILURE,
        }
    }
}

#[cfg(unix)]
/// 조합 하나를 직접 잡고 들어오는 이벤트를 전부 찍는다.
///
/// 앱의 이벤트 루프와 떼어 내 **잡기 자체가 동작하는가**만 본다. 여기서
/// 이벤트가 오면 문제는 앱 쪽이고, 여기서도 안 오면 잡기나 환경 쪽이다.
fn grab_test(text: &str) -> ExitCode {
    use qc_core::app::hotkey::{Hotkey, MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
    use x11rb::protocol::Event;

    let Some(hk) = Hotkey::parse(text).filter(|h| h.enabled()) else {
        eprintln!("조합을 해석하지 못했습니다: '{text}'");
        return ExitCode::from(2);
    };
    let Ok(x11) = X11::connect() else { return ExitCode::FAILURE };
    let Some(code) = keycode_for(&x11, hk.key) else {
        eprintln!("키를 찾지 못했습니다");
        return ExitCode::FAILURE;
    };

    let mut mods = 0u16;
    if hk.modifiers & MOD_SHIFT != 0 { mods |= 0x01; }
    if hk.modifiers & MOD_CTRL != 0 { mods |= 0x04; }
    if hk.modifiers & MOD_ALT != 0 { mods |= 0x08; }
    if hk.modifiers & MOD_SUPER != 0 { mods |= 0x40; }

    println!("{} → 키코드 {} · 수식 0x{:02X} 로 잡습니다", hk.format(), code, mods);
    let mut ok = 0;
    for extra in [0u16, 0x02, 0x10, 0x12] {
        match x11
            .conn
            .grab_key(true, x11.root, ModMask::from(mods | extra), code, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| e.to_string())
            .and_then(|c| c.check().map_err(|e| e.to_string()))
        {
            Ok(()) => { ok += 1; }
            Err(e) => println!("  0x{:02X} 실패: {e}", mods | extra),
        }
    }
    let _ = x11.conn.flush();
    // --active를 붙이면 키보드를 통째로 잡는다. 수동 잡기(passive grab)가
    // 안 되는 것인지, 키 주입 자체가 안 되는 것인지 가르는 데 쓴다.
    let active = std::env::args().any(|a| a == "--active");
    if active {
        match x11
            .conn
            .grab_keyboard(true, x11.root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(r) => println!("  키보드 능동 잡기: {:?}", r.status),
            None => println!("  키보드 능동 잡기 실패"),
        }
        let _ = x11.conn.flush();
    }
    println!("  {ok}/4 조합을 잡았습니다. 이제 이벤트를 기다립니다 (10초)");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut seen = 0;
    while std::time::Instant::now() < deadline {
        match x11.conn.poll_for_event() {
            Ok(Some(Event::KeyPress(e))) => {
                seen += 1;
                println!(
                    "  ✅ KeyPress keycode={} state=0x{:02X} event=0x{:x} root=0x{:x} same_screen={}",
                    e.detail, u16::from(e.state), e.event, e.root, e.same_screen
                );
            }
            Ok(Some(Event::KeyRelease(e))) => {
                println!("     KeyRelease keycode={} state=0x{:02X}", e.detail, u16::from(e.state));
            }
            Ok(Some(other)) => println!("     (다른 이벤트: {other:?})"),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(e) => {
                println!("  연결 오류: {e}");
                break;
            }
        }
    }
    if seen == 0 {
        println!("  ❌ 10초 동안 키 이벤트가 하나도 오지 않았습니다");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
/// 지금 눌려 있다고 서버가 믿는 수식 키를 보여 주고, 원하면 풀어 준다.
///
/// 수식 키 하나가 눌린 채로 걸리면 증상이 고약하다. GNOME에서 Super가
/// 걸리면 mutter가 오버레이 처리를 위해 키보드를 통째로 잡고, 그 동안
/// **모든 프로그램의 전역 단축키가 잠잠해진다.** 원인이 보이지 않아
/// "단축키가 갑자기 안 먹는다"로만 나타난다.
fn show_modifiers(release: bool) -> ExitCode {
    use qc_core::app::hotkey::keysym;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::protocol::xtest::ConnectionExt as _;

    let Ok(x11) = X11::connect() else { return ExitCode::FAILURE };
    let read = || -> u16 {
        x11.conn
            .query_pointer(x11.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| u16::from(r.mask))
            .unwrap_or(0)
    };
    let names: [(u16, &str); 8] = [
        (0x01, "Shift"), (0x02, "Lock(CapsLock)"), (0x04, "Control"), (0x08, "Mod1(Alt)"),
        (0x10, "Mod2(NumLock)"), (0x20, "Mod3"), (0x40, "Mod4(Super)"), (0x80, "Mod5"),
    ];
    let mask = read();
    println!("수식 상태 0x{mask:02X}");
    for (bit, name) in names {
        if mask & bit != 0 {
            println!("  눌림: {name}");
        }
    }
    // 깨끗한 키(Control)로 주입이 실제로 먹는지 먼저 본다. 이미 걸려 있는
    // 키로 재면 "원래 눌려 있던 것"과 구분이 안 된다.
    if let Some(ctrl) = keycode_for(&x11, keysym::CONTROL_L) {
        if mask & 0x04 == 0 {
            let _ = x11.conn.xtest_fake_input(2, ctrl, 0, x11.root, 0, 0, 0);
            let _ = x11.conn.flush();
            std::thread::sleep(std::time::Duration::from_millis(120));
            let down = read();
            let _ = x11.conn.xtest_fake_input(3, ctrl, 0, x11.root, 0, 0, 0);
            let _ = x11.conn.flush();
            std::thread::sleep(std::time::Duration::from_millis(120));
            let up = read();
            println!(
                "키 주입 확인: 누름 0x{down:02X} / 뗌 0x{up:02X} → {}",
                if down & 0x04 != 0 && up & 0x04 == 0 { "✅ 누름·뗌 모두 먹음" } else { "❌ 안 먹음" }
            );
        }
    }

    if !release {
        return ExitCode::SUCCESS;
    }

    // 다른 클라이언트가 키보드를 잡고 있으면 평범한 주입은 그쪽으로 가고
    // 서버의 수식 상태가 풀리지 않는다. XTestGrabControl로 "이 클라이언트의
    // 가짜 입력은 잡기를 무시한다"고 선언하면 뚫고 들어간다. 걸린 수식 키를
    // 푸는 유일한 길이다.
    if x11.conn.xtest_grab_control(true).is_ok() {
        let _ = x11.conn.flush();
        println!("  (잡기를 무시하도록 선언했습니다)");
    }

    // 걸린 키를 떼어 준다. 눌린 적 없는 키를 떼는 것은 무해하다.
    let stuck: &[(u16, u32)] = &[
        (0x01, keysym::SHIFT_L), (0x04, keysym::CONTROL_L),
        (0x08, keysym::ALT_L), (0x40, keysym::SUPER_L),
    ];
    for (bit, sym) in stuck {
        if mask & bit == 0 {
            continue;
        }
        for s in [*sym, sym + 1] { // _L과 _R 둘 다
            if let Some(code) = keycode_for(&x11, s) {
                let _ = x11.conn.xtest_fake_input(3, code, 0, x11.root, 0, 0, 0); // KeyRelease
            }
        }
    }
    let _ = x11.conn.flush();
    std::thread::sleep(std::time::Duration::from_millis(250));
    let after = read();
    let _ = x11.conn.xtest_grab_control(false);
    let _ = x11.conn.flush();
    println!("푼 뒤   0x{after:02X}");
    if after & !0x12 == 0 {
        println!("✅ 걸려 있던 수식 키를 풀었습니다");
        ExitCode::SUCCESS
    } else {
        println!("⚠ 아직 남아 있습니다 (물리적으로 눌려 있을 수 있습니다)");
        ExitCode::FAILURE
    }
}

#[cfg(unix)]
// ---------------------------------------------------------------------------
// --doctor : "안 되는데 왜 안 되는지" 한 번에 본다
//
// 전역 단축키와 트레이는 우리 코드만으로 되는 일이 아니다. 세션 종류,
// 세션이 화면에 올라와 있는지, 데스크톱이 트레이를 그려 주는지, 다른
// 클라이언트가 키보드를 잡고 있는지에 전부 걸린다. 그 각각을 따로 확인하게
// 하면 안 되므로 한 명령에 모은다.
// ---------------------------------------------------------------------------

fn doctor() -> ExitCode {
    use std::process::Command;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};

    let mut problems: Vec<String> = Vec::new();
    let ok = |b: bool| if b { "✅" } else { "❌" };

    println!("quriCapture 진단\n");

    // --- 1. 세션 ---
    println!("[세션]");
    let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let session = qc_core::app::session::current();
    let is_x11 = session == qc_core::app::session::Session::X11;
    println!("  {} 종류        {}", ok(is_x11), if session_type.is_empty() { "(모름)".into() } else { session_type.clone() });
    if !is_x11 {
        // 로그인 화면에서 X11 세션을 고르라는 안내는 **더 이상 어디서나
        // 통하지 않는다.** GNOME 이 Xorg 세션을 들어내서 우분투 26.04 에는
        // 그 항목 자체가 없다 — 있는지부터 보고 말한다.
        let xorg_available = std::fs::read_dir("/usr/share/xsessions")
            .map(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x == "desktop")))
            .unwrap_or(false);
        let how = if xorg_available {
            "로그인 화면의 톱니바퀴에서 X11 세션('Ubuntu on Xorg')을 고르세요"
        } else {
            "이 시스템에는 X11 세션이 설치되어 있지 않습니다(/usr/share/xsessions 가 비었습니다). \
             X11 세션이 있는 배포판에서 쓰거나, 창 단위 캡처만 쓰세요"
        };
        let what = if session_type.is_empty() {
            "종류를 알 수 없는 세션".to_string()
        } else {
            format!("{session_type} 세션")
        };
        problems.push(format!(
            "{what} 입니다. quriCapture는 X11 세션에서만 화면 전체를 읽습니다. {how}"
        ));
    }

    let active = Command::new("loginctl")
        .args(["show-session", "self", "-p", "Active", "--value"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let list = Command::new("loginctl").args(["list-sessions", "--no-legend"]).output().ok()?;
            let id = String::from_utf8_lossy(&list.stdout).split_whitespace().next()?.to_string();
            let o = Command::new("loginctl")
                .args(["show-session", &id, "-p", "Active", "--value"])
                .output()
                .ok()?;
            Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .unwrap_or_else(|| "모름".into());
    let session_active = active != "no";
    println!("  {} 화면에 올라와 있음  {active}", ok(session_active));
    if !session_active {
        problems.push(
            "이 세션이 지금 화면에 올라와 있지 않습니다(다른 VT나 다른 세션으로 전환된 상태). \
             그 동안에는 키 입력도 화면 읽기도 동작하지 않습니다. 데스크톱으로 돌아온 뒤 다시 확인하세요"
                .into(),
        );
    }

    let Ok(x11) = X11::connect() else {
        println!("\n  ❌ X 서버에 연결하지 못했습니다 ($DISPLAY를 확인하세요)");
        return ExitCode::FAILURE;
    };

    // 화면이 정말 보이는 상태인지 — 전부 검정이면 올라와 있지 않은 것이다.
    let Ok(ui) = qc_ui::Ui::new() else {
        println!("
  ❌ 창 층을 열지 못했습니다");
        return ExitCode::FAILURE;
    };
    let Ok(mut service) = Capture::new(&ui) else {
        println!("
  ❌ 캡처 엔진을 열지 못했습니다");
        return ExitCode::FAILURE;
    };
    let _ = &x11;
    let screen_ok = match service.capture_virtual(CaptureOptions::default()) {
        Ok(r) => {
            let s = r.image.stats();
            let good = s.black_ratio < 0.999;
            println!("  {} 화면 읽기    평균 밝기 {:.1} · 검정 {:.0}%", ok(good), s.mean_luma, s.black_ratio * 100.0);
            good
        }
        Err(e) => {
            println!("  ❌ 화면 읽기    {e}");
            false
        }
    };
    if !screen_ok && session_active {
        problems.push(match session.warning() {
            // 위에서 이미 세션을 짚었다. 여기서 또 「모니터가 꺼졌나」를
            // 대면 엉뚱한 데를 보게 된다.
            Some(_) => "화면이 전부 검정으로 읽힙니다 — 위의 세션 문제 때문입니다".into(),
            None => "화면이 전부 검정으로 읽힙니다. 모니터가 꺼져 있거나 세션이 전환된 상태일 수 있습니다".into(),
        });
    }

    // --- 2. 프로세스 ---
    println!("\n[프로세스]");
    let cap = qc_core::app::watchdog::is_capture_running();
    let wd = qc_core::app::watchdog::is_watchdog_running();
    println!("  {} quriCapture  {}", ok(cap), if cap { "돌고 있음" } else { "떠 있지 않음" });
    println!("  {} quriWatchdog {}", ok(wd), if wd { "돌고 있음" } else { "떠 있지 않음" });
    if !cap {
        problems.push("quriCapture가 떠 있지 않습니다. `quriCapture` 로 띄우세요".into());
    }
    let autostart = qc_core::app::autostart::is_enabled();
    println!("  {} 자동 실행    {}", ok(autostart), if autostart { "등록됨" } else { "꺼짐 (설정 창에서 켜세요)" });

    // --- 3. 트레이 ---
    println!("\n[트레이]");
    let watcher = Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.DBus",
               "--object-path", "/org/freedesktop/DBus",
               "--method", "org.freedesktop.DBus.NameHasOwner",
               "org.kde.StatusNotifierWatcher"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("true"))
        .unwrap_or(false);
    println!("  {} StatusNotifierWatcher  {}", ok(watcher),
        if watcher { "있음" } else { "없음" });
    if !watcher {
        problems.push(
            "트레이를 그려 줄 쪽이 없습니다. GNOME이면 [확장] 앱에서 \
             'Ubuntu AppIndicators'를 켜세요 (GNOME Shell을 다시 시작해야 할 수도 있습니다)"
                .into(),
        );
    }

    // --- 4. 단축키 ---
    println!("\n[전역 단축키]");
    let mask = x11
        .conn
        .query_pointer(x11.root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| u16::from(r.mask))
        .unwrap_or(0);
    // Lock(0x02)과 NumLock(0x10)은 잠금 키라 켜져 있어도 정상이다.
    let stuck = mask & !(0x02 | 0x10);
    println!("  {} 걸린 수식 키  0x{:02X}{}", ok(stuck == 0), mask,
        if stuck != 0 { "  ← 눌린 채로 걸려 있습니다" } else { "" });
    if stuck != 0 {
        problems.push(
            "수식 키(Shift/Ctrl/Alt/Super)가 눌린 채로 걸려 있습니다. \
             그 키를 한 번 눌렀다 떼 보세요. Super가 걸리면 GNOME이 키보드를 \
             통째로 잡아 모든 단축키가 먹지 않습니다"
                .into(),
        );
    }

    // 키보드를 누가 잡고 있으면 수동 잡기는 전부 잠잠해진다.
    let grabbed = x11
        .conn
        .grab_keyboard(true, x11.root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            let s = r.status;
            if s == x11rb::protocol::xproto::GrabStatus::SUCCESS {
                let _ = x11.conn.ungrab_keyboard(x11rb::CURRENT_TIME);
            }
            s
        });
    let free = grabbed == Some(x11rb::protocol::xproto::GrabStatus::SUCCESS);
    println!("  {} 키보드 사용 가능  {:?}", ok(free), grabbed);
    if !free {
        problems.push(
            "다른 프로그램이 키보드를 잡고 있습니다(메뉴·오버뷰·잠금 화면이 열려 있거나, \
             세션이 전환된 상태). 그 동안에는 어떤 프로그램의 전역 단축키도 먹지 않습니다"
                .into(),
        );
    }

    // 설정의 네 조합을 실제로 잡아 본다. 떠 있는 quriCapture가 이미 쥐고
    // 있으면 BadAccess가 나는데, 그건 **정상**이다 — 그래서 구분해 적는다.
    let (settings, _) = qc_core::app::settings::Settings::load();
    for (name, hk) in settings.hotkeys() {
        if !hk.enabled() {
            println!("  ·  {name:<14} 사용 안 함");
            continue;
        }
        let Some(code) = keycode_for(&x11, hk.key) else {
            println!("  ❌ {name:<14} {} — 지금 키보드 배열에 없는 키", hk.format());
            problems.push(format!("'{name}'의 키가 지금 키보드 배열에 없습니다"));
            continue;
        };
        let mut mods = 0u16;
        if hk.modifiers & qc_core::app::MOD_SHIFT != 0 { mods |= 0x01; }
        if hk.modifiers & qc_core::app::MOD_CTRL != 0 { mods |= 0x04; }
        if hk.modifiers & qc_core::app::MOD_ALT != 0 { mods |= 0x08; }
        if hk.modifiers & qc_core::app::MOD_SUPER != 0 { mods |= 0x40; }

        let taken = x11
            .conn
            .grab_key(true, x11.root, ModMask::from(mods), code, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| e.to_string())
            .and_then(|c| c.check().map_err(|e| e.to_string()))
            .is_err();
        if !taken {
            let _ = x11.conn.ungrab_key(code, x11.root, ModMask::from(mods));
        }
        if cap {
            // 캡처가 떠 있으면 "이미 잡혀 있음"이 정상이다.
            println!("  {} {name:<14} {} — {}", ok(taken), hk.format(),
                if taken { "quriCapture가 쥐고 있음" } else { "아무도 안 쥐고 있음(등록 실패했을 수 있음)" });
            if !taken {
                problems.push(format!("'{name}'({}) 를 quriCapture가 쥐고 있지 않습니다", hk.format()));
            }
        } else {
            println!("  {} {name:<14} {} — {}", ok(!taken), hk.format(),
                if taken { "다른 프로그램이 쥐고 있음" } else { "비어 있음" });
            if taken {
                problems.push(format!(
                    "'{name}'({}) 를 다른 프로그램이 쥐고 있습니다. 설정에서 \
                     '데스크톱이 쓰는 단축키도 가로채기'를 켜거나 다른 조합으로 바꾸세요",
                    hk.format()
                ));
            }
        }
    }
    let _ = x11.conn.flush();

    // --- 정리 ---
    println!("\n[정리]");
    if problems.is_empty() {
        println!("  ✅ 걸리는 것이 없습니다. 단축키를 눌러도 안 되면");
        println!("     `tail -f ~/.local/state/quriCapture/quriCapture.log` 를 켜 두고 눌러 보세요.");
        return ExitCode::SUCCESS;
    }
    for (i, p) in problems.iter().enumerate() {
        println!("  {}. {p}", i + 1);
    }
    ExitCode::FAILURE
}

// ---------------------------------------------------------------------------
// Windows 쪽 진단
//
// 위의 넷은 X11 에만 있는 것을 캔다 — 키를 누가 쥐고 있나(`XGrabKey`), 수식
// 키가 어느 Mod 자리에 있나, 세션이 어느 VT 에 올라와 있나. Windows 에서는
// 질문 자체가 성립하지 않는다. 같은 이름을 두되 **같은 답을 꾸며 내지는
// 않는다.**
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn watch_keys() -> ExitCode {
    eprintln!("--watch-keys 는 X11 에서만 됩니다. Windows 에서는 로그(quriCapture.log)를 보세요.");
    ExitCode::from(2)
}

#[cfg(windows)]
fn grab_test(_text: &str) -> ExitCode {
    eprintln!(
        "--grab-test 는 X11 에서만 됩니다. Windows 에서 단축키가 막히면          설정의 '윈도우가 쓰는 단축키도 가로채기' 를 켜 보세요."
    );
    ExitCode::from(2)
}

#[cfg(windows)]
fn show_modifiers(_release: bool) -> ExitCode {
    eprintln!("--mods 는 X11 에서만 됩니다. Windows 는 수식 키 자리가 고정입니다.");
    ExitCode::from(2)
}

/// Windows 판 `--doctor`. OS 를 타지 않는 것만 본다.
#[cfg(windows)]
fn doctor() -> ExitCode {
    let ok = |b: bool| if b { "✅" } else { "❌" };
    let mut problems: Vec<String> = Vec::new();

    println!("[화면]");
    let screen_ok = match qc_ui::Ui::new().map_err(|e| e.to_string()).and_then(|ui| {
        let mut c = Capture::new(&ui)?;
        c.capture_virtual(CaptureOptions::default())
    }) {
        Ok(r) => {
            let st = r.image.stats();
            let good = st.black_ratio < 0.999;
            println!(
                "  {} 화면 읽기    {} · 평균 밝기 {:.1} · 검정 {:.0}%",
                ok(good),
                r.backend.name(),
                st.mean_luma,
                st.black_ratio * 100.0
            );
            good
        }
        Err(e) => {
            println!("  ❌ 화면 읽기    {e}");
            false
        }
    };
    if !screen_ok {
        problems.push("화면을 읽지 못했습니다. 잠금 화면이거나 원격 세션일 수 있습니다".into());
    }

    println!("
[프로세스]");
    let cap = qc_core::app::watchdog::is_capture_running();
    let wd = qc_core::app::watchdog::is_watchdog_running();
    println!("  {} quriCapture  {}", ok(cap), if cap { "돌고 있음" } else { "떠 있지 않음" });
    println!("  {} quriWatchdog {}", ok(wd), if wd { "돌고 있음" } else { "떠 있지 않음" });
    if !cap {
        problems.push("quriCapture 가 떠 있지 않습니다. quriCapture.exe 로 띄우세요".into());
    }

    println!("
[자동 실행]");
    let auto = qc_core::app::autostart::is_enabled();
    println!("  {} 로그인할 때 실행  {}", ok(auto), if auto { "켬" } else { "끔" });

    println!();
    if problems.is_empty() {
        println!("문제를 찾지 못했습니다.");
        ExitCode::SUCCESS
    } else {
        println!("걸리는 것 {}가지", problems.len());
        for p in &problems {
            println!("  · {p}");
        }
        ExitCode::FAILURE
    }
}

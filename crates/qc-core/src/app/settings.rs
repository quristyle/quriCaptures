//! 설정 파일. 플랫 JSON 한 겹으로만 쓴다.
//!
//! 중첩이 필요해질 만큼 복잡해지면 그때 구조를 바꾼다. 지금은 사람이 직접
//! 열어 고치는 일이 잦은 파일이라, 한 겹인 편이 고치기 쉽다.
//!
//! **포터블 우선** — 실행 파일 옆에 `config.json`이 있으면 그것을 쓴다.
//! USB에 담아 다니거나 빌드 디렉터리에서 바로 돌려 볼 때를 위한 것이고,
//! 없으면 `~/.config/quriCapture/config.json`으로 간다.

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::app::hotkey::{self, Hotkey};
use crate::common::paths;
use crate::io::ImageFormat;
use crate::{qc_info, qc_warn};

/// 색 견본 칸 수. 숫자 키 `1`~`8`과 짝이라 여덟으로 고정이다.
pub const PALETTE_SLOTS: usize = 8;
/// 최근 색을 몇 개까지 들고 있을지.
pub const RECENT_COLORS: usize = 12;
/// 선 굵기 범위(px).
pub const MIN_THICKNESS: f32 = 1.0;
pub const MAX_THICKNESS: f32 = 48.0;

/// 처음 보는 사람에게 내놓는 여덟 색.
///
/// 빨강이 기본이다 — 캡처에 표시를 남기는 일이 대부분이라 바탕에서 제일
/// 잘 뜨는 색을 첫 칸에 둔다. 나머지는 색상환을 고르게 돈다.
pub fn default_palette() -> Vec<String> {
    vec![
        "#FF3B30".into(), // 빨강
        "#FF9500".into(), // 주황
        "#FFCC00".into(), // 노랑
        "#34C759".into(), // 초록
        "#00C7BE".into(), // 청록
        "#007AFF".into(), // 파랑
        "#AF52DE".into(), // 보라
        "#1C1C1E".into(), // 검정
    ]
}

/// 데스크톱(GNOME)에서 빼앗아 온 단축키 한 건. 돌려줄 수 있어야 하므로
/// 원래 값을 그대로 적어 둔다.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleasedBinding {
    pub schema: String,
    pub key: String,
    /// gsettings가 돌려준 원래 값. `['<Shift><Super>s']` 같은 모양 그대로다.
    pub original: String,
}

// `deny_unknown_fields`를 쓰지 않는다.
//
// 모르는 항목 하나에 설정 파일 전체를 못 읽는 것으로 보고 기본값으로
// 돌아가는데, 그 대가가 너무 크다. 새 항목이 생긴 판으로 한 번 저장한 뒤
// 예전 판을 돌리면(또는 편집 창만 새것이면) 저장 폴더·단축키·팔레트가
// 통째로 날아간다. 손으로 주석 삼아 한 줄 적어 넣어도 마찬가지다.
//
// 모르는 항목은 그냥 무시한다. 값이 이상한 것은 `apply_defaults`가 그
// 항목만 제자리로 돌린다 — 한 줄 때문에 나머지를 잃지 않는다.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 비우면 `~/Pictures/quriCapture`. `~`로 시작해도 된다.
    pub save_directory: String,
    pub filename_template: String,
    #[serde(with = "format_serde")]
    pub format: ImageFormat,
    pub jpeg_quality: u32,

    pub copy_to_clipboard: bool,
    pub save_to_file: bool,
    pub include_cursor: bool,

    /// 영역을 고르는 동안 커서 아래를 확대해 보여 준다.
    ///
    /// **기본값이 끔이다.** 돋보기가 커서를 따라다니며 화면의 한 귀퉁이를
    /// 늘 가리는데, 대부분의 캡처는 픽셀 단위로 맞출 일이 없다. 필요한
    /// 사람은 설정 창에서 켜거나, 고르는 도중에 `M` 으로 그때만 켜면 된다.
    pub show_magnifier: bool,

    pub show_capture_border: bool,
    pub notify_on_capture: bool,

    /// 알림을 아예 띄우지 않는다. 캡처 알림뿐 아니라 실패·경고까지 전부
    /// 막는 주 스위치다. 끈 동안에도 로그에는 그대로 남으므로 무슨 일이
    /// 있었는지는 로그 파일에서 확인할 수 있다.
    ///
    /// `notify_on_capture`와는 층이 다르다. 저쪽은 "성공했다"는 알림 하나를
    /// 켜고 끄는 것이고, 이쪽은 그 위에서 전부를 덮는다.
    ///
    /// **기본값이 켬이다**(= 조용하다). 화면을 찍는 도구가 찍을 때마다
    /// 알림을 띄우면 그 알림이 **다음 캡처에 그대로 찍힌다.** 연달아 찍을
    /// 때 특히 그렇고, 발표나 화면 녹화 중에는 더 곤란하다. 알림이 필요한
    /// 사람은 설정 창에서 끄면 되지만, 반대로 "왜 내 스크린샷에 알림이
    /// 같이 찍혔지" 는 원인을 찾기 어렵다.
    ///
    /// 대신 **실패도 조용해진다.** 단축키 등록 실패나 저장 실패를 알림으로
    /// 알리지 못하므로, 그 자리들은 로그가 유일한 기록이 된다
    /// (`qc-capture-test --doctor` 가 그 로그를 읽어 준다).
    pub mute_notifications: bool,

    /// 캡처 후 편집 창을 띄운다.
    ///
    /// **기본값이 켬이다.** 찍고 나서 가장 자주 하는 일이 화살표 하나나
    /// 네모 하나를 얹는 것이라서다. 편집 창을 띄워도 「파일로 저장」은
    /// 그대로 돌아가므로 **손대기 전 원본은 늘 남는다** — 켜 두는 쪽이
    /// 잃는 것이 없다.
    pub open_editor: bool,
    /// 편집 창을 다른 창보다 **늘 위에** 둔다.
    ///
    /// Windows 는 뒤에 있던 프로세스가 제 창을 앞으로 끌어내는 것을 막는다
    /// (포커스 훔치기 방지). 캡처가 끝난 뒤 편집 창이 다른 프로그램 뒤에
    /// 떠서 안 보인다는 보고가 그래서 나왔다. 켜 두면 편집 창이 항상
    /// 맨 위 층에 있어 어떤 창에도 가려지지 않는다.
    ///
    /// 기본은 끔이다 — 편집 창을 띄워 둔 채 다른 일을 할 때 그 창이 계속
    /// 덮고 있으면 그것대로 곤란하다.
    pub editor_on_top: bool,
    /// 캡처 결과를 화면에 고정한다.
    pub pin_capture: bool,

    /// 편집 창 툴바의 색 견본 여덟 칸. `"#RRGGBB"`로 적는다.
    ///
    /// 칸을 오른쪽 클릭해 바꿀 수 있고, 바꾼 값이 여기 남아 다음 실행에도
    /// 이어진다. 비어 있거나 모자라면 기본 여덟 색으로 채운다 — 손으로
    /// 고치다 한 줄을 지워도 툴바가 비지 않게 하려는 것이다.
    pub palette: Vec<String>,

    /// 색 선택기에서 최근에 고른 색. 새 것이 앞에 오고 최대 열두 개.
    pub recent_colors: Vec<String>,

    /// 지금 쓰는 선 굵기(px). 1~48 사이를 연속으로 쓴다.
    pub stroke_thickness: f32,

    /// 편집 창의 자유선(펜·형광펜)을 얼마나 펴서 그릴지(0~100). 손떨림은
    /// 사람마다 달라 한 번 맞춰 두면 계속 쓰게 되므로 설정에 남긴다.
    pub stroke_smoothing: i32,

    /// 편집 창에서 마지막으로 쥐었던 도구. 다음에 열 때 그대로 쥔다.
    ///
    /// 도구 이름(`Tool`)은 편집 창 쪽에만 있고 여기서는 **글자로만** 든다.
    /// 설정을 읽는 쪽(캡처 프로세스)은 이 값을 해석할 일이 없고, 편집 창이
    /// 모르는 글자를 보면 기본값으로 떨어지면 된다. 그 대신 설정 파일을
    /// 손으로 고치는 사람이 읽을 수 있다.
    pub last_tool: String,

    /// 편집 창에서 마지막으로 쓰던 색. **투명도까지** 담는다(`#RRGGBBAA`).
    ///
    /// 팔레트·최근 색과 다른 자리다. 팔레트는 "고를 수 있는 색"이고 최근
    /// 색은 "골랐던 색"인데, 이것은 "지금 손에 쥔 색"이다 — 투명도 슬라이더로
    /// 흐리게 맞춰 둔 것까지 그대로 이어져야 한다.
    ///
    /// 비어 있으면 팔레트 첫 칸을 쓴다(처음 실행).
    pub last_color: String,

    /// 데스크톱(GNOME)이 이미 쥐고 있는 조합을 빼앗아 쓸지.
    ///
    /// X11에서 `XGrabKey`는 먼저 잡은 쪽이 임자다. GNOME Shell이 쥐고 있는
    /// 조합을 우리가 다시 잡으면 `BadAccess`로 거절당한다 — 기본 단축키 중
    /// 영역 캡처(`Super+Shift+S`)가 바로 그런 조합이라, 꺼 둔 채로 내면
    /// 설치하자마자 영역 캡처가 조용히 안 먹는다.
    ///
    /// 켜 두면 GNOME의 해당 설정을 비우고(원래 값은 `released_bindings`에
    /// 적어 둔다) 우리가 잡는다. 끄면 원래대로 돌려준다. Windows 판의
    /// `grab_reserved_hotkeys`와 같은 자리이고, 하는 일도 같다 —
    /// "데스크톱이 쓰는 단축키도 가로채기".
    pub grab_desktop_hotkeys: bool,

    /// 위 설정으로 데스크톱에서 빼앗아 온 것들. 끌 때 그대로 돌려준다.
    pub released_bindings: Vec<ReleasedBinding>,

    /// 로그인할 때 자동 실행. 실제 등록 여부는 `~/.config/autostart`에 있는
    /// `.desktop` 파일이 정하고, 이 값은 설정 창에 체크를 표시하는 데 쓴다.
    ///
    /// 기본값이 켬인 이유는 이것이 **트레이에 상주하는 프로그램**이기
    /// 때문이다. 로그인할 때 뜨지 않으면 다음 로그인부터 단축키도 트레이
    /// 아이콘도 없는 채로 있게 되고, 사용자 눈에는 "설치가 안 됐다"로
    /// 보인다. 실제로 그렇게 보고가 왔다. 첫 실행에서 이 기본값을 보고
    /// `.desktop`을 실제로 써 둔다(quri-capture `App::new`).
    pub autostart: bool,

    /// 새 버전을 스스로 내려받아 갈아 끼우고 **그 판으로 바꿔 뜬다.**
    ///
    /// 바꿔 뜨는 것까지 한다. 다만 **손이 빌 때를 기다린다** — 핀·히스토리·
    /// 설정 창이 떠 있거나 지연 캡처를 기다리는 중이면 미룬다. 다시 뜨는
    /// 것은 이 프로세스가 사라지는 일이라, 그 창들이 함께 닫힌다.
    /// 기다리는 동안에도 새 실행 파일은 이미 자리에 있어서, 조건이 영영
    /// 안 맞아도 다음에 뜰 때부터는 새것이 돈다.
    ///
    /// `.deb` 로 깔았으면 켜 두어도 아무 일도 하지 않는다 — 그 자리는
    /// `apt` 가 주인이다 (`update::install_kind`).
    ///
    /// 기본값이 켬인 이유는 **고친 것이 닿지 않기 때문**이다. 트레이에
    /// 조용히 떠 있는 프로그램이라 설정 창을 열 일이 거의 없고, 열어서
    /// 「새 버전 확인」을 누르는 일은 더 없다.
    pub auto_update: bool,

    #[serde(with = "hotkey_serde")]
    pub hotkey_region: Hotkey,
    #[serde(with = "hotkey_serde")]
    pub hotkey_monitor: Hotkey,
    #[serde(with = "hotkey_serde")]
    pub hotkey_window: Hotkey,
    #[serde(with = "hotkey_serde")]
    pub hotkey_repeat: Hotkey,

    /// 한/영 전환. 누르면 입력기에 전환 키를 흘려 넣는다(`qc_ui::ime`).
    ///
    /// 캡처와 아무 상관이 없는데 여기 있는 이유는, 쓰는 사람에게는 **같은
    /// 자리**이기 때문이다 — 상주하면서 전역 키를 쥐는 프로그램이 이미
    /// 하나 떠 있는데 한/영 때문에 또 하나를 띄울 까닭이 없다.
    ///
    /// 조합의 기본값은 Shift+Space 다(`hotkey::DEFAULT_HANGUL`). 다만 실제로
    /// 쓰일지는 아래 `hotkey_hangul_enabled` 가 정한다 — 조합만 적혀 있고
    /// 꺼져 있으면 등록하지 않는다. 읽는 쪽은 이 필드를 바로 보지 말고
    /// `hangul_hotkey()` 를 쓴다.
    #[serde(with = "hotkey_serde")]
    pub hotkey_hangul: Hotkey,

    /// 한/영 전환 단축키를 쓸지. **기본값은 끔.**
    ///
    /// 켜 두면 그 조합(Shift+Space)이 전역에서 삼켜져 띄어쓰기로 가지
    /// 않는다. 한/영 키가 있는 사람에게는 난데없이 Shift+Space 가 먹통이
    /// 되는 일이라, 원하는 사람만 설정 창의 「사용」 칸으로 켠다. 이 항목이
    /// 없던 판의 설정 파일도 꺼진 채로 읽힌다.
    pub hotkey_hangul_enabled: bool,

    /// Caps Lock 을 Ctrl 로 쓸지(`qc_ui::capslock`). **기본값은 끔.**
    ///
    /// 한/영 전환과 같은 까닭으로 여기 있다 — 상주 프로그램이 이미 전역
    /// 키를 쥐고 있는데 키 바꾸기 도구를 또 띄울 까닭이 없다. Windows 는
    /// 프로그램이 떠 있는 동안 키보드 후크로 바꾸고, 리눅스는 데스크톱
    /// 키보드 설정(XKB `ctrl:nocaps`)에 적는다. 이 항목이 없던 판의 설정
    /// 파일도 꺼진 채로 읽힌다.
    pub caps_lock_as_ctrl: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save_directory: String::new(),
            filename_template: "quriCapture_{date}_{time}".into(),
            format: ImageFormat::Png,
            jpeg_quality: 90,

            copy_to_clipboard: true,
            save_to_file: true,
            include_cursor: false,
            show_magnifier: false,
            show_capture_border: false,
            notify_on_capture: true,
            // 기본으로 **켜 둔다**(= 알림을 띄우지 않는다). 아래 필드 설명
            // 참고 — 캡처 도구가 캡처할 때마다 알림을 띄우면 그 알림이
            // 다음 캡처에 찍힌다.
            mute_notifications: true,

            open_editor: true,
            editor_on_top: false,
            pin_capture: false,
            palette: default_palette(),
            recent_colors: Vec::new(),
            stroke_thickness: 3.0,
            stroke_smoothing: 35,
            last_tool: String::new(),
            last_color: String::new(),

            grab_desktop_hotkeys: true,
            released_bindings: Vec::new(),
            autostart: true,
            auto_update: true,

            hotkey_region: hotkey::DEFAULT_REGION,
            hotkey_monitor: hotkey::DEFAULT_MONITOR,
            hotkey_window: hotkey::DEFAULT_WINDOW,
            hotkey_repeat: hotkey::DEFAULT_REPEAT,
            hotkey_hangul: hotkey::DEFAULT_HANGUL,
            hotkey_hangul_enabled: false,
            caps_lock_as_ctrl: false,
        }
    }
}

impl Settings {
    /// 쓸 설정 파일 경로. 실행 파일 옆의 `config.json`이 있으면 포터블 모드다.
    pub fn config_path() -> PathBuf {
        let portable = paths::exe_dir().join("config.json");
        if portable.is_file() {
            return portable;
        }
        paths::config_dir().join("config.json")
    }

    pub fn is_portable() -> bool {
        paths::exe_dir().join("config.json").is_file()
    }

    /// 실제로 쓸 저장 폴더.
    pub fn save_dir(&self) -> PathBuf {
        if self.save_directory.trim().is_empty() {
            paths::default_save_dir()
        } else {
            paths::expand_tilde(self.save_directory.trim())
        }
    }

    /// 파일이 없으면 기본값을 그대로 두고 `Ok(false)`를 돌려준다 — 설치나
    /// 준비 과정 없이 첫 실행이 바로 동작해야 하므로 이것은 오류가 아니다.
    pub fn load() -> (Settings, bool) {
        let path = Self::config_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return (Settings::default(), false);
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                s.apply_defaults();
                (s, true)
            }
            Err(e) => {
                // 망가진 설정 때문에 프로그램이 안 뜨면 곤란하다. 기본값으로
                // 돌아가되 원본은 옆에 치워 둔다 — 손으로 고치던 중일 수 있다.
                qc_warn!("설정을 해석하지 못해 기본값으로 시작합니다 ({}): {e}", path.display());
                let backup = path.with_extension("json.broken");
                let _ = std::fs::rename(&path, &backup);
                (Settings::default(), false)
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            paths::ensure_dir(parent)
                .map_err(|e| format!("설정 폴더를 만들지 못했습니다 ({}): {e}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| format!("설정을 글로 옮기지 못했습니다: {e}"))?;
        crate::io::image_encoder::write_atomic(&path, text.as_bytes())?;
        qc_info!("설정 저장 {}", path.display());
        Ok(())
    }

    /// 범위를 벗어난 값을 제자리로 돌린다. 손으로 고친 파일을 읽은 뒤에
    /// 한 번 거친다.
    pub fn apply_defaults(&mut self) {
        if self.filename_template.trim().is_empty() {
            self.filename_template = Settings::default().filename_template;
        }
        self.jpeg_quality = self.jpeg_quality.clamp(1, 100);
        self.stroke_smoothing = self.stroke_smoothing.clamp(0, 100);
        self.stroke_thickness = if self.stroke_thickness.is_finite() {
            self.stroke_thickness.clamp(MIN_THICKNESS, MAX_THICKNESS)
        } else {
            3.0
        };

        // 팔레트는 늘 여덟 칸이어야 한다. 모자라면 기본값으로 채우고,
        // 해석이 안 되는 글자가 있으면 그 자리만 기본값으로 돌린다.
        let defaults = default_palette();
        self.palette.truncate(PALETTE_SLOTS);
        while self.palette.len() < PALETTE_SLOTS {
            self.palette.push(defaults[self.palette.len()].clone());
        }
        for (i, c) in self.palette.iter_mut().enumerate() {
            if crate::render::color::parse_hex(c).is_none() {
                qc_warn!("색 '{c}' 을(를) 해석하지 못해 기본값으로 돌립니다");
                *c = defaults[i].clone();
            }
        }
        self.recent_colors.retain(|c| crate::render::color::parse_hex(c).is_some());
        self.recent_colors.truncate(RECENT_COLORS);

        // 해석이 안 되는 색은 **비운다**(기본값으로 돌리지 않는다). 비어
        // 있으면 편집 창이 팔레트 첫 칸을 집으므로, 여기서 억지로 검정을
        // 넣는 것보다 그쪽이 낫다.
        if !self.last_color.is_empty()
            && crate::render::color::parse_hex(&self.last_color).is_none()
        {
            qc_warn!("마지막 색 '{}' 을(를) 해석하지 못해 비웁니다", self.last_color);
            self.last_color.clear();
        }

        // 넷 다 꺼 두면 단축키로는 아무것도 못 한다. 그 상태로 저장되는 것을
        // 막지는 않는다 — 트레이 메뉴로는 전부 쓸 수 있고, 일부러 그렇게
        // 두는 사람이 있다.
    }

    /// 실제로 등록할 한/영 전환 조합. 「사용」이 꺼져 있으면 비어 있다.
    pub fn hangul_hotkey(&self) -> Hotkey {
        if self.hotkey_hangul_enabled {
            self.hotkey_hangul
        } else {
            Hotkey::none()
        }
    }

    /// 네 단축키를 추천값(Super+Shift 계열)으로 되돌린다. 한/영 전환은 조합만
    /// 되돌리고 「사용」 여부는 건드리지 않는다 — 켜고 끄는 것은 사용자가
    /// 따로 고른 것이다. 영역 캡처가 GNOME
    /// 소유 조합이므로 가로채기도 같이 켠다 — 켜지 않으면 그 하나가 먹지 않는다.
    pub fn apply_recommended_hotkeys(&mut self) {
        self.hotkey_region = hotkey::DEFAULT_REGION;
        self.hotkey_monitor = hotkey::DEFAULT_MONITOR;
        self.hotkey_window = hotkey::DEFAULT_WINDOW;
        self.hotkey_repeat = hotkey::DEFAULT_REPEAT;
        self.hotkey_hangul = hotkey::DEFAULT_HANGUL;
        self.grab_desktop_hotkeys = true;
    }

    /// 단축키를 한 줄로. 등록 결과를 로그에 적을 때, 서로 겹치는지 볼 때,
    /// 데스크톱에서 가져올 것을 고를 때 쓴다.
    ///
    /// 한/영 전환이 끝에 붙는다. 캡처가 아니지만 **같은 키 공간을 쓰므로**
    /// 겹침 검사와 가져오기에서 빠지면 안 된다 — 영역 선택과 같은 조합을
    /// 넣어 놓고 왜 하나가 안 먹는지 찾게 된다.
    pub fn hotkeys(&self) -> [(&'static str, Hotkey); 5] {
        [
            ("영역 선택", self.hotkey_region),
            ("모니터 전체", self.hotkey_monitor),
            ("활성 창", self.hotkey_window),
            ("직전 영역 다시", self.hotkey_repeat),
            ("한/영 전환", self.hangul_hotkey()),
        ]
    }

    /// 서로 같은 조합이 있으면 그 이름들을 돌려준다. 설정 창이 확인에 쓴다.
    pub fn duplicate_hotkeys(&self) -> Vec<(&'static str, &'static str)> {
        let list = self.hotkeys();
        let mut dups = Vec::new();
        for i in 0..list.len() {
            for j in (i + 1)..list.len() {
                if list[i].1.enabled() && list[i].1 == list[j].1 {
                    dups.push((list[i].0, list[j].0));
                }
            }
        }
        dups
    }

    /// 알림을 띄워도 되는지. 두 스위치의 관계를 한곳에서만 따지려고 둔다.
    pub fn may_notify_capture(&self) -> bool {
        !self.mute_notifications && self.notify_on_capture
    }
}

/// 편집 창에서 바꾼 값 중 다음 실행에도 이어져야 하는 것들.
///
/// 설정 파일은 **캡처 프로세스만 쓴다.** 둘이 같은 파일을 번갈아 덮어쓰면
/// 나중에 저장한 쪽이 상대의 변경을 지운다. 그래서 편집 창은 바뀐 것만
/// 이 구조체로 묶어 소켓으로 돌려보낸다.
///
/// 전부 `Option`인 이유: "바꾸지 않았다"와 "0으로 바꿨다"를 갈라야 하기
/// 때문이다. 굵기만 건드렸는데 팔레트까지 덮어쓰면 안 된다.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EditorPrefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_smoothing: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_thickness: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent_colors: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_color: Option<String>,
}

impl EditorPrefs {
    pub fn is_empty(&self) -> bool {
        self.stroke_smoothing.is_none()
            && self.stroke_thickness.is_none()
            && self.palette.is_none()
            && self.recent_colors.is_none()
            && self.last_tool.is_none()
            && self.last_color.is_none()
    }
}

impl Settings {
    /// 편집 창에서 돌아온 값을 반영한다. 바뀐 것이 있으면 `true`.
    pub fn apply_editor_prefs(&mut self, prefs: &EditorPrefs) -> bool {
        // 비교할 것이 여섯으로 늘어 튜플이 읽기 어려워졌다. 통째로 찍어
        // 두고 끝에서 견준다 — 항목이 또 늘어도 여기만 고치면 된다.
        let before = serde_json::to_string(&self.editor_state()).ok();
        if let Some(v) = prefs.stroke_smoothing {
            self.stroke_smoothing = v;
        }
        if let Some(v) = prefs.stroke_thickness {
            self.stroke_thickness = v;
        }
        if let Some(v) = &prefs.palette {
            self.palette = v.clone();
        }
        if let Some(v) = &prefs.recent_colors {
            self.recent_colors = v.clone();
        }
        if let Some(v) = &prefs.last_tool {
            self.last_tool = v.clone();
        }
        if let Some(v) = &prefs.last_color {
            self.last_color = v.clone();
        }
        self.apply_defaults();
        before != serde_json::to_string(&self.editor_state()).ok()
    }

    /// 편집 창이 돌려보내는 값들만 묶은 것. 바뀌었는지 견주는 데만 쓴다.
    fn editor_state(&self) -> EditorPrefs {
        EditorPrefs {
            stroke_smoothing: Some(self.stroke_smoothing),
            stroke_thickness: Some(self.stroke_thickness),
            palette: Some(self.palette.clone()),
            recent_colors: Some(self.recent_colors.clone()),
            last_tool: Some(self.last_tool.clone()),
            last_color: Some(self.last_color.clone()),
        }
    }

    /// 팔레트를 색 값으로. 해석이 안 되는 것은 기본값으로 메운다.
    pub fn palette_colors(&self) -> Vec<tiny_skia::Color> {
        let defaults = default_palette();
        (0..PALETTE_SLOTS)
            .map(|i| {
                self.palette
                    .get(i)
                    .and_then(|s| crate::render::color::parse_hex(s))
                    .or_else(|| crate::render::color::parse_hex(&defaults[i]))
                    .unwrap_or(tiny_skia::Color::BLACK)
            })
            .collect()
    }

    pub fn recent_colors_parsed(&self) -> Vec<tiny_skia::Color> {
        self.recent_colors
            .iter()
            .filter_map(|s| crate::render::color::parse_hex(s))
            .collect()
    }
}

// --- JSON에는 사람이 읽는 글자로 적는다 -------------------------------------

mod hotkey_serde {
    use super::*;

    pub fn serialize<S: Serializer>(hk: &Hotkey, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hk.format())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Hotkey, D::Error> {
        let text = String::deserialize(d)?;
        Ok(Hotkey::parse(&text).unwrap_or_else(|| {
            qc_warn!("단축키 '{text}'를 해석하지 못해 사용 안 함으로 둡니다");
            Hotkey::none()
        }))
    }
}

mod format_serde {
    use super::*;

    pub fn serialize<S: Serializer>(f: &ImageFormat, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(f.extension())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ImageFormat, D::Error> {
        let text = String::deserialize(d)?;
        Ok(ImageFormat::parse(&text).unwrap_or_else(|| {
            qc_warn!("이미지 형식 '{text}'를 모릅니다. PNG로 둡니다");
            ImageFormat::Png
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_json() {
        let mut s = Settings::default();
        s.jpeg_quality = 72;
        s.format = ImageFormat::Jpeg;
        let text = serde_json::to_string_pretty(&s).unwrap();
        assert!(text.contains("\"Super+Shift+S\""), "{text}");
        assert!(text.contains("\"jpg\""), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.hotkey_region, hotkey::DEFAULT_REGION);
        assert_eq!(back.format, ImageFormat::Jpeg);
        assert_eq!(back.jpeg_quality, 72);
    }

    #[test]
    fn unknown_fields_do_not_wipe_the_file() {
        // 새 판이 적어 둔 항목을 예전 판이 읽어도 나머지를 잃지 않아야 한다.
        let json = r#"{"jpeg_quality": 77, "아직_모르는_항목": [1,2,3]}"#;
        let s: Settings = serde_json::from_str(json).expect("모르는 항목은 무시해야 한다");
        assert_eq!(s.jpeg_quality, 77);
        assert_eq!(s.hotkey_region, hotkey::DEFAULT_REGION);
    }

    #[test]
    fn missing_fields_fall_back() {
        let s: Settings = serde_json::from_str("{\"jpeg_quality\": 50}").unwrap();
        assert_eq!(s.jpeg_quality, 50);
        assert_eq!(s.filename_template, Settings::default().filename_template);
        assert!(s.save_to_file);
    }

    #[test]
    fn palette_is_repaired() {
        // 손으로 고치다 칸을 지우거나 오타를 냈을 때 툴바가 비면 안 된다.
        let mut s = Settings {
            palette: vec!["#112233".into(), "보라".into()],
            ..Default::default()
        };
        s.apply_defaults();
        assert_eq!(s.palette.len(), PALETTE_SLOTS);
        assert_eq!(s.palette[0], "#112233");          // 멀쩡한 것은 그대로
        assert_eq!(s.palette[1], default_palette()[1]); // 깨진 칸만 기본값
        assert_eq!(s.palette_colors().len(), PALETTE_SLOTS);
    }

    #[test]
    fn thickness_is_clamped() {
        let mut s = Settings { stroke_thickness: 999.0, ..Default::default() };
        s.apply_defaults();
        assert_eq!(s.stroke_thickness, MAX_THICKNESS);

        let mut s = Settings { stroke_thickness: f32::NAN, ..Default::default() };
        s.apply_defaults();
        assert!(s.stroke_thickness.is_finite());
    }

    #[test]
    fn editor_prefs_only_touch_what_changed() {
        let mut s = Settings::default();
        s.palette[3] = "#ABCDEF".into();

        // 굵기만 담아 보낸다 — 팔레트는 그대로여야 한다.
        let prefs = EditorPrefs { stroke_thickness: Some(7.5), ..Default::default() };
        assert!(s.apply_editor_prefs(&prefs));
        assert_eq!(s.stroke_thickness, 7.5);
        assert_eq!(s.palette[3], "#ABCDEF");

        // 같은 값을 다시 보내면 바뀐 것이 없다.
        assert!(!s.apply_editor_prefs(&prefs));
    }

    #[test]
    fn editor_prefs_json_roundtrip() {
        let prefs = EditorPrefs {
            stroke_thickness: Some(12.0),
            recent_colors: Some(vec!["#FF0000".into()]),
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        // 담지 않은 것은 JSON에도 없어야 한다 — 받는 쪽이 덮어쓰지 않도록.
        assert!(!json.contains("palette"), "{json}");
        assert!(!json.contains("stroke_smoothing"), "{json}");
        let back: EditorPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back.stroke_thickness, Some(12.0));
        assert!(back.palette.is_none());
    }

    #[test]
    fn hangul_is_off_by_default_and_roundtrips() {
        let s = Settings::default();
        assert_eq!(s.hotkey_hangul, hotkey::DEFAULT_HANGUL);
        assert!(!s.hotkey_hangul_enabled);
        assert!(!s.hangul_hotkey().enabled());

        // 「사용」 항목이 없던 판의 설정 파일(조합이 적혀 있던 것)도 꺼진
        // 채로 읽힌다. 조합은 남아 있어 켜기만 하면 된다.
        let older: Settings =
            serde_json::from_str(r#"{"jpeg_quality": 90, "hotkey_hangul": "Shift+Space"}"#).unwrap();
        assert_eq!(older.hotkey_hangul, hotkey::DEFAULT_HANGUL);
        assert!(!older.hangul_hotkey().enabled());

        // 켠 것은 켠 채로 남는다.
        let on = Settings { hotkey_hangul_enabled: true, ..Default::default() };
        assert_eq!(on.hangul_hotkey(), hotkey::DEFAULT_HANGUL);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert!(back.hotkey_hangul_enabled);
        assert_eq!(back.hangul_hotkey(), hotkey::DEFAULT_HANGUL);

        let text = serde_json::to_string_pretty(&s).unwrap();
        assert!(text.contains("\"hotkey_hangul\": \"Shift+Space\""), "{text}");
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.hotkey_hangul, hotkey::DEFAULT_HANGUL);

        // 빈 글자는 「사용 안 함」이다. 끈 상태가 파일에 그대로 남아야
        // 다음에 뜰 때 기본값이 되살아나지 않는다.
        let off: Settings = serde_json::from_str(r#"{"hotkey_hangul": ""}"#).unwrap();
        assert!(!off.hotkey_hangul.enabled());
    }

    #[test]
    fn 자동_업데이트는_기본으로_켜지고_옛_설정도_켜서_읽는다() {
        assert!(Settings::default().auto_update);

        // 이 항목이 없던 판의 설정 파일. 기본값이 들어와야 한다 — 올려
        // 쓰는 사람이 설정 창을 열어 켜지 않아도 다음 판이 닿아야 한다.
        let older: Settings = serde_json::from_str(r#"{"jpeg_quality": 90}"#).unwrap();
        assert!(older.auto_update);

        // 끈 것은 끈 채로 남아야 한다. 되살아나면 끈 뜻이 무시된다.
        let off: Settings = serde_json::from_str(r#"{"auto_update": false}"#).unwrap();
        assert!(!off.auto_update);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!back.auto_update);
    }

    #[test]
    fn hangul_joins_duplicate_detection() {
        // 한/영에 영역 선택과 같은 조합을 넣으면 둘 중 하나만 먹는다.
        let s = Settings {
            hotkey_hangul: hotkey::DEFAULT_REGION,
            hotkey_hangul_enabled: true,
            ..Default::default()
        };
        assert_eq!(s.duplicate_hotkeys().len(), 1);

        // 꺼 두었으면 등록하지 않으므로 겹친 것이 아니다.
        let off = Settings { hotkey_hangul_enabled: false, ..s };
        assert!(off.duplicate_hotkeys().is_empty());
    }

    #[test]
    fn caps_lock_as_ctrl_is_off_by_default_and_roundtrips() {
        assert!(!Settings::default().caps_lock_as_ctrl);
        // 이 항목이 없던 판의 설정 파일도 꺼진 채로 읽힌다.
        let older: Settings = serde_json::from_str(r#"{"jpeg_quality": 90}"#).unwrap();
        assert!(!older.caps_lock_as_ctrl);
        // 켠 것은 켠 채로 남는다.
        let on = Settings { caps_lock_as_ctrl: true, ..Default::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert!(back.caps_lock_as_ctrl);
    }

    #[test]
    fn duplicate_detection() {
        let mut s = Settings::default();
        s.hotkey_window = s.hotkey_region;
        assert_eq!(s.duplicate_hotkeys().len(), 1);
    }
}

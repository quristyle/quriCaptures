//! Caps Lock 을 Ctrl 로 쓰기.
//!
//! 한/영 전환 단축키와 같은 자리(설정 창의 단축키 탭)에 있는 키보드 편의
//! 기능이다. 한/영 전환과 마찬가지로 **상주 프로그램이 이미 떠 있는데
//! 키 바꾸기 도구를 또 하나 띄울 까닭이 없어서** 여기서 한다.
//!
//! 두 OS 가 하는 일이 꽤 다르다.
//!
//! | | 바꾸는 길 | 살아 있는 동안 |
//! |---|---|---|
//! | Windows | 저수준 키보드 후크가 `VK_CAPITAL` 을 삼키고 `VK_LCONTROL` 을 넣는다 | 우리 프로세스가 떠 있는 동안만 |
//! | GNOME (X11·Wayland) | `org.gnome.desktop.input-sources xkb-options` 에 `ctrl:nocaps` 를 더한다 | 데스크톱 설정이라 끌 때까지 남는다 |
//! | 그 밖의 X11 | `setxkbmap -option ctrl:nocaps` | 이번 X 세션 동안 (시작할 때마다 다시 건다) |
//!
//! Windows 에서 레지스트리의 `Scancode Map` 을 쓰지 않는 것은 관리자 권한과
//! 재부팅이 둘 다 필요해서다. 켜자마자 먹어야 하고, 끄면 바로 돌아와야 한다.
//!
//! 리눅스 쪽을 후크로 하지 않는 것은 X11 에 남의 키를 **삼키는** 길이 없기
//! 때문이다(`XGrabKey` 로 잡으면 Caps Lock 의 잠금은 그대로 걸린다). XKB
//! 옵션이 정식 길이고, 데스크톱이 그것을 키보드 배열과 함께 다룬다.
//!
//! ## 켜는 순간 Caps Lock 이 잠겨 있으면
//!
//! 바꾼 뒤에는 Caps Lock 을 풀 키가 없다 — 그 키가 Ctrl 이 되었으니까. 그래서
//! 켜기 **전에** 잠겨 있으면 한 번 눌러 풀어 준다.

/// Caps Lock → Ctrl 을 켜고 끄는 기계. 한 프로세스에 하나.
pub struct CapsCtrl {
    inner: imp::Imp,
}

impl CapsCtrl {
    pub fn new(ui: &crate::Ui) -> CapsCtrl {
        CapsCtrl { inner: imp::Imp::new(ui) }
    }

    /// 이 환경에서 바꿀 길이 있는가. 설정 창이 칸을 흐리게 할지 정한다.
    pub fn supported() -> bool {
        imp::supported()
    }

    /// 켠다. 이미 켜져 있으면 아무 일도 하지 않는다.
    ///
    /// 실패하면 왜 안 됐는지를 글로 돌려준다 — 부르는 쪽이 알림에 쓴다.
    pub fn enable(&mut self) -> Result<(), String> {
        self.inner.enable()
    }

    /// 끈다. 사용자가 설정 창에서 끌 때만 부른다.
    ///
    /// 리눅스에서는 데스크톱 설정에서 `ctrl:nocaps` 를 뺀다 — 프로그램을
    /// 끝낼 때 부르면 안 된다. 켜 둔 사람은 그 설정이 남아 있기를 바란다.
    pub fn disable(&mut self) -> Result<(), String> {
        self.inner.disable()
    }
}

#[cfg(unix)]
#[path = "capslock_x11.rs"]
mod imp;

#[cfg(windows)]
#[path = "capslock_win.rs"]
mod imp;

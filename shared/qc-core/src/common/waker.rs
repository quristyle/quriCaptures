//! 메인 루프를 깨우는 길.
//!
//! 메인 루프는 창 시스템의 이벤트를 기다리며 자고 있다. 다른 스레드(트레이,
//! IPC 수신, 저장 워커)나 신호 처리기에서 할 일이 생겼을 때 깨우지 않으면,
//! 다음 입력이 올 때까지 — 아무 일도 없으면 영영 — 반응이 없다. 트레이
//! 메뉴를 눌렀는데 아무 일도 안 일어나다가 마우스를 흔들면 그제야 뜨는,
//! 설명하기 어려운 증상이 된다. 실제로 그 버그를 한 번 냈다.
//!
//! 두 OS에서 하는 일은 같고 수단만 다르다.
//!
//! | | 깨우는 물건 | 기다리는 쪽 |
//! |---|---|---|
//! | 유닉스 | 자기 파이프에 1바이트 | `poll`에 읽기 끝을 같이 넣는다 |
//! | Windows | 자동 리셋 이벤트 | `MsgWaitForMultipleObjects` |
//!
//! 유닉스에서 파이프를 쓰는 이유가 하나 더 있다. **신호 처리기 안에서는
//! 할 수 있는 일이 거의 없다** — 메모리 할당도, 뮤텍스도, 로그도 안 된다.
//! 허용된 몇 가지 중 하나가 `write(2)`이고, 자기 파이프 수법이 존재하는
//! 이유가 바로 그것이다.

use std::sync::Arc;

#[cfg(unix)]
mod imp {
    use std::os::unix::io::RawFd;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// 신호 처리기가 쓸 수 있도록 따로 빼 둔 쓰기 끝.
    static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);

    /// 신호 처리기 안에서 부를 수 있는 깨우기. 다른 데서 쓰지 않는다.
    ///
    /// `write`만 부르므로 async-signal-safe하다.
    pub fn wake_from_signal_handler() {
        let fd = SIGNAL_FD.load(Ordering::Relaxed);
        if fd >= 0 {
            let b = [1u8];
            unsafe {
                libc::write(fd, b.as_ptr() as *const libc::c_void, 1);
            }
        }
    }

    pub struct Fds {
        pub read: RawFd,
        pub write: RawFd,
    }

    impl Drop for Fds {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.read);
                libc::close(self.write);
            }
        }
    }

    pub fn create() -> Option<Fds> {
        let mut fds = [0i32; 2];
        // O_CLOEXEC: 자식 프로세스(편집 창·워치독)에 물려주지 않는다.
        // O_NONBLOCK: 버퍼가 꽉 차도 깨우는 쪽이 멈추지 않는다.
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        if rc != 0 {
            return None;
        }
        SIGNAL_FD.store(fds[1], Ordering::Relaxed);
        Some(Fds { read: fds[0], write: fds[1] })
    }

    pub fn wake(fds: &Fds) {
        let b = [1u8];
        unsafe {
            libc::write(fds.write, b.as_ptr() as *const libc::c_void, 1);
        }
    }

    /// 쌓인 바이트를 비운다. 메인 루프가 깨어난 뒤 부른다.
    pub fn drain(fds: &Fds) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe {
                libc::read(fds.read, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
            };
            if n <= 0 {
                break;
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{CreateEventW, SetEvent};

    static SIGNAL_HANDLE: AtomicIsize = AtomicIsize::new(0);

    /// Windows에는 유닉스식 신호 처리기가 없다. 콘솔 제어 핸들러에서
    /// 부를 수 있도록 같은 이름으로 둔다 — `SetEvent`는 그 자리에서 안전하다.
    pub fn wake_from_signal_handler() {
        let raw = SIGNAL_HANDLE.load(Ordering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(raw as *mut _));
            }
        }
    }

    pub struct Fds {
        pub event: HANDLE,
    }

    // 이벤트 핸들은 스레드 사이에서 그대로 쓸 수 있다.
    unsafe impl Send for Fds {}
    unsafe impl Sync for Fds {}

    impl Drop for Fds {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.event);
            }
        }
    }

    pub fn create() -> Option<Fds> {
        // 자동 리셋. 기다리던 쪽이 깨어나면 저절로 내려가므로 따로 비울
        // 필요가 없다 (유닉스 쪽의 `drain`에 해당하는 일이 없다).
        let event = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        SIGNAL_HANDLE.store(event.0 as isize, Ordering::Relaxed);
        Some(Fds { event })
    }

    pub fn wake(fds: &Fds) {
        unsafe {
            let _ = SetEvent(fds.event);
        }
    }

    pub fn drain(_fds: &Fds) {
        // 자동 리셋 이벤트라 할 일이 없다.
    }
}

pub use imp::wake_from_signal_handler;

#[derive(Clone)]
pub struct Waker {
    fds: Arc<imp::Fds>,
}

impl Waker {
    pub fn new() -> Option<Waker> {
        imp::create().map(|fds| Waker { fds: Arc::new(fds) })
    }

    /// 어느 스레드에서 불러도 된다. 이미 깨어날 신호가 들어 있으면
    /// 한 번 더 넣어도 그만이다.
    pub fn wake(&self) {
        imp::wake(&self.fds);
    }

    pub fn drain(&self) {
        imp::drain(&self.fds);
    }

    /// `poll`에 같이 넣을 읽기 끝.
    #[cfg(unix)]
    pub fn read_fd(&self) -> std::os::unix::io::RawFd {
        self.fds.read
    }

    /// `MsgWaitForMultipleObjects`에 같이 넣을 이벤트.
    #[cfg(windows)]
    pub fn event(&self) -> windows::Win32::Foundation::HANDLE {
        self.fds.event
    }
}

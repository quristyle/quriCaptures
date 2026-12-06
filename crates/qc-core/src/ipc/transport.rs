//! 전문을 실어 나르는 길. 두 OS에서 물건이 다르다.
//!
//! | | 쓰는 것 | 이름 |
//! |---|---|---|
//! | 유닉스 | 유닉스 도메인 소켓 | `$XDG_RUNTIME_DIR/quriCapture/editor.sock` |
//! | Windows | 명명 파이프 | `\\.\pipe\quriCapture.editor.<세션>` |
//!
//! Windows 쪽 이름은 **기존 C++ 판이 쓰던 것과 같다.** 편집기만 Rust로
//! 바꿔 끼워도 그대로 캡처 본체(`quriCapture.exe`)와 말이 통해야 하기
//! 때문이다. 이름이나 전문 형식이 한 글자라도 다르면 "편집 모드만 조용히
//! 안 되는" 상태가 된다.

use std::io::{Read, Write};

/// 누구의 문을 두드리는가.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Endpoint {
    /// 편집 프로세스가 연다 (캡처가 접속한다).
    Editor,
    /// 캡처 프로세스가 연다 (편집과 CLI가 접속한다).
    App,
}

// ---------------------------------------------------------------------------
// 유닉스 — 도메인 소켓
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod imp {
    use super::Endpoint;
    use crate::common::paths;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    pub type Stream = UnixStream;

    pub fn address(endpoint: Endpoint) -> String {
        path(endpoint).to_string_lossy().into_owned()
    }

    pub fn path(endpoint: Endpoint) -> PathBuf {
        let name = match endpoint {
            Endpoint::Editor => "editor.sock",
            Endpoint::App => "app.sock",
        };
        paths::runtime_dir().join(name)
    }

    pub struct Listener {
        inner: UnixListener,
        path: PathBuf,
    }

    impl Listener {
        /// 전에 쓰던 소켓 파일이 남아 있으면 지운다. 프로세스가 강제 종료되면
        /// 파일만 남고 아무도 안 듣는 상태가 되는데, 그대로 두면 `bind`가
        /// "이미 쓰는 중"으로 실패한다. 정말 누가 듣고 있는지는 잠금
        /// (`watchdog::is_running`)이 알려 주므로 여기서 지워도 안전하다.
        pub fn bind(endpoint: Endpoint) -> Result<Listener, String> {
            paths::ensure_runtime_dir().map_err(|e| format!("런타임 폴더: {e}"))?;
            let path = path(endpoint);
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
            let inner = UnixListener::bind(&path)
                .map_err(|e| format!("소켓을 열지 못했습니다 ({}): {e}", path.display()))?;

            // 디렉터리가 이미 0700이지만, 소켓 자체도 조여 둔다.
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            Ok(Listener { inner, path })
        }

        pub fn accept(&self) -> Result<Stream, String> {
            self.inner.accept().map(|(s, _)| s).map_err(|e| e.to_string())
        }

        /// 듣고 있는 스레드를 깨우려고 한 번 접속해 본다.
        pub fn wake_acceptor(&self) {
            let _ = UnixStream::connect(&self.path);
        }

        pub fn cleanup(&self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    pub fn connect(endpoint: Endpoint, _timeout: std::time::Duration) -> Result<Stream, String> {
        let path = path(endpoint);
        UnixStream::connect(&path)
            .map_err(|e| format!("{}에 접속하지 못했습니다: {e}", path.display()))
    }

    pub fn set_timeouts(stream: &Stream, read: std::time::Duration, write: std::time::Duration) {
        let _ = stream.set_read_timeout(Some(read));
        let _ = stream.set_write_timeout(Some(write));
    }
}

// ---------------------------------------------------------------------------
// Windows — 명명 파이프
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod imp {
    use super::Endpoint;
    use std::io::{Read, Write};
    use std::time::Duration;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_MODE, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::GetCurrentProcessId;

    /// 로그온 세션 번호. 원격 데스크톱으로 두 사람이 들어와 있어도 서로의
    /// 편집 창으로 캡처가 넘어가지 않게 이름에 박는다. C++ 판과 같은 규칙이다.
    fn session_id() -> u32 {
        let mut id = 0u32;
        unsafe {
            let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut id);
        }
        id
    }

    pub fn address(endpoint: Endpoint) -> String {
        let what = match endpoint {
            Endpoint::Editor => "editor",
            Endpoint::App => "app",
        };
        format!(r"\\.\pipe\quriCapture.{what}.{}", session_id())
    }

    /// 파이프 한쪽 끝. `Read`/`Write`를 달아 두어 전문 코드가 유닉스와
    /// 똑같이 돌아간다.
    pub struct Stream {
        handle: HANDLE,
        server_side: bool,
    }

    unsafe impl Send for Stream {}

    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                if self.server_side {
                    let _ = DisconnectNamedPipe(self.handle);
                }
                let _ = CloseHandle(self.handle);
            }
        }
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut read = 0u32;
            unsafe {
                ReadFile(self.handle, Some(buf), Some(&mut read), None)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
            }
            Ok(read as usize)
        }
    }

    impl Write for Stream {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let mut written = 0u32;
            unsafe {
                WriteFile(self.handle, Some(buf), Some(&mut written), None)
                    .map_err(|e| std::io::Error::other(e.to_string()))?;
            }
            Ok(written as usize)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    pub struct Listener {
        endpoint: Endpoint,
    }

    impl Listener {
        /// 명명 파이프는 유닉스 소켓과 달리 **한 번 받을 때마다 인스턴스를
        /// 새로 만든다.** 그래서 bind 시점에 할 일이 없고, `accept`가
        /// 만들고 기다린다.
        pub fn bind(endpoint: Endpoint) -> Result<Listener, String> {
            Ok(Listener { endpoint })
        }

        pub fn accept(&self) -> Result<Stream, String> {
            let name = HSTRING::from(address(self.endpoint));
            unsafe {
                let handle = CreateNamedPipeW(
                    &name,
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    64 * 1024,
                    64 * 1024,
                    0,
                    None,
                );
                if handle.is_invalid() {
                    return Err("명명 파이프를 만들지 못했습니다".into());
                }
                // 이미 붙어 있는 경우도 성공으로 본다 — 접속과 생성 사이에
                // 상대가 먼저 들어오면 그렇게 된다.
                match ConnectNamedPipe(handle, None) {
                    Ok(()) => {}
                    Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
                    Err(e) => {
                        let _ = CloseHandle(handle);
                        return Err(format!("접속을 받지 못했습니다: {e}"));
                    }
                }
                Ok(Stream { handle, server_side: true })
            }
        }

        /// 듣고 있는 스레드를 깨우려고 한 번 접속해 본다.
        pub fn wake_acceptor(&self) {
            let _ = connect(self.endpoint, Duration::from_millis(200));
        }

        pub fn cleanup(&self) {
            // 파이프는 핸들을 닫으면 사라진다. 남는 파일이 없다.
        }
    }

    /// 파이프에 붙는다. **`timeout` 안에서 몇 번이고 다시 시도한다.**
    ///
    /// 유닉스 소켓과 달리 명명 파이프 서버는 `accept` 가 불릴 때마다
    /// 인스턴스를 **새로 만든다**(위 `Listener::accept`). 그래서 한 접속이
    /// 끝나고 서버가 루프를 돌아 다음 인스턴스를 만들기 전까지 **그 이름이
    /// 잠깐 존재하지 않는다.** 그 틈에 들어간 클라이언트는
    /// `ERROR_FILE_NOT_FOUND` 를 받는다.
    ///
    /// 실제로 이것 때문에 **첫 캡처가 편집 창에 넘어가지 않았다.**
    /// `editor_client` 가 `ping` 으로 "떴나" 를 묻고 — 그 ping 이 유일한
    /// 인스턴스를 써 버린다 — 곧바로 그림을 보내는데, 그 사이에 서버가
    /// 아직 다음 인스턴스를 못 만든 것이다. 로그에는 띄운 지 21ms 만에
    /// "지정된 파일을 찾을 수 없습니다" 로 남았다.
    ///
    /// 서버가 다음 인스턴스를 미리 만들어 두게 고치는 길도 있지만, 그러면
    /// `accept` 가 핸들 두 개를 들고 돌아야 해서 구조가 커진다. 클라이언트가
    /// 잠깐 기다렸다 다시 묻는 쪽이 작고, `ERROR_PIPE_BUSY`(다른 클라이언트가
    /// 먼저 붙어 있음)까지 같은 길로 덮인다.
    pub fn connect(endpoint: Endpoint, timeout: Duration) -> Result<Stream, String> {
        let name = HSTRING::from(address(endpoint));
        // 서버가 루프를 한 바퀴 도는 데 드는 시간이라 짧다. 너무 길게 자면
        // 캡처 한 장이 눈에 띄게 늦어진다.
        const RETRY: Duration = Duration::from_millis(5);
        let deadline = std::time::Instant::now() + timeout;

        unsafe {
            let handle = loop {
                match CreateFileW(
                    &name,
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0),
                    None,
                ) {
                    Ok(h) => break h,
                    Err(e) => {
                        let retriable = e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                            || e.code() == ERROR_PIPE_BUSY.to_hresult();
                        if !retriable || std::time::Instant::now() >= deadline {
                            return Err(format!(
                                "{}에 접속하지 못했습니다: {e}",
                                address(endpoint)
                            ));
                        }
                        std::thread::sleep(RETRY);
                    }
                }
            };
            Ok(Stream { handle, server_side: false })
        }
    }

    /// 명명 파이프의 시간 제한은 핸들 단위로 걸 수 없다(겹침 I/O가 필요하다).
    /// 로컬 파이프라 멈추는 일이 사실상 없어 그대로 둔다 — 보내는 쪽이
    /// 죽으면 `ReadFile`이 오류로 끝난다.
    pub fn set_timeouts(_stream: &Stream, _read: Duration, _write: Duration) {}
}

pub use imp::{address, connect, set_timeouts, Listener, Stream};

/// 스트림 하나에 전문을 쓰고 답을 한 바이트 읽는다. 두 OS 공통.
pub fn write_all_and_ack<S: Read + Write>(
    stream: &mut S,
    header: &super::protocol::Header,
    payload: &[u8],
) -> Result<(), String> {
    super::protocol::write_message(stream, header, payload)
        .map_err(|e| format!("전문을 보내지 못했습니다: {e}"))?;
    let mut ack = [0u8; 1];
    stream
        .read_exact(&mut ack)
        .map_err(|e| format!("받았다는 답을 못 받았습니다: {e}"))?;
    match ack[0] {
        super::protocol::ACK => Ok(()),
        super::protocol::NAK => {
            Err("받는 쪽이 전문을 거절했습니다 (버전이 어긋났을 수 있습니다)".into())
        }
        other => Err(format!("알 수 없는 응답 0x{other:02X}")),
    }
}

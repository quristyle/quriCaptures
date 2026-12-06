//! WinHTTP. OS 가 쥔 인증서 저장소와 프록시 설정을 그대로 탄다.

use std::fs;
use std::io::Write;
use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

use super::{split_https, user_agent, OnProgress};

pub fn available() -> bool {
    true // OS 에 들어 있다
}

pub fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    fetch(url, &mut |chunk, _done, _total| {
        buf.extend_from_slice(chunk);
        true
    })?;
    Ok(buf)
}

pub fn download(url: &str, dest: &Path, on: OnProgress<'_>) -> Result<u64, String> {
    let part = dest.with_extension("part");
    if let Some(dir) = part.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let mut f = fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;

    let mut write_err: Option<String> = None;
    let got = fetch(url, &mut |chunk, done, total| {
        if let Err(e) = f.write_all(chunk) {
            write_err = Some(format!("쓰지 못했습니다: {e}"));
            return false;
        }
        on(done, total)
    });

    drop(f);
    let got = match (got, write_err) {
        (_, Some(e)) => {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        (Err(e), _) => {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        (Ok(n), None) => n,
    };

    fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(got)
}

/// 핸들 셋을 반드시 닫게 묶어 둔다. 중간에 `?` 로 빠져나가도 샐 자리가
/// 없도록 — WinHTTP 핸들은 프로세스가 끝날 때까지 남는다.
struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// 한 번 받아 오면서 덩어리마다 `sink(덩어리, 받은누계, 전체)` 를 부른다.
/// `sink` 가 `false` 면 그만둔다.
fn fetch(
    url: &str,
    sink: &mut dyn FnMut(&[u8], u64, u64) -> bool,
) -> Result<u64, String> {
    let (host, path) = split_https(url)?;

    unsafe {
        // 프록시는 OS 설정을 자동으로 따른다. 회사 망에서 쓰는 사람이
        // 따로 넣을 것이 없게.
        let session = Handle(WinHttpOpen(
            &HSTRING::from(user_agent()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("WinHttpOpen 이 거절했습니다".into());
        }

        const HTTPS_PORT: u16 = 443;
        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), HTTPS_PORT, 0));
        if conn.0.is_null() {
            return Err(format!("{host} 에 닿지 못했습니다"));
        }

        let req = Handle(WinHttpOpenRequest(
            conn.0,
            &HSTRING::from("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return Err("요청을 만들지 못했습니다".into());
        }

        // 깃허브 API 는 이 헤더가 있어야 안정된 모양으로 답한다. 자산을
        // 받을 때는 무시되므로 한 벌로 보낸다.
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n"
            .encode_utf16()
            .collect();
        WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0)
            .map_err(|e| format!("보내지 못했습니다: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| format!("답을 받지 못했습니다: {e}"))?;

        let status = query_number(req.0, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if !(200..300).contains(&status) {
            return Err(status_message(status));
        }
        // 길이를 안 주는 서버도 있다. 그때는 0 — 부르는 쪽이 막대 대신
        // 받은 양만 보여 준다.
        let total = query_number(req.0, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as u64;

        let mut buf = vec![0u8; 64 * 1024];
        let mut done: u64 = 0;
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                &mut read,
            )
            .map_err(|e| format!("읽지 못했습니다: {e}"))?;
            if read == 0 {
                break; // 끝
            }
            done += read as u64;
            if !sink(&buf[..read as usize], done, total) {
                return Err("그만뒀습니다".into());
            }
        }

        // 길이를 알려 준 서버인데 모자라게 왔으면 **성공으로 보면 안 된다**.
        // 끊긴 zip 을 풀어 실행 파일을 덮어쓰는 길이 열린다.
        if total > 0 && done != total {
            return Err(format!("{total} 바이트 중 {done} 바이트에서 끊겼습니다"));
        }
        Ok(done)
    }
}

fn query_number(req: *mut core::ffi::c_void, what: u32) -> Option<u32> {
    let mut v: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let mut index = 0u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            what | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut v as *mut u32 as *mut core::ffi::c_void),
            &mut len,
            &mut index,
        )
        .ok()?;
    }
    Some(v)
}

/// 숫자만 보여 주면 무엇을 해야 할지 알 수 없다. 자주 보는 것만 풀어 쓴다.
fn status_message(status: u32) -> String {
    match status {
        403 => "깃허브가 403 으로 막았습니다 (잠시 뒤 다시 — 시간당 요청 수 제한일 수 있습니다)".into(),
        404 => "그런 릴리스가 없습니다 (404)".into(),
        0 => "응답 코드를 읽지 못했습니다".into(),
        s => format!("서버가 {s} 로 답했습니다"),
    }
}

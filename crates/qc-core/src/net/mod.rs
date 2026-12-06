//! 바깥에서 파일 하나 받아 오는 길. 업데이트 확인·내려받기에만 쓴다.
//!
//! ## 왜 HTTP 크레이트를 들이지 않았나
//!
//! `ureq` + `rustls` 하나면 두 OS 가 같은 코드를 쓴다. 그런데 rustls 의
//! 암호 뒷단(`ring` · `aws-lc-rs`)이 **빌드에 C 컴파일러와 nasm/cmake 를
//! 끌어온다.** 이 프로젝트가 내건 두 약속이 거기서 깨진다 —
//! "Windows 에 따로 깔 것이 없다" 와 "apt 로 깔 것이 하나도 없다".
//! `native-tls` 는 Windows 는 깔끔하지만 리눅스에서 libssl-dev 를 부른다.
//!
//! 그래서 **OS 가 이미 들고 있는 것**을 쓴다. 이 저장소가 대화상자(zenity)
//! 와 폴더 열기(xdg-open)에서 이미 쓰고 있는 방식 그대로다.
//!
//! | | 쓰는 것 | 인증서 |
//! |---|---|---|
//! | Windows | WinHTTP (`windows` 크레이트에 이미 있다) | OS 저장소 |
//! | 리눅스 | `curl` 또는 `wget` | OS 저장소 |
//!
//! 리눅스 쪽은 둘 다 없을 수 있다. 그때는 **거짓말하지 않고** 그렇다고
//! 말한다 — 부르는 쪽이 "브라우저에서 받으세요" 로 떨어진다.

use std::path::Path;

#[cfg(windows)]
#[path = "win.rs"]
mod imp;

#[cfg(unix)]
#[path = "unix.rs"]
mod imp;

/// 내려받는 동안 몇 번이고 불린다. `false` 를 돌려주면 그만둔다.
///
/// `total` 이 0 이면 서버가 길이를 알려 주지 않은 것이다 — 진행률 막대
/// 대신 받은 양만 보여 주어야 한다.
pub type OnProgress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

/// 작은 응답 하나를 통째로 읽는다. 릴리스 목록(JSON)용이다.
///
/// 큰 파일에 쓰지 말 것 — 전부 메모리에 올린다.
pub fn get(url: &str) -> Result<Vec<u8>, String> {
    imp::get(url)
}

/// 파일로 내려받는다. 돌려주는 값은 **실제로 받은 바이트 수**다.
///
/// 받다 만 파일이 남지 않도록 `.part` 에 받고 끝에서 옮긴다. 도중에
/// 그만두면(`on` 이 `false`) `.part` 를 지우고 `Err` 로 돌아간다.
pub fn download(url: &str, dest: &Path, on: OnProgress<'_>) -> Result<u64, String> {
    imp::download(url, dest, on)
}

/// 이 길을 쓸 수 있는지. 리눅스에서 `curl` 도 `wget` 도 없으면 거짓이다.
pub fn available() -> bool {
    imp::available()
}

/// `https://host/path` 를 (host, path) 로 가른다.
///
/// 스킴은 **https 만** 받는다. 업데이트는 내려받은 것을 그대로 실행하는
/// 길이라 평문으로 받을 이유가 없다.
pub(crate) fn split_https(url: &str) -> Result<(&str, &str), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("https 주소가 아닙니다: {url}"))?;
    match rest.find('/') {
        Some(i) => Ok((&rest[..i], &rest[i..])),
        None => Ok((rest, "/")),
    }
}

/// 보내는 이름. 깃허브 API 는 User-Agent 가 없으면 403 으로 막는다.
pub(crate) fn user_agent() -> String {
    format!("quriCapture/{}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 주소를_호스트와_경로로_가른다() {
        assert_eq!(split_https("https://api.github.com/repos/a/b").unwrap(),
                   ("api.github.com", "/repos/a/b"));
        assert_eq!(split_https("https://example.com").unwrap(), ("example.com", "/"));
        assert!(split_https("http://example.com").is_err());
        assert!(split_https("ftp://example.com").is_err());
    }
}

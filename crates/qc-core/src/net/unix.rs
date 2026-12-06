//! 리눅스 쪽. `curl` 또는 `wget` 을 부른다.
//!
//! 직접 TLS 를 하지 않는 이유는 [`super`] 머리말에 적었다. 둘 다 없는
//! 기계가 있을 수 있으므로 [`available`] 이 그것을 먼저 말해 준다 —
//! 조용히 실패하면 "업데이트가 없다" 처럼 보인다.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{user_agent, OnProgress};

/// 어느 것을 쓸지. 매번 PATH 를 뒤지지 않게 한 번만 고른다.
fn tool() -> Option<&'static str> {
    for c in ["curl", "wget"] {
        if which(c) {
            return Some(c);
        }
    }
    None
}

fn which(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|p| p.join(name).is_file()))
        .unwrap_or(false)
}

pub fn available() -> bool {
    tool().is_some()
}

fn no_tool() -> String {
    "curl 도 wget 도 없습니다 — 브라우저에서 내려받아 주세요".to_string()
}

pub fn get(url: &str) -> Result<Vec<u8>, String> {
    super::split_https(url)?; // https 가 아니면 여기서 걸린다
    let tool = tool().ok_or_else(no_tool)?;
    let ua = user_agent();

    let out = match tool {
        "curl" => Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error", "--max-time", "30"])
            .args(["-A", &ua, "-H", "Accept: application/vnd.github+json"])
            .arg(url)
            .output(),
        _ => Command::new("wget")
            .args(["-q", "-O", "-", "--timeout=30"])
            .args(["-U", &ua, "--header=Accept: application/vnd.github+json"])
            .arg(url)
            .output(),
    }
    .map_err(|e| format!("{tool} 을 돌리지 못했습니다: {e}"))?;

    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if why.is_empty() { format!("{tool} 이 실패했습니다") } else { why });
    }
    Ok(out.stdout)
}

pub fn download(url: &str, dest: &Path, on: OnProgress<'_>) -> Result<u64, String> {
    super::split_https(url)?;
    let tool = tool().ok_or_else(no_tool)?;
    let ua = user_agent();

    let part = dest.with_extension("part");
    if let Some(dir) = part.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::remove_file(&part);

    let mut child = match tool {
        "curl" => Command::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error"])
            .args(["-A", &ua])
            .arg("-o")
            .arg(&part)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn(),
        _ => Command::new("wget")
            .args(["-q", "-U", &ua])
            .arg("-O")
            .arg(&part)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn(),
    }
    .map_err(|e| format!("{tool} 을 돌리지 못했습니다: {e}"))?;

    // 진행률은 **파일 크기를 들여다보는 것**으로 낸다. curl 의 진행 막대를
    // 받아 파싱하는 길도 있지만, 그쪽은 터미널 폭과 로캘에 따라 모양이
    // 달라져서 깨지기 쉽다. 전체 크기는 부르는 쪽이 이미 API 에서 받아
    // 알고 있으므로 여기서는 받은 양만 말한다 (`total` 0).
    loop {
        match child.try_wait() {
            Err(e) => return Err(format!("{tool} 을 기다리지 못했습니다: {e}")),
            Ok(Some(status)) => {
                if !status.success() {
                    let mut why = String::new();
                    if let Some(mut err) = child.stderr.take() {
                        use std::io::Read;
                        let _ = err.read_to_string(&mut why);
                    }
                    let _ = std::fs::remove_file(&part);
                    let why = why.trim().to_string();
                    return Err(if why.is_empty() { format!("{tool} 이 실패했습니다") } else { why });
                }
                break;
            }
            Ok(None) => {
                let done = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                if !on(done, 0) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&part);
                    return Err("그만뒀습니다".into());
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }

    let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    std::fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(got)
}

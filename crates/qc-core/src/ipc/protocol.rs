//! 캡처 프로세스 ↔ 편집 프로세스 사이의 전문(電文) 규약.
//!
//! Windows 판은 명명 파이프를 썼다. 여기서는 **유닉스 도메인 소켓**이다.
//! 성질이 거의 같고 — 로컬 전용, 스트림, 권한이 파일시스템으로 걸린다 —
//! `$XDG_RUNTIME_DIR` 아래 0700 디렉터리에 두므로 다른 사용자가 열 수 없다.
//! 로그인 세션마다 디렉터리가 다르니, 원격 데스크톱으로 두 사람이 들어와
//! 있어도 서로의 편집 창으로 캡처가 넘어가지 않는다.
//!
//! 두 실행 파일은 같은 폴더에 놓이지만 한쪽만 새것일 수 있다(빌드 중 편집
//! 창이 떠 있었다든지). 그래서 매직과 버전을 전문 앞머리에 박아 두고 서로
//! 확인한다. 어긋나면 조용히 무시하는 대신 로그를 남기고 거절한다 —
//! 픽셀 수백 MB를 엉뚱하게 해석하는 것보다 낫다.

use std::io::{Read, Write};

use crate::image::CpuImage;

/// 'QCP1' (리틀엔디언)
pub const MAGIC: u32 = 0x3150_4351;
pub const VERSION: u32 = 1;

/// 전문 하나의 payload 상한. 망가진 헤더 하나로 수 GB를 할당하지 않기 위한
/// 안전장치다. 8K 모니터 두 대를 합쳐도(15360×4320 RGBA = 253MB) 들어간다.
pub const MAX_PAYLOAD: u32 = 512 * 1024 * 1024;

/// 전문을 다 받아 처리한 뒤 서버가 돌려보내는 한 바이트.
///
/// 이게 없으면 "저쪽이 받았다"를 알 방법이 없다. 쓰고 바로 닫으면 커널
/// 버퍼에 남은 채로 성공처럼 보인다. 한 바이트를 되읽으면 그 경합이
/// 통째로 사라지고, 편집 창을 못 띄웠을 때 캡처가 평소 경로(클립보드·파일)로
/// 빠짐없이 돌아갈 수 있다.
pub const ACK: u8 = 0x06;
pub const NAK: u8 = 0x15;

pub const HEADER_BYTES: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum MsgType {
    /// 캡처 → 편집 : 이미지 한 장을 새 탭으로 연다
    OpenImage = 1,
    /// 캡처 → 편집 : 살아 있는지만 본다 (payload 없음)
    Ping = 2,
    /// 캡처 → 편집 : 창을 앞으로 가져온다
    Raise = 3,
    /// 캡처 → 편집 : 캡처하는 동안 창을 치웠다 되돌린다 (value 0=숨김, 1=보임)
    ///
    /// 편집 창이 다른 프로세스라서 캡처 쪽이 직접 숨길 수 없다. 영역을
    /// 고르는 화면 위에 편집 창이 떠 있으면 **찍으려는 것을 가린다.**
    SetVisible = 4,
    /// 캡처 → 편집 : 편집 창을 늘 위에 둘지 (value 0=끔, 1=켬)
    ///
    /// 설정은 캡처 프로세스가 쥐고 있다. 편집 창은 뜰 때 한 번 읽을 뿐이라
    /// 떠 있는 동안 바뀐 것은 이것으로 알려 준다.
    SetOnTop = 5,
    /// 편집 → 캡처 : 편집 창에서 바꾼 설정값
    PrefsUpdate = 10,
    /// 아무나 → 캡처 : 단축키 대신 캡처를 시킨다 (CLI에서 들어온다)
    TriggerCapture = 20,
    /// 아무나 → 캡처 : 설정 창을 연다
    ShowSettings = 21,
    /// 아무나 → 캡처 : 끝낸다
    Quit = 22,
    /// 아무나 → 캡처 : 최근 캡처 목록을 연다
    ShowHistory = 23,
}

impl MsgType {
    pub fn from_u32(v: u32) -> Option<MsgType> {
        Some(match v {
            1 => MsgType::OpenImage,
            2 => MsgType::Ping,
            3 => MsgType::Raise,
            4 => MsgType::SetVisible,
            5 => MsgType::SetOnTop,
            10 => MsgType::PrefsUpdate,
            20 => MsgType::TriggerCapture,
            21 => MsgType::ShowSettings,
            23 => MsgType::ShowHistory,
            22 => MsgType::Quit,
            _ => return None,
        })
    }
}

// ---------------------------------------------------------------------------
// 글자와 픽셀의 표현 — 여기만 OS를 탄다
//
// Windows에서는 **기존 C++ 캡처 본체와 같은 전문을 주고받아야** 편집기만
// 바꿔 끼울 수 있다. 그쪽은 글자를 `wchar_t`(UTF-16)로 세고, 픽셀을
// BGRA 순서로 보낸다. 우리 내부 표현은 UTF-8과 RGBA라 경계에서 돌린다.
//
// 헤더의 28번째 칸은 두 판에서 같은 자리지만 **단위가 다르다** — 유닉스는
// 바이트 수, Windows는 wchar_t 개수다. 이 한 줄을 놓치면 픽셀이 시작하는
// 자리가 어긋나 그림이 통째로 깨진다.
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn encode_text(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}
#[cfg(unix)]
fn text_units(text: &str) -> u32 {
    text.len() as u32
}
#[cfg(unix)]
fn text_byte_len(units: u32) -> usize {
    units as usize
}
#[cfg(unix)]
fn decode_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn encode_text(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}
#[cfg(windows)]
fn text_units(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}
#[cfg(windows)]
fn text_byte_len(units: u32) -> usize {
    units as usize * 2
}
#[cfg(windows)]
fn decode_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

/// 전문에 실리는 픽셀 순서를 우리 내부 표현(RGBA)으로, 또는 그 반대로.
///
/// 유닉스에서는 양쪽 다 RGBA라 할 일이 없다. Windows에서는 C++ 판이
/// BGRA로 주고받으므로 경계에서 바꾼다. 제자리에서 바꾸므로 8MB짜리
/// 버퍼를 한 번 더 복사하지 않는다.
#[cfg(unix)]
fn swap_pixel_order(_pixels: &mut [u8]) {}

#[cfg(windows)]
fn swap_pixel_order(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

/// payload 배치: `[text 칸][픽셀 바이트]`
/// 문자열에 널 종료를 넣지 않는다 — 길이를 헤더가 들고 있다.
#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub magic: u32,
    pub version: u32,
    pub msg_type: u32,
    pub payload_bytes: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub text_bytes: u32,
    /// 범용 정수 (PrefsUpdate의 stroke_smoothing, TriggerCapture의 모드)
    pub value: i32,
    pub reserved: [u32; 3],
}

impl Default for Header {
    fn default() -> Self {
        Self {
            magic: MAGIC,
            version: VERSION,
            msg_type: 0,
            payload_bytes: 0,
            width: 0,
            height: 0,
            stride: 0,
            text_bytes: 0,
            value: 0,
            reserved: [0; 3],
        }
    }
}

impl Header {
    pub fn to_bytes(&self) -> [u8; HEADER_BYTES] {
        let mut b = [0u8; HEADER_BYTES];
        let mut put = |off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(0, self.magic);
        put(4, self.version);
        put(8, self.msg_type);
        put(12, self.payload_bytes);
        put(16, self.width);
        put(20, self.height);
        put(24, self.stride);
        put(28, self.text_bytes);
        put(32, self.value as u32);
        put(36, self.reserved[0]);
        put(40, self.reserved[1]);
        put(44, self.reserved[2]);
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Header, String> {
        if b.len() < HEADER_BYTES {
            return Err("헤더가 짧습니다".into());
        }
        let get = |off: usize| u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]);
        let h = Header {
            magic: get(0),
            version: get(4),
            msg_type: get(8),
            payload_bytes: get(12),
            width: get(16),
            height: get(20),
            stride: get(24),
            text_bytes: get(28),
            value: get(32) as i32,
            reserved: [get(36), get(40), get(44)],
        };
        if h.magic != MAGIC {
            return Err(format!("전문 매직이 다릅니다 (0x{:08X})", h.magic));
        }
        if h.version != VERSION {
            return Err(format!(
                "전문 버전이 다릅니다 (받은 것 {}, 내 것 {}) — 두 실행 파일의 빌드가 어긋났습니다",
                h.version, VERSION
            ));
        }
        if h.payload_bytes > MAX_PAYLOAD {
            return Err(format!("payload가 너무 큽니다 ({} 바이트)", h.payload_bytes));
        }
        Ok(h)
    }
}

/// 받아 둔 전문 한 건.
pub struct Message {
    pub header: Header,
    pub payload: Vec<u8>,
}

impl Message {
    pub fn msg_type(&self) -> Option<MsgType> {
        MsgType::from_u32(self.header.msg_type)
    }

    /// payload 앞머리의 문자열.
    pub fn text(&self) -> String {
        let n = text_byte_len(self.header.text_bytes).min(self.payload.len());
        decode_text(&self.payload[..n])
    }

    /// 문자열 뒤의 픽셀을 이미지로 묶어 돌려준다.
    pub fn image(&self) -> Option<CpuImage> {
        let off = text_byte_len(self.header.text_bytes);
        if self.header.width == 0 || self.header.height == 0 || off > self.payload.len() {
            return None;
        }
        let need = (self.header.stride as usize) * (self.header.height as usize);
        let pixels = &self.payload[off..];
        if pixels.len() < need {
            return None;
        }
        let mut pixels = pixels[..need].to_vec();
        swap_pixel_order(&mut pixels);
        Some(CpuImage {
            pixels,
            width: self.header.width,
            height: self.header.height,
            stride: self.header.stride,
        })
    }

    pub fn value(&self) -> i32 {
        self.header.value
    }
}

/// 보낼 전문 하나를 짓는다.
pub fn build(msg_type: MsgType, text: &str, image: Option<&CpuImage>, value: i32) -> (Header, Vec<u8>) {
    let encoded = encode_text(text);
    let mut payload = Vec::with_capacity(encoded.len() + image.map_or(0, |i| i.pixels.len()));
    payload.extend_from_slice(&encoded);

    let mut h = Header {
        msg_type: msg_type as u32,
        text_bytes: text_units(text),
        value,
        ..Default::default()
    };
    if let Some(img) = image {
        // 받는 쪽이 빈틈 없는 버퍼를 전제한다. 보내기 전에 한 번 좁힌다.
        let mut tight;
        let src = if img.stride == img.width * 4 {
            img
        } else {
            tight = img.clone();
            tight.compact();
            &tight
        };
        h.width = src.width;
        h.height = src.height;
        h.stride = src.stride;
        let start = payload.len();
        payload.extend_from_slice(&src.pixels);
        swap_pixel_order(&mut payload[start..]);
    }
    h.payload_bytes = payload.len() as u32;
    (h, payload)
}

// --- 읽고 쓰기 -------------------------------------------------------------

pub fn write_message<W: Write>(w: &mut W, header: &Header, payload: &[u8]) -> std::io::Result<()> {
    w.write_all(&header.to_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

pub fn read_message<R: Read>(r: &mut R) -> Result<Message, String> {
    let mut hb = [0u8; HEADER_BYTES];
    r.read_exact(&mut hb).map_err(|e| format!("헤더를 읽지 못했습니다: {e}"))?;
    let header = Header::from_bytes(&hb)?;
    let mut payload = vec![0u8; header.payload_bytes as usize];
    if !payload.is_empty() {
        r.read_exact(&mut payload)
            .map_err(|e| format!("payload {}바이트를 읽지 못했습니다: {e}", header.payload_bytes))?;
    }
    Ok(Message { header, payload })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let h = Header { msg_type: 1, width: 1920, height: 1080, stride: 7680, value: -3, ..Default::default() };
        let back = Header::from_bytes(&h.to_bytes()).unwrap();
        assert_eq!(back.width, 1920);
        assert_eq!(back.stride, 7680);
        assert_eq!(back.value, -3);
    }

    #[test]
    fn version_mismatch_is_rejected() {
        let mut h = Header::default();
        h.version = 99;
        let err = Header::from_bytes(&h.to_bytes()).unwrap_err();
        assert!(err.contains("버전"), "{err}");
    }

    #[test]
    fn message_carries_image_and_text() {
        let mut img = CpuImage::new(4, 3);
        img.row_mut(1)[0] = 200;
        let (h, p) = build(MsgType::OpenImage, "영역 800×600", Some(&img), 0);
        let msg = Message { header: h, payload: p };
        assert_eq!(msg.text(), "영역 800×600");
        let back = msg.image().unwrap();
        assert_eq!((back.width, back.height), (4, 3));
        assert_eq!(back.row(1)[0], 200);
    }
}

//! X11 클립보드. Windows 판의 ClipboardWriter 자리.
//!
//! ## 왜 이렇게 긴가
//!
//! Windows에서 클립보드는 **창고**다. `SetClipboardData`로 넣어 두면 OS가
//! 들고 있고, 내 프로그램이 끝나도 남는다. X11에서 클립보드는 **약속**이다.
//! "내가 CLIPBOARD 셀렉션의 주인이다"라고 선언해 두면, 붙여 넣으려는 쪽이
//! 그때 나에게 물어보고 나는 그때 데이터를 건넨다. 그래서:
//!
//! - 데이터를 미리 굽지 않고 **요청이 올 때 굽는다**. 캡처마다 PNG 인코딩
//!   40ms를 치르지 않아도 되고, 어차피 붙여 넣지 않는 캡처가 대부분이다.
//! - 받는 쪽이 원하는 형식을 고를 수 있다(`TARGETS`). GIMP는 `image/png`,
//!   LibreOffice는 `image/bmp`를 좋아하는 식으로 제각각이다.
//! - **프로그램이 끝나면 클립보드도 비워진다.** 이것만은 어쩔 수 없는
//!   구조적 차이라, 끝내기 직전에 클립보드 관리자에게 넘겨 달라고 부탁한다
//!   (`SAVE_TARGETS`). 관리자가 없으면 정말로 사라진다.
//!
//! ## 큰 데이터
//!
//! 4K 캡처 PNG는 몇 MB가 된다. X 속성 하나에 그만큼을 한 번에 넣는 것을
//! 못 견디는 클라이언트가 있어서, 일정 크기를 넘으면 `INCR` 규약으로
//! 나눠 보낸다 — 받는 쪽이 속성을 지울 때마다 다음 조각을 넣는 방식이다.

use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property,
    PropertyNotifyEvent, SelectionClearEvent, SelectionNotifyEvent, SelectionRequestEvent,
    Timestamp, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

use qc_core::image::CpuImage;
use super::conn::SharedX11;
use qc_core::io::{image_encoder, ImageFormat};
use qc_core::{qc_debug, qc_info, qc_warn};

/// 이 크기를 넘으면 `INCR`로 나눠 보낸다.
const INCR_THRESHOLD: usize = 192 * 1024;
/// 한 조각 크기.
const INCR_CHUNK: usize = 128 * 1024;

/// 진행 중인 조각 전송 한 건.
struct IncrTransfer {
    requestor: Window,
    property: Atom,
    data: Vec<u8>,
    sent: usize,
    target: Atom,
}

pub struct Clipboard {
    x11: SharedX11,
    /// 셀렉션 주인 노릇을 할 보이지 않는 창.
    window: Window,
    /// 지금 들고 있는 그림. 없으면 주인이 아니다.
    image: Option<CpuImage>,
    /// 지금 들고 있는 텍스트(OCR 결과 복사 등).
    text: Option<String>,
    /// 파일로도 저장했으면 그 경로 — 파일 관리자에 붙여 넣기용.
    file_uri: Option<String>,
    /// 형식별로 구운 결과. 요청이 올 때 굽고 그 뒤로는 재사용한다.
    cache: HashMap<Atom, Vec<u8>>,
    incr: Vec<IncrTransfer>,
    owned_at: Timestamp,
}

impl Clipboard {
    pub fn new(x11: SharedX11) -> Result<Clipboard, String> {
        let window = x11.conn.generate_id().map_err(|e| format!("클립보드 창 식별자: {e}"))?;
        x11.conn
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                x11.root,
                -100,
                -100,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                // PropertyChange를 받아야 INCR 전송에서 "다음 조각 주세요"를
                // 알 수 있다.
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .map_err(|e| format!("클립보드 창을 만들지 못했습니다: {e}"))?;
        let _ = x11.conn.flush();
        Ok(Clipboard {
            x11,
            window,
            image: None,
            text: None,
            file_uri: None,
            cache: HashMap::new(),
            incr: Vec::new(),
            owned_at: x11rb::CURRENT_TIME,
        })
    }

    pub fn window(&self) -> Window {
        self.window
    }

    pub fn has_image(&self) -> bool {
        self.image.is_some()
    }

    /// 그림을 클립보드에 올린다. **굽지 않는다** — 요청이 올 때 굽는다.
    ///
    /// `time`은 지금 처리 중인 X 이벤트의 시각이다. 셀렉션 주인을 바꿀 때
    /// 정확한 시각을 주지 않으면 서버가 거절할 수 있고, 나중에 들어온 쪽이
    /// 이기는 규칙이 어긋난다.
    pub fn set_image(&mut self, image: CpuImage, file_uri: Option<String>, time: Timestamp) -> Result<(), String> {
        if !image.is_valid() {
            return Err("빈 이미지는 클립보드에 넣을 수 없습니다".into());
        }
        self.image = Some(image);
        self.text = None;
        self.file_uri = file_uri;
        self.cache.clear();
        self.incr.clear();

        let time = if time == 0 { self.server_time() } else { time };
        self.x11
            .conn
            .set_selection_owner(self.window, self.x11.atoms.CLIPBOARD, time)
            .map_err(|e| format!("클립보드 주인이 되지 못했습니다: {e}"))?;
        let _ = self.x11.conn.flush();

        // 정말로 주인이 됐는지 확인한다. 다른 앱이 같은 찰나에 가져갔을 수 있다.
        let owner = self
            .x11
            .conn
            .get_selection_owner(self.x11.atoms.CLIPBOARD)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.owner);
        if owner != Some(self.window) {
            self.image = None;
            return Err("클립보드 주인이 되지 못했습니다 (다른 프로그램이 먼저 가져갔습니다)".into());
        }
        self.owned_at = time;
        qc_debug!("클립보드 주인이 되었습니다 (t={time})");
        Ok(())
    }

    /// 텍스트를 클립보드에 올린다. OCR 결과 복사 등에 쓴다.
    pub fn set_text(&mut self, text: String, time: Timestamp) -> Result<(), String> {
        self.image = None;
        self.file_uri = None;
        self.text = Some(text);
        self.cache.clear();
        self.incr.clear();

        let time = if time == 0 { self.server_time() } else { time };
        self.x11
            .conn
            .set_selection_owner(self.window, self.x11.atoms.CLIPBOARD, time)
            .map_err(|e| format!("클립보드 주인이 되지 못했습니다: {e}"))?;
        let _ = self.x11.conn.flush();

        let owner = self
            .x11
            .conn
            .get_selection_owner(self.x11.atoms.CLIPBOARD)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.owner);
        if owner != Some(self.window) {
            self.text = None;
            return Err("클립보드 주인이 되지 못했습니다 (다른 프로그램이 먼저 가져갔습니다)".into());
        }
        self.owned_at = time;
        qc_debug!("텍스트 클립보드 주인이 되었습니다 (t={time})");
        Ok(())
    }

    /// 지금 서버 시각 한 개를 얻는다. 길이 0짜리 속성을 덧붙이면
    /// PropertyNotify가 오는데, 그 이벤트의 시각이 곧 서버 시각이다.
    /// X11에서 시각을 얻는 표준 수법이다.
    fn server_time(&self) -> Timestamp {
        let _ = self.x11.conn.change_property8(
            PropMode::APPEND,
            self.window,
            self.x11.atoms.QC_SELECTION_TARGET,
            AtomEnum::STRING,
            &[],
        );
        let _ = self.x11.conn.flush();
        for _ in 0..50 {
            if let Ok(Some(Event::PropertyNotify(e))) = self.x11.conn.poll_for_event() {
                if e.window == self.window {
                    return e.time;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        x11rb::CURRENT_TIME
    }

    /// 우리가 내놓을 수 있는 형식들.
    fn targets(&self) -> Vec<Atom> {
        let a = &self.x11.atoms;
        let mut v = vec![a.TARGETS, a.TIMESTAMP, a.MULTIPLE, a.SAVE_TARGETS];
        if self.image.is_some() {
            // 앞쪽이 우선이다. 대부분의 앱이 TARGETS 목록을 위에서부터 보고
            // 자기가 아는 첫 번째를 고른다 — PNG가 무손실이라 먼저 둔다.
            v.push(a.image_png);
            v.push(a.png_upper);
            v.push(a.image_bmp);
            v.push(a.image_jpeg);
        }
        if self.text.is_some() {
            v.push(a.UTF8_STRING);
            v.push(a.text_plain_utf8);
            v.push(a.text_plain);
            v.push(AtomEnum::STRING.into());
        }
        if self.file_uri.is_some() {
            v.push(a.text_uri_list);
        }
        v
    }

    /// 그 형식으로 구운 바이트. 처음 물어볼 때만 굽는다.
    fn data_for(&mut self, target: Atom) -> Option<Vec<u8>> {
        if let Some(cached) = self.cache.get(&target) {
            return Some(cached.clone());
        }
        let a = self.x11.atoms;
        let bytes = if target == a.text_uri_list {
            self.file_uri.as_ref().map(|u| u.as_bytes().to_vec())
        } else if target == a.UTF8_STRING
            || target == a.text_plain_utf8
            || target == a.text_plain
            || target == u32::from(AtomEnum::STRING)
        {
            self.text.as_ref().map(|t| t.as_bytes().to_vec())
        } else {
            let image = self.image.as_ref()?;
            let format = if target == a.image_png || target == a.png_upper {
                ImageFormat::Png
            } else if target == a.image_bmp {
                ImageFormat::Bmp
            } else if target == a.image_jpeg {
                ImageFormat::Jpeg
            } else {
                return None;
            };
            let started = std::time::Instant::now();
            match image_encoder::encode(image, format, 92) {
                Ok(b) => {
                    qc_debug!(
                        "클립보드용 {} 인코딩 {:.1}ms ({} KB)",
                        format.label(),
                        started.elapsed().as_secs_f64() * 1000.0,
                        b.len() / 1024
                    );
                    Some(b)
                }
                Err(e) => {
                    qc_warn!("클립보드용 인코딩 실패: {e}");
                    None
                }
            }
        }?;
        self.cache.insert(target, bytes.clone());
        Some(bytes)
    }

    /// 이벤트 하나를 처리한다. 우리 것이면 `true`.
    pub fn handle_event(&mut self, event: &Event) -> bool {
        match event {
            Event::SelectionRequest(e) => {
                self.on_request(e);
                true
            }
            Event::SelectionClear(e) => {
                self.on_clear(e);
                true
            }
            Event::PropertyNotify(e) if e.state == Property::DELETE => self.on_property_delete(e),
            _ => false,
        }
    }

    fn on_clear(&mut self, e: &SelectionClearEvent) {
        if e.owner != self.window {
            return;
        }
        // 다른 프로그램이 클립보드를 가져갔다. 들고 있던 것을 놓는다 —
        // 수십 MB를 아무도 안 쓰는 채로 쥐고 있을 이유가 없다.
        qc_debug!("클립보드 주인 자리를 넘겼습니다");
        self.image = None;
        self.text = None;
        self.file_uri = None;
        self.cache.clear();
        self.incr.clear();
    }

    fn on_request(&mut self, e: &SelectionRequestEvent) {
        let a = self.x11.atoms;
        // property가 0인 것은 아주 오래된 클라이언트의 관례다. target을 쓴다.
        let property = if e.property == x11rb::NONE { e.target } else { e.property };

        let ok = if e.target == a.TARGETS {
            let list = self.targets();
            self.put_property32(e.requestor, property, AtomEnum::ATOM.into(), &list)
        } else if e.target == a.TIMESTAMP {
            self.put_property32(e.requestor, property, AtomEnum::INTEGER.into(), &[self.owned_at])
        } else if e.target == a.SAVE_TARGETS {
            // 클립보드 관리자가 "저장하겠다"고 온 것. 아무것도 안 넣고
            // 성공만 알려 주면 관리자가 TARGETS부터 다시 물어본다.
            self.put_property8(e.requestor, property, AtomEnum::ATOM.into(), &[])
        } else if e.target == a.MULTIPLE {
            self.handle_multiple(e, property)
        } else {
            match self.data_for(e.target) {
                Some(bytes) => self.send_bytes(e.requestor, property, e.target, bytes),
                None => false,
            }
        };

        self.notify(e, if ok { property } else { x11rb::NONE });
    }

    /// 한 번에 여러 형식을 달라는 요청. 속성에 (target, property) 쌍이
    /// 줄줄이 들어 있고, 못 주는 것은 property 자리를 0으로 바꿔 돌려준다.
    fn handle_multiple(&mut self, e: &SelectionRequestEvent, property: Atom) -> bool {
        let Some(mut pairs) = self
            .x11
            .conn
            .get_property(false, e.requestor, property, self.x11.atoms.ATOM_PAIR, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect::<Vec<u32>>()))
        else {
            return false;
        };

        let mut any = false;
        for i in (0..pairs.len().saturating_sub(1)).step_by(2) {
            let target = pairs[i];
            let prop = pairs[i + 1];
            let sent = match self.data_for(target) {
                Some(bytes) => self.send_bytes(e.requestor, prop, target, bytes),
                None => false,
            };
            if sent {
                any = true;
            } else {
                pairs[i + 1] = x11rb::NONE;
            }
        }
        let _ = self.x11.conn.change_property32(
            PropMode::REPLACE,
            e.requestor,
            property,
            self.x11.atoms.ATOM_PAIR,
            &pairs,
        );
        any
    }

    fn send_bytes(&mut self, requestor: Window, property: Atom, target: Atom, bytes: Vec<u8>) -> bool {
        if bytes.len() <= INCR_THRESHOLD {
            return self.put_property8(requestor, property, target, &bytes);
        }

        // INCR: 전체 크기를 먼저 알리고, 상대가 속성을 지울 때마다 조각을 넣는다.
        qc_debug!("클립보드 {}KB — INCR로 나눠 보냅니다", bytes.len() / 1024);
        let total = [bytes.len() as u32];
        if self
            .x11
            .conn
            .change_property32(PropMode::REPLACE, requestor, property, self.x11.atoms.INCR, &total)
            .is_err()
        {
            return false;
        }
        // 상대 창의 PropertyNotify를 받아야 다음 조각을 넣을 때를 안다.
        let _ = self.x11.conn.change_window_attributes(
            requestor,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                .event_mask(EventMask::PROPERTY_CHANGE),
        );
        self.incr.push(IncrTransfer { requestor, property, data: bytes, sent: 0, target });
        let _ = self.x11.conn.flush();
        true
    }

    fn on_property_delete(&mut self, e: &PropertyNotifyEvent) -> bool {
        let Some(idx) = self
            .incr
            .iter()
            .position(|t| t.requestor == e.window && t.property == e.atom)
        else {
            return false;
        };

        let done = {
            let t = &mut self.incr[idx];
            let remaining = t.data.len() - t.sent;
            let n = remaining.min(INCR_CHUNK);
            let chunk = t.data[t.sent..t.sent + n].to_vec();
            let target = t.target;
            let requestor = t.requestor;
            let property = t.property;
            t.sent += n;

            let _ = self.x11.conn.change_property8(
                PropMode::REPLACE,
                requestor,
                property,
                target,
                &chunk,
            );
            // 길이 0짜리를 넣으면 "끝"이라는 뜻이다.
            n == 0
        };
        let _ = self.x11.conn.flush();

        if done {
            qc_debug!("INCR 전송 완료");
            self.incr.remove(idx);
        }
        true
    }

    fn put_property8(&self, requestor: Window, property: Atom, target: Atom, bytes: &[u8]) -> bool {
        self.x11
            .conn
            .change_property8(PropMode::REPLACE, requestor, property, target, bytes)
            .is_ok()
    }

    fn put_property32(&self, requestor: Window, property: Atom, target: Atom, values: &[u32]) -> bool {
        self.x11
            .conn
            .change_property32(PropMode::REPLACE, requestor, property, target, values)
            .is_ok()
    }

    fn notify(&self, e: &SelectionRequestEvent, property: Atom) {
        let ev = SelectionNotifyEvent {
            response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: e.time,
            requestor: e.requestor,
            selection: e.selection,
            target: e.target,
            property,
        };
        let _ = self
            .x11
            .conn
            .send_event(false, e.requestor, EventMask::NO_EVENT, ev);
        let _ = self.x11.conn.flush();
    }

    /// 끝내기 직전에 클립보드 관리자에게 넘긴다.
    ///
    /// X11 클립보드는 주인이 사라지면 같이 사라진다. GNOME에서는 셸이
    /// 관리자 노릇을 하므로 대개 살아남지만, 관리자가 없는 환경에서는
    /// 정말로 없어진다 — 그건 구조상 어쩔 수 없다.
    pub fn save_to_manager(&mut self) {
        if self.image.is_none() && self.text.is_none() {
            return;
        }
        let owner = self
            .x11
            .conn
            .get_selection_owner(self.x11.atoms.CLIPBOARD_MANAGER)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.owner)
            .unwrap_or(0);
        if owner == 0 {
            qc_info!("클립보드 관리자가 없어 복사해 둔 내용은 프로그램을 끄면 사라집니다");
            return;
        }

        // 관리자에게 "이 형식들을 저장해 달라"고 부탁한다.
        let list: Vec<Atom> = if self.image.is_some() {
            vec![self.x11.atoms.image_png, self.x11.atoms.image_bmp]
        } else {
            vec![self.x11.atoms.UTF8_STRING, self.x11.atoms.text_plain_utf8]
        };
        let _ = self.x11.conn.change_property32(
            PropMode::REPLACE,
            self.window,
            self.x11.atoms.QC_SELECTION_TARGET,
            AtomEnum::ATOM,
            &list,
        );
        let _ = self.x11.conn.convert_selection(
            self.window,
            self.x11.atoms.CLIPBOARD_MANAGER,
            self.x11.atoms.SAVE_TARGETS,
            self.x11.atoms.QC_SELECTION_TARGET,
            self.owned_at,
        );
        let _ = self.x11.conn.flush();

        // 관리자가 데이터를 다 가져갈 때까지 잠깐 기다린다. 여기서 바로
        // 끝내 버리면 가져가는 도중에 주인이 사라져 아무것도 안 남는다.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1200);
        while std::time::Instant::now() < deadline {
            match self.x11.conn.poll_for_event() {
                Ok(Some(event)) => {
                    if let Event::SelectionNotify(_) = event {
                        if self.incr.is_empty() {
                            break;
                        }
                    }
                    self.handle_event(&event);
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(_) => break,
            }
        }
        qc_debug!("클립보드 관리자에게 넘겼습니다");
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = self.x11.conn.destroy_window(self.window);
        let _ = self.x11.conn.flush();
    }
}

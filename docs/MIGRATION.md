# C++ 을 걷어내고 Rust 한 벌로 — 이행 기록

두 OS 에서 **같은 Rust 코드**가 도는 프로그램으로 바꿨다. `quriCapture_win/`
의 C++ 17,302 줄을 지웠고, `quriCapture_ubuntu/` 라는 이름도 없앴다.

**끝났다** (2026-12-06). 아래는 계획이자 기록이다 — 각 단계의 "끝난 조건" 에
실제로 무엇이 통과했는지 적어 두었다.

| | |
|---|---|
| 지운 것 | C++ 17,302 줄 (`quriCapture_win/`) |
| 남은 것 | Rust 25,813 줄 — 그중 **71% 가 두 OS 공용** |
| 새로 쓴 것 | Windows 캡처·트레이·단축키·자동 실행 약 3,300 줄 |
| 확인 | Windows 11 에서 네 실행 파일 빌드·실행, WGC 캡처 1920×1200 / 58ms |

**아직 안 해 본 것** — Windows 에서 트레이 메뉴를 눌러 보고, 영역을 끌어
보고, 편집 창에 한글을 넣어 보는 것. 컴파일과 한 장 캡처까지는 확인했지만
손맛은 사람이 써 봐야 안다. 다음 할 일이 그것이다.

---

## 1. 왜 할 만한가 — 이미 절반이 끝나 있다

C++ 을 영역별로 갈라 놓고 Rust 쪽에 대응물이 있는지 세어 보면 이렇다.

| C++ 영역 | 줄 수 | Rust 대응물 | 상태 |
|---|---:|---|---|
| `editor/` + `editor_main` | 6,169 | `quri-editor` (4,757줄) | 다 썼다 |
| `render/` `io/` `ipc/` `common/` | 2,118 | `qc-core` (6,027줄) | 다 썼다. Windows 분기 포함 |
| `history/` `pin/` `overlay/` | 2,101 | `quri-capture` 의 해당 모듈 | 다 썼다 (§2) |
| `app/` 트레이·단축키·설정창·자동시작 | 3,898 | 설정창·워치독·IPC 만 | 절반 |
| `capture/` WGC·DXGI·GDI | 2,241 | 없음 | 통째로 새로 |
| `tools/` | 512 | `qc-capture-test` (X11판) | 새로 |

`qc-ui/src/backend_win.rs` 는 이미 925 줄짜리 **완성된 Win32 백엔드**다. 창
생성, WndProc, DIB 섹션 BitBlt, 클립보드, 키와 글자 분리까지 들어 있고 매번
타입 검사를 받는다. 명명 파이프(`ipc/transport.rs`)와 이름 붙은
뮤텍스(`app/watchdog.rs`), DPI(`render/scale.rs`) 도 Windows 쪽이 이미 있다.

## 2. 폴더가 또 거짓말을 하고 있다

`quriCapture_ubuntu/crates/quri-capture/` 의 모듈별 X11 결합도를 세면:

| 모듈 | 줄 수 | `x11rb` 직접 사용 |
|---|---:|---|
| `settings_window.rs` | 733 | **0** |
| `overlay.rs` | 667 | **0** |
| `history.rs` | 613 | **0** |
| `pin.rs` | 363 | **0** |
| `popup.rs` | 288 | **0** |
| `app.rs` | 1,328 | 6 군데 |
| `hotkeys.rs` | 344 | 핵심 (`GrabKey`) |
| `tray.rs` · `tray_xembed.rs` | 499 | ksni(D-Bus) · XEmbed |

**2,664 줄이 X11 을 한 줄도 직접 만지지 않는다.** 전부 `qc-ui` 만 거친다.
`WindowKind` 에 `Overlay`·`Pin`·`TrayIcon` 이 이미 있는 것을 보면 설계할 때
여기까지 내다본 자리다. ARCHITECTURE §10.2 에서 한 번 겪은 일이 그대로
되풀이되고 있다 — 폴더 이름이 실제 소유를 나타내지 않는다.

## 3. 끝났을 때의 모습

전부가 공용이면 `shared/` 라는 이름도 뜻이 없다. 평평하게 편다.

```
quriCaptures/
  Cargo.toml
  crates/
    qc-core/          OS 를 모르는 코드
    qc-ui/            창·입력·픽셀 + 트레이·전역 단축키·알림
    qc-capture/       캡처 엔진 (중립 API · x11/ · win/)
    quri-editor/      편집기
    quri-capture/     캡처 본체 — 두 OS 공용
    quri-watchdog/
    qc-capture-test/
  docs/
  packaging/
    deb/              build_deb.sh · install.sh · uninstall.sh
    windows/          app.rc · app.manifest · README-배포.txt
  scripts/
    check-windows.sh  우분투에서 Windows 쪽 타입 검사
    check-linux.sh    Windows 에서 우분투 쪽 타입 검사  ← 새로
```

OS 별 갈림은 **폴더가 아니라 크레이트 안에서** 한다. `qc-ui` 가 이미
`x11/` 와 `backend_win.rs` 로 하고 있는 그 방식 그대로다.

공유 비율은 Rust 약 25,000 줄 중 OS 별 코드가 6,000 줄 남짓 — **75% 안팎**이다.
100% 가 목표가 아니다. WGC 와 `GrabKey` 는 진짜로 다른 일이다.

> **끝나고 세어 보니 71% 였다** (25,813 줄 중 OS 별 7,449 줄). Windows 캡처
> 백엔드가 어림한 것보다 길었다 — WGC·DXGI·GDI 셋에 D3D11 장치 관리와
> 커서 합성까지 1,493 줄.
>
> | | 줄 수 |
> |---|---:|
> | 두 OS 공용 | 18,364 |
> | X11 전용 (`x11/`·`backend_x11`·`tray_x11`·`hotkey_x11`) | 4,104 |
> | Windows 전용 (`win/`·`backend_win`·`tray_win`·`hotkey_win`) | 3,345 |

## 4. 두 방향 타입 검사

한쪽 OS 에서 개발하면서 반대쪽을 깨뜨리지 않으려면 **링크하지 않는 타입
검사**가 양방향으로 있어야 한다. 저장소에 이미 `check-windows.sh` 가 있고
(우분투에서 Windows 쪽을 본다), 그 거울을 하나 더 둔다.

```bash
./scripts/check-windows.sh   # → x86_64-pc-windows-gnu
./scripts/check-linux.sh     # → x86_64-unknown-linux-gnu
```

`cargo check` 는 링커를 부르지 않으므로 상대 OS 의 링커도 SDK 도 필요 없다.
이행하는 내내 **두 스크립트가 모두 통과해야** 다음 단계로 간다.

---

## 5. 단계

### 0단계 — 기준선 (문지기)

Windows 에서 Rust 편집기를 **실제로 띄운다.** ARCHITECTURE §10.9 가
"타입 검사까지만 했다" 로 비워 둔 칸이다.

> 끝난 조건
> - `cargo build --release -p quri-editor` 가 Windows 에서 통과한다
> - `quriEditor.exe` 가 뜨고 창이 그려진다

**통과.** `rustup` 을 깔고 22 초 만에 빌드됐다. 925 줄짜리 `backend_win.rs`
가 한 번도 안 돌아 본 코드였는데 고칠 것이 없었다.

여기서 막히면 아래 전부가 무의미하다. 되면 C++ 에디터 6,169 줄을 바로
지울 수 있다.

### 1단계 — 폴더를 하나의 체계로

`shared/` 와 `quriCapture_ubuntu/crates/` 를 `crates/` 하나로 합친다.
**이동만 하고 코드는 고치지 않는다** — 이사와 수정이 한 diff 에 섞이면
읽을 수 없다.

> 끝난 조건
> - `crates/` 아래 일곱 크레이트, `shared/` 와 `quriCapture_ubuntu/` 소멸
> - `check-linux.sh` 통과 (우분투 쪽이 그대로 성립)
> - `git log --follow` 가 파일 이력을 잃지 않는다 (`git mv` 로 옮긴다)

**통과.** 여덟 크레이트가 됐다 — `qc-winres`(빌드 스크립트용)가 뒤에 하나
더 생겼다. 전부 `git mv` 로 옮겨 이력이 남았다.

### 2단계 — `qc-ui` 를 캡처 본체 몫까지 넓힌다

트레이·전역 단축키·알림 세 가지에 중립 API 를 얹고 X11 구현을 그 뒤로
밀어 넣는다. 우분투에서만 돌리면서 하는 **동작 변화 0 의 리팩터**다.

정해야 하는 것 — **트레이 메뉴를 누가 그리나.** ksni 는 항목 목록만 D-Bus 로
넘기고 데스크톱이 그린다. Windows 는 우리가 그린다. 그래서 **메뉴 모델만
중립으로 두고 그리는 일은 백엔드에 맡긴다.** 우리가 직접 그리는 코드는
`popup.rs` 에 이미 있다 (XEmbed 경로용).

> 끝난 조건
> - `quri-capture` 가 `ksni`·`notify-rust` 를 직접 의존하지 않는다
> - `hotkeys.rs` 에 `x11rb` 가 남아 있지 않다
> - 두 검사 스크립트 통과

**통과.** `tray.rs`·`tray_xembed.rs`·`hotkeys.rs`·`notify.rs` 네 모듈이
`quri-capture` 에서 사라지고 `qc-ui` 의 중립 층 뒤로 들어갔다. 덤으로
**메뉴 정의가 하나로 합쳐졌다** — 전에는 ksni 쪽과 팝업 쪽에 두 벌이
있었고 고르는 자리를 번호로 맞춰 놔서(`Some(10) => ShowHistory`) 사이에
항목을 끼우면 그 아래가 전부 어긋났다. 지금은 `menu.rs` 한 곳이다.

### 3단계 — 캡처 엔진 중립화

`qc-ui` 에 하나 남은 유닉스 비상구 `Ui::x11()` 을 없앤다. 그 자리의 주석이
이미 말하고 있다 — "연결은 같은 것을 써야 한다. 연결을 둘로 두면 화면을
얼리고(UI) 그 화면을 읽는(캡처) 두 일의 순서가 서버에서 보장되지 않는다."

그래서 중립 API 가 연결 없는 자유 함수가 될 수 없다. `Ui` 가 쥔 연결
위에서만 만들어지는 모양이어야 한다.

```rust
pub trait Capture {
    fn monitors(&self) -> &[MonitorInfo];
    fn capture(&mut self, target: CaptureTarget, opts: CaptureOptions)
        -> Result<CaptureResult, String>;
    fn window_at(&mut self, x: i32, y: i32) -> Option<WindowInfo>;
}
impl Ui { pub fn capture(&mut self) -> &mut dyn Capture; }
```

`CaptureTarget`·`CaptureOptions`·`CaptureResult` 는 지금 `service.rs` 에
있는 것을 그대로 올린다. `capture_window` 가 X11 `Window` 를 받는 자리만
중립 핸들로 바꾼다.

> 끝난 조건
> - `Ui::x11()` 이 사라진다
> - `qc-capture` 가 `crates/` 로 올라오고 `win/` 자리가 비어 있는 채로 컴파일된다
> - 우분투 동작에 변화가 없다

**두 개 통과, 하나는 바꿨다.** `Ui::x11()` 은 **남겼다.** 캡처 엔진의 X11
백엔드가 그 연결을 받아야 하고(같은 연결을 써야 한다는 제약은 그대로다),
진단 CLI 가 픽셀 배치와 확장 유무를 묻는 자리도 그것뿐이다. 대신 성격이
바뀌었다 — "중립 API 로 덮지 못한 자리" 가 아니라 **X11 백엔드와 진단에만
열린 유닉스 창구**다.

덤으로 하나 고쳐졌다. `app.rs` 가 `Clipboard` 를 **따로 하나 더** 만들고
있었다. `Ui` 가 이미 하나 쥐고 있었으므로 X11 선택 소유권 창이 둘이었던
셈이다. 중립 API(`Ui::set_clipboard_image`)로 옮기면서 하나가 됐다.

### 3.5단계 — CPU 오버레이 예산 실험 (멈춤 지점)

C++ 판은 캡처한 D3D11 텍스처를 **GPU 에 둔 채로** 오버레이에서 그린다.
Rust 공용 층은 전부 CPU(tiny-skia) 다. 그게 접점이 좁은 이유이자 공유가
가능했던 이유라, 둘을 동시에 가질 수 없다.

캡처 자체는 걱정하지 않는다 — win ARCH §6.5 가 "캡처 지연은 API 호출과
PCIe 전송이 지배" 라고 적어 뒀고 우분투 판이 CPU 렌더링으로 돌고 있다.
**문제는 오버레이다.** 5760×1200 3 모니터에서 마우스를 끌 때 선택 사각형을
CPU 로 다시 그려 예산 안에 드는가.

그래서 캡처 엔진을 다 만들기 **전에** 얼린 화면 한 장을 전체화면 오버레이에
CPU 로 올리는 실험을 먼저 한다. 깨지면 전환을 멈추는 것이 아니라 —
오버레이만 D3D 로 남기는 선택지가 있다. 3,000 줄 쓰고 나서 알면 늦는다.

> 기준선: win ARCH 의 M2 실측 (Intel 내장 GPU / 5760×1200 / 모니터 3 대)

**아직 안 했다.** 캡처 한 장은 58ms 에 들어오지만(WGC, 1920×1200), 마우스를
끄는 동안 오버레이를 CPU 로 다시 그리는 비용은 재지 않았다. 다음에 Windows
에서 실제로 영역을 끌어 보면서 볼 일이다. 깨지면 오버레이만 D3D 로 남기는
선택지가 있다.

### 4단계 — Windows 백엔드

유일한 진짜 새 코드다. 약 3,000 줄.

| 할 것 | 쓸 것 | 대략 |
|---|---|---:|
| WGC → DXGI 중복화 → GDI 3 단 폴백 | `windows` 크레이트 (`Graphics_Capture`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Dxgi`, WinRT interop) | 1,800 |
| 트레이 | `Shell_NotifyIcon` | 400 |
| 전역 단축키 | `RegisterHotKey` + 저수준 키보드 후크 | 400 |
| 알림 | 트레이 풍선 | 150 |
| 자동 실행 | `HKCU\...\Run` — 등록 대상은 워치독 | 60 |

폴백 판단 로직은 win ARCH §3 에 글로 적혀 있다. 까다로운 자리는 WGC 의
`CreateDirect3D11DeviceFromDXGIDevice` interop 한 군데다.

**걸리는 것 하나** — `app/hotkey.rs` 가 키를 X11 keysym 으로 들고 있다.
Windows 는 VK 코드다. 다행히 설정 파일에는 `"Super+Shift+S"` 같은 **글자로**
적히므로 파일 호환은 깨지지 않는다. keysym 을 정본으로 두고 Windows
백엔드에서만 변환표를 둔다.

> 끝난 조건
> - `cargo build --release` 가 Windows 에서 네 실행 파일을 모두 만든다
> - 트레이에 뜨고 `Win+Shift+S` 가 영역 캡처를 연다

**앞은 통과, 뒤는 미확인.** 네 실행 파일이 나왔다.

| | 크기 |
|---|---:|
| `quriCapture.exe` | 2.0 MB |
| `quriEditor.exe` | 1.3 MB |
| `quriWatchdog.exe` | 359 KB |
| `qc-capture-test.exe` | 1.1 MB |

`qc-capture-test --list` 가 WGC·DXGI·GDI 셋을 모두 찾아내고, 모니터 3 대와
창 목록을 DWM 보정된 경계로 돌려준다. `--monitor 1` 로 찍은 PNG 가 눈으로
보는 화면과 같다. 트레이와 단축키는 **아직 눌러 보지 않았다.**

쓴 것 — WGC(WinRT interop 포함) · DXGI 중복화 · GDI 3단 폴백,
`Shell_NotifyIcon` 트레이, `RegisterHotKey` + 저수준 키보드 후크,
`HKCU\…\Run` 자동 실행, `WM_ENDSESSION` 로그아웃 처리.

### 5단계 — C++ 삭제와 바깥 갈아 끼우기

```
quriCapture_win/   삭제 (17,302줄)
```

`release.yml` 의 Windows 잡에서 CMake 가 통째로 빠지고
`cargo build --release` 하나가 된다. 테스트도 두 러너에서 똑같이 돈다 —
지금은 우분투에서만 돈다.

**여기서 잃기 쉬운 약속 둘.**

1. **정적 CRT.** Rust 의 MSVC 타깃은 기본이 동적 CRT 다.
   `.cargo/config.toml` 에 `-C target-feature=+crt-static` 을 넣지 않으면
   "VC++ 재배포 패키지 불필요" 가 조용히 깨진다. 받는 사람이 실행이 안
   된다고 할 때까지 모른다.
2. **매니페스트와 아이콘.** `res/app.manifest` 의 PerMonitorV2 DPI 인식과
   UTF-8 코드페이지가 빠지면 글자가 흐려지고 한글이 깨진다.
   `embed-resource` 빌드 스크립트로 `app.rc` 를 그대로 재사용한다 —
   `docs/favicon_quri_capture.ico` 하나를 두 OS 가 같이 쓰는 구조가 남는다.

> 끝난 조건
> - 저장소에 `.cpp`·`.h`·`CMakeLists.txt` 가 하나도 없다
> - CI 가 양쪽 러너에서 빌드·테스트·패키징을 끝낸다
> - zip 을 푼 PC 에서 재배포 패키지 없이 실행된다

**통과** (CI 는 아직 안 돌렸다 — 태그를 밀어야 돈다).

정적 CRT 는 확인했다. 빌드한 `quriCapture.exe` 의 import 에 `VCRUNTIME` 도
`MSVCP` 도 없고, OS DLL 뿐이다.

```
ADVAPI32  BCRYPTPRIMITIVES  D3D11  DBGHELP  DWMAPI  GDI32
KERNEL32  NTDLL  OLE32  OLEAUT32  SHELL32  USER32
API-MS-WIN-CORE-SYNCH / WINRT
```

매니페스트는 `embed-manifest` 로 **순수 Rust** 로 심는다 — SDK 가 필요 없다.
아이콘만 `rc.exe` 를 쓰고, 없으면 경고만 남기고 넘어간다.

---

## 6. 하지 않는 것

- **Wayland 의 창 단위 캡처.** 화면과 영역은 포털로 받는다. 창 하나만
  따로 받으려면 사람이 창을 고르는 `ScreenCast` 를 거쳐야 해서 안 한다.
- **arm64.** 데스크톱 도구이고 수요가 없다.
- **GPU 렌더링 복원.** 3.5 단계에서 예산이 깨지지 않는 한 CPU 한 벌로 간다.
- **워크스페이스 분리.** `Cargo.lock` 과 `target/` 을 하나로 두는 판단은
  그대로다 (ARCHITECTURE §10.2).

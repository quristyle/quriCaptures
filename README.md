# quriCaptures

가벼운 화면 캡처 도구. **Ubuntu(X11)와 Windows 11 에서 같은 Rust 코드가 돈다.**

```
quriCaptures/
  Cargo.toml              워크스페이스 하나 (Cargo.lock · target 도 하나)
  crates/
    qc-core/              OS 를 모르는 코드 — 설정·로그·IPC·인코딩·위젯·글꼴
    qc-ui/                창·입력·픽셀 올리기 · 트레이 · 전역 단축키 · 알림
    qc-capture/           캡처 엔진 — X11(MIT-SHM·XComposite) · Windows(WGC·DXGI·GDI)
    quri-editor/          quriEditor — 편집 창
    quri-capture/         quriCapture — 트레이·단축키·오버레이·핀·히스토리
    quri-watchdog/        quriWatchdog — 캡처 본체를 지킨다
    qc-capture-test/      진단용 CLI
    qc-winres/            빌드 스크립트가 쓰는 Windows 리소스 심기
  docs/                   설계 문서 · 아이콘 원본(favicon_quri_capture.ico)
  packaging/{deb,windows}/
  scripts/                빌드(OS별 하나씩) · 반대편 타입 검사(양방향)
```

**폴더가 아니라 크레이트 안에서 OS 가 갈린다.** `qc-ui` 의 `x11/` 와
`backend_win.rs`, `qc-capture` 의 `x11/` 와 `win/` 처럼. Rust 25,800 줄 중
OS 별 코드가 7,400 줄이니 **71% 가 공용**이다.

| | 줄 수 |
|---|---:|
| 두 OS 공용 | 18,400 |
| X11 전용 (`x11/` · `backend_x11` · `tray_x11` · `hotkey_x11`) | 4,100 |
| Windows 전용 (`win/` · `backend_win` · `tray_win` · `hotkey_win`) | 3,300 |

진짜로 OS 를 타는 것은 **화면을 읽는 법 · 창을 띄우는 법 · 트레이 · 전역
단축키** 넷뿐이다. 나머지는 한 벌이다.

## 빌드

두 OS 에서 명령이 같다. **시스템 개발 패키지도 SDK 도 필요 없다.**

```bash
cargo build --release
```

`target/release/` 에 넷이 나온다 — `quriCapture` · `quriEditor` ·
`quriWatchdog` · `qc-capture-test`. **같은 폴더에 두어야 한다**(서로를 자기
옆에서 찾는다).

### 배포본까지 한 번에

CI 가 하는 일을 **같은 순서로** 하는 스크립트가 OS 마다 하나씩 있다.
태그를 밀기 전에 손으로 확인하거나, CI 가 깨졌을 때 무엇이 다른지
가려내는 데 쓴다.

```powershell
.\scripts\build-windows.ps1 -Version 1.2.0
```

```bash
./scripts/build-ubuntu.sh --version 1.2.0
```

도구 확인 → 버전 박기 → 빌드 → 테스트 → **반대편 타입 검사** → 묶기 까지
가고 `dist/` 에 떨어뜨린다. `--version`(`-Version`)을 주면 Cargo.toml 의
버전을 잠깐 바꿔 빌드하고 **끝나면 되돌린다** — 파일 이름만 새 버전이고
`quriCapture --version` 은 옛 값을 말하는 어긋남을 막으려는 것이다.

| 건너뛰기 | |
|---|---|
| `--skip-tests` / `-SkipTests` | 테스트 |
| `--skip-cross-check` / `-SkipCrossCheck` | 반대편 타입 검사 |
| `--skip-package` / `-SkipPackage` | zip · deb 만들기 |

Windows 쪽만 PowerShell 인 것은 **Windows 에 반드시 있기 때문**이다.
Git Bash 는 깔려 있을 수도 아닐 수도 있는데, 배포본을 만드는 법이 그것에
매여 있으면 안 된다.

| | 왜 깔 것이 없나 |
|---|---|
| Ubuntu | `x11rb`·`tiny-skia`·`ab_glyph`·`ksni` 가 전부 순수 Rust 다. libX11 도 libdbus 도 링크하지 않는다 |
| Windows | `windows` 크레이트가 순수 Rust 바인딩이다. Windows SDK 도 C++ 컴파일러도 없이 빌드된다 |

Windows 에서 **아이콘만** `rc.exe` 를 쓴다. 없어도 빌드는 통과하고 실행
파일에 기본 아이콘이 붙을 뿐이다([qc-winres](crates/qc-winres/src/lib.rs)).

### 반대편이 깨지지 않았는지

위 빌드 스크립트가 알아서 돌리지만, 따로 부를 수도 있다. 한쪽에서
개발하면서 반대쪽을 조용히 깨뜨리는 일이 이 프로젝트에서 이미 한 번
있었다. 그래서 **링크하지 않는 타입 검사**를 양방향으로 둔다.

```bash
./scripts/check-windows.sh   # 우분투에서 Windows 쪽을
./scripts/check-linux.sh     # Windows 에서 우분투 쪽을
```

`cargo check` 는 링커를 부르지 않으므로 상대 OS 의 링커도 SDK 도 필요 없다.
CI 가 두 러너에서 각각 돌린다.

## 동작

- 트레이에 상주하고 전역 단축키(`Win`/`Super` + `Shift` + `S`/`F`/`A`/`D`)로 부른다
- 화면을 먼저 얼려 두고 그 위에서 영역이나 창을 고른다 (돋보기 · 색 추출 · 창 자동 인식)
- 캡처 본체 · 편집 창 · 워치독 **세 프로세스**로 나뉘고, 편집 창은 캡처가 죽어도 남는다
- 주석은 전부 벡터로 보관하는 비파괴 편집 (12개 도구 · 탭 · 무제한 Undo)
- 핀 고정 · 최근 캡처 · 설정 창 · 자동 실행

트레이 왼쪽 클릭 한 번은 영역 선택, 두 번은 활성 창이다. 오른쪽 클릭 메뉴는
**우리가 그린다** — Windows 와 X11 의 XEmbed 경로에서. 우분투에서 XEmbed 가
막혀 있으면 StatusNotifierItem 으로 내려가고, 그때는 메뉴를 데스크톱이 그리며
클릭 정책도 데스크톱 것이 된다([qc-ui/src/tray.rs](crates/qc-ui/src/tray.rs)).

## 화면을 읽는 법이 OS 마다 다른 이유

| | 무엇을 가르나 |
|---|---|
| X11 | 루트 창의 `GetImage` 가 **이미 합성된** 프레임버퍼를 준다. 가를 것은 픽셀을 나르는 속도뿐 — MIT-SHM 이냐 아니냐 |
| Windows | 읽는 방법 자체가 셋이고 둘은 환경에 따라 막힌다. **가속 화면이 검게 나오는 문제** 때문에 WGC → DXGI 중복화 → GDI 로 내려간다 |

그래서 공유하는 것은 엔진 안쪽이 아니라 **바깥 모양**이다 — 무엇을 찍고,
무엇을 돌려받고, 창을 어떻게 가리키는지
([qc-capture/src/lib.rs](crates/qc-capture/src/lib.rs)).

캡처한 그림은 두 OS 모두 **CPU 메모리로 내려온다.** 그릴 것을 전부
tiny-skia 로 만들기 때문이다. C++ 판은 D3D11 텍스처를 GPU 에 둔 채 Direct2D
로 그렸는데, 그 길을 버린 대가로 오버레이·편집기·위젯이 한 벌이 됐다.

## 글자 크기는 데스크톱을 따라간다

창 안의 모든 것을 CPU 에서 직접 그리므로, 툴킷이 알아서 해 주는 일을 아무도
해 주지 않는다. [`render::scale`](crates/qc-core/src/render/scale.rs)이 뜰 때
한 번 배율을 정하고, 글자·여백·창 크기가 모두 거기에 곱해져 나온다. 보는
것은 우분투에서는 `Xft.dpi` 와 데스크톱 글꼴의 포인트 크기, Windows 에서는
`SystemParametersInfo` 의 비클라이언트 글꼴이다. 못 읽는 자리에서는
`QC_UI_SCALE=1.3` 처럼 손으로 못 박을 수 있다.

## 배포

`v*` 태그를 푸시하면 [release.yml](.github/workflows/release.yml)이 설치 파일을
만들어 GitHub Release 에 붙이고, 회사 소개 사이트의 `/ko/downloads` 가 그것을
싣도록 배포를 깨운다.

```
git tag v1.2.0 && git push origin v1.2.0
```

| 만드는 것 | 대상 |
|---|---|
| `quriCapture-1.2.0-windows-x64.zip` | Windows 10/11 x64 (정적 CRT — 재배포 패키지 불필요) |
| `quricapture_1.2.0_ubuntu24_amd64.deb` | Ubuntu 24.04 x64 — `sudo apt install ./파일.deb` |
| `quriCapture-1.2.0-ubuntu24-amd64.tar.gz` | sudo 없이 홈에만 — 풀고 `./install.sh` |
| `SHA256SUMS.txt` | |

두 잡이 거울처럼 같다. 다른 것은 묶는 방법과 반대편 타입 검사뿐이다.

**정적 CRT 는 [.cargo/config.toml](.cargo/config.toml) 한 줄에 달려 있다.**
Rust 의 MSVC 타깃은 기본이 동적 CRT 라, 그 줄을 지우면 받는 사람이 Visual
C++ 재배포 패키지를 깔아야 한다 — 안 깔려 있으면 대화상자 하나 띄우고
끝나고 로그도 안 남는다.

`install.sh`(저장소의 `packaging/deb/`, tar.gz 안의 것 모두)는 파일을 놓고
끝내지 않는다. **로그인할 때 자동 실행을 켜고 그 자리에서 띄운다** — 트레이에
상주하는 프로그램이라 띄워 두지 않으면 설치해도 아무것도 보이지 않는다.
`.deb` 는 root 로 설치되어 어느 사용자의 홈인지 알 수 없으므로 대신 **처음
실행할 때** 본인이 등록한다(기본값이 켬이다). 끄는 자리는 트레이 메뉴의
[설정…] 하나다.

리눅스 패키지는 [packaging/deb/build_deb.sh](packaging/deb/build_deb.sh)가
만든다. 손으로 확인하려면 `cargo build --release` 뒤에 버전을 주고 부르면 된다.

```bash
bash packaging/deb/build_deb.sh 1.2.0
```

사이트 쪽은 **빌드하지도 내려받지도 않는다.** `quristyle/Funeralv2` 의
`deploy.yml` 에 있는 `fetch-capture` 잡이 최신 Release 의 **받을 곳(URL)과
크기만** 적어 두고, 다운로드 단추는 여기 GitHub Release 로 바로 온다.

| 시크릿 | 어디에 | 무엇 |
|---|---|---|
| `SITE_DISPATCH_TOKEN` | 이 저장소 | Funeralv2 에 `contents:write` 가 있는 PAT. 릴리스 뒤 저쪽 배포를 깨운다 |
| `CAPTURE_READ_TOKEN` | Funeralv2 | 이 저장소가 **비공개일 때만** 필요한 `contents:read` PAT |

`SITE_DISPATCH_TOKEN` 이 없어도 릴리스는 성공한다 — 사이트가 다음 `main`
푸시 때 갱신될 뿐이다.

## 문서

| | |
|---|---|
| [docs/USAGE.md](docs/USAGE.md) | 쓰는 법 — 캡처·편집·핀·히스토리·설정·진단 |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | 설계와 그 이유 |
| [docs/MIGRATION.md](docs/MIGRATION.md) | C++ 를 걷어내고 Rust 한 벌로 간 이행 기록 |
| [docs/ARCHITECTURE-windows-cpp.md](docs/ARCHITECTURE-windows-cpp.md) | 지워진 C++ 판의 설계 문서. WGC 폴백 판단과 성능 예산의 출처 |

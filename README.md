# quriCaptures

가벼운 화면 캡처 도구. OS별로 따로 구현했고, **구성과 동작은 서로 맞췄다.**

| 폴더 | 대상 | 언어 / 스택 |
|---|---|---|
| [`shared`](shared) | **두 OS 공용** | Rust · tiny-skia (편집기와 그 아래 두 층) |
| [`quriCapture_ubuntu`](quriCapture_ubuntu) | Ubuntu (X11) | Rust · X11 프로토콜 직접 |
| [`quriCapture_win`](quriCapture_win) | Windows 11 | C++20 · Win32 · WGC/DXGI · Direct2D |

```
quriCaptures/
  Cargo.toml              Rust 워크스페이스 하나 (Cargo.lock · target도 하나)
  docs/                   아이콘 원본 — favicon_quri_capture.ico를 두 판이 같이 쓴다
  scripts/check-windows.sh
  shared/                 ── 두 OS 공용 · 13,198줄 ──
    qc-core/              OS를 모르는 코드만 — 설정·로그·IPC·인코딩·위젯·글꼴
    qc-ui/                창·입력·픽셀 올리기 (backend_x11 / backend_win)
    quri-editor/          quriEditor — 두 OS에서 같은 코드
  quriCapture_ubuntu/     ── X11 전용 · 6,907줄 ──
    crates/qc-capture/    캡처 엔진 (MIT-SHM · XComposite · XFIXES · RandR)
    crates/quri-capture/  quriCapture — 트레이·전역 단축키·오버레이·핀·히스토리
    crates/quri-watchdog/
    crates/qc-capture-test/
    scripts/ docs/
  quriCapture_win/        ── Windows 캡처 (C++/CMake) ──
```

폴더가 **누가 쓰나**를 나타냅니다. `shared/`가 전체 Rust 코드의 3분의 2이고,
그중 `qc-ui/src/x11/`(1,567줄)만 우분투에서만 컴파일됩니다.

두 판 모두 같은 모양으로 동작한다.

- 트레이에 상주하고 전역 단축키(`Win`/`Super` + `Shift` + `S`/`F`/`A`/`D`)로 부른다
- 화면을 먼저 얼려 두고 그 위에서 영역이나 창을 고른다 (돋보기 · 색 추출 · 창 자동 인식)
- 캡처 본체 · 편집 창 · 워치독 **세 프로세스**로 나뉘고, 편집 창은 캡처가 죽어도 남는다
- 주석은 전부 벡터로 보관하는 비파괴 편집 (12개 도구 · 탭 · 무제한 Undo)
- 핀 고정 · 최근 캡처 · 설정 창 · 자동 실행

## 편집 창은 한 벌로 합치는 중이다

주석 편집기만은 두 판으로 두지 않기로 했다. 같은 기능을 두 번 만드는 동안
한쪽이 계속 뒤처졌고, 우분투에서 개발하는 사이 **Windows 쪽은 컴파일조차 해
보지 못했다** — 색 선택기·굵기·투명도·채운 사각형이 전부 그랬다.

고친 것은 코드 공유 자체가 아니라 **확인할 수 있게 만든 것**이다.

```bash
./scripts/check-windows.sh
```

타입 검사만 하므로 Windows 머신도 SDK도 링커도 필요 없다. 우분투에서
편집기를 고칠 때마다 Windows 빌드가 성립하는지 바로 알 수 있다.

그 위에 `qc-ui`라는 얇은 층을 두어 창·입력·픽셀 올리기만 OS별로 갈라
놓았다. 그릴 것을 전부 CPU에서 만들기 때문에(tiny-skia) 그래픽 API를
추상화할 일이 없어 접점이 좁다. 공용 코드는 위 구조의 `shared/`에 모여
있고, 폴더만 봐도 무엇이 두 OS에서 도는지 알 수 있다.

| | 상태 |
|---|---|
| 우분투에서 Rust 편집기 | 실제로 띄워 확인 |
| Windows 백엔드 | 타입 검사 통과. **실행은 못 해 봤다** |
| `quriCapture_win/src/editor` (C++) | 아직 쓰이는 구현. 그대로 둔다 |

캡처 본체는 합치지 않았다. WGC·DXGI·트레이·전역 단축키는 진짜로 OS마다
다른 일이라 공유해서 얻을 것이 적다.

## 글자 크기는 데스크톱을 따라간다

창 안의 모든 것을 CPU에서 직접 그리므로(tiny-skia), 툴킷이 알아서 해 주는
일을 아무도 해 주지 않는다. 그래서 글자가 데스크톱보다 눈에 띄게 작게
나왔다. 원인이 둘이었다.

1. 데스크톱 글꼴 크기(GNOME 기본 11pt)를 아예 보지 않고 13을 박아 두었다.
2. 그 13이 **em 크기가 아니었다.** `ab_glyph`의 `PxScale`은 em이 아니라
   줄 상자 높이를 받는다. 그 비가 1.45인 Noto Sans CJK에서는 13을 줘도
   9px짜리 글자가 그려진다.

[`render::scale`](shared/qc-core/src/render/scale.rs)이 뜰 때 한 번 배율을
정하고, 글자·여백·창 크기가 모두 거기에 곱해져 나온다. 보는 것은
`Xft.dpi`와 데스크톱 글꼴의 포인트 크기다. 데스크톱 설정을 못 읽는
자리에서는 `QC_UI_SCALE=1.3` 처럼 손으로 못 박을 수 있다.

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

`install.sh`(저장소의 `quriCapture_ubuntu/scripts/`, tar.gz 안의 것 모두)는
파일을 놓고 끝내지 않는다. **로그인할 때 자동 실행을 켜고 그 자리에서 띄운다**
— 트레이에 상주하는 프로그램이라 띄워 두지 않으면 설치해도 아무것도 보이지
않는다. `.deb` 는 root 로 설치되어 어느 사용자의 홈인지 알 수 없으므로 대신
**처음 실행할 때** 본인이 등록한다(기본값이 켬이다). 끄는 자리는 트레이
메뉴의 [설정…] 하나다.

리눅스 패키지는 [quriCapture_ubuntu/packaging/build_deb.sh](quriCapture_ubuntu/packaging/build_deb.sh)가
만든다. 손으로 확인하려면 `cargo build --release` 뒤에 버전을 주고 부르면 된다.

```bash
bash quriCapture_ubuntu/packaging/build_deb.sh 1.2.0
```

사이트 쪽은 **빌드하지도 내려받지도 않는다.** `quristyle/Funeralv2` 의
`deploy.yml` 에 있는 `fetch-capture` 잡이 최신 Release 의 **받을 곳(URL)과
크기만** 적어 두고, 다운로드 단추는 여기 GitHub Release 로 바로 온다.

설치 파일을 사이트 이미지에 굽지 않는 이유는 둘이다. 셋을 합치면 6MB 가
넘어 **사이트를 배포할 때마다** 그 레이어가 다시 올라가고, 내려받기 수와
대역폭은 GitHub 가 맡아 주는 편이 낫다. 대신 받는 사람이 github.com 에
닿을 수 있어야 한다.

이 저장소의 빌드가 깨져도 사이트 배포는 직전 릴리스를 계속 가리키고 돈다.

그 연결에는 토큰이 하나 필요하다.

| 시크릿 | 어디에 | 무엇 |
|---|---|---|
| `SITE_DISPATCH_TOKEN` | 이 저장소 | Funeralv2 에 `contents:write` 가 있는 PAT. 릴리스 뒤 저쪽 배포를 깨운다 |
| `CAPTURE_READ_TOKEN` | Funeralv2 | 이 저장소가 **비공개일 때만** 필요한 `contents:read` PAT |

`SITE_DISPATCH_TOKEN` 이 없어도 릴리스는 성공한다 — 사이트가 다음 `main`
푸시 때 갱신될 뿐이다.

---

각 폴더의 `README.md`와 `docs/ARCHITECTURE.md`에 설계와 그 이유를 적어 두었다.
우분투 판 문서에는 **무엇을 그대로 옮기고 무엇을 왜 바꿨는지**를 따로 정리했고,
편집기 통합은 우분투 판 `docs/ARCHITECTURE.md` §10과 Windows 판 부록 B에 있다.

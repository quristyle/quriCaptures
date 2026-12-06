#!/usr/bin/env bash
# ---------------------------------------------------------------------------
# 우분투에서 배포본 한 벌을 만든다.
#
#   ./scripts/build-ubuntu.sh
#   ./scripts/build-ubuntu.sh --version 1.2.0
#
# CI 의 linux-ubuntu24 잡(.github/workflows/release.yml)이 하는 일과 **같은
# 순서로** 같은 것을 만든다. 태그를 밀기 전에 손으로 확인하거나, CI 가
# 깨졌을 때 무엇이 다른지 가려내는 데 쓴다.
#
#   1. 도구 확인          cargo · Windows 교차 검사 타깃 · dpkg-deb
#   2. 버전 박기          --version 을 줬을 때만 (끝나면 되돌린다)
#   3. 빌드               cargo build --release
#   4. 테스트             cargo test --workspace
#   5. 반대편 타입 검사    Windows 쪽이 깨지지 않았는지
#   6. 묶기               dist/*.deb · dist/*.tar.gz
#
# Windows 쪽 짝은 scripts/build-windows.ps1 이다. 둘이 같은 차례로 같은
# 것을 만들고, 쓰는 옵션 이름도 맞춰 두었다.
#
# **시스템 개발 패키지가 필요 없다.** 순수 Rust 라 libX11 도 libdbus 도
# 링크하지 않는다. `.deb` 를 만들 때만 dpkg-deb(데비안 계열에 기본으로
# 있다)를 쓴다.
# ---------------------------------------------------------------------------
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CARGO_TOML="$ROOT/Cargo.toml"
WIN_TARGET=x86_64-pc-windows-gnu

VERSION=""
SKIP_TESTS=0
SKIP_CROSS=0
SKIP_PACKAGE=0

usage() {
    cat <<'USAGE'
사용법: ./scripts/build-ubuntu.sh [옵션]

  --version <버전>    실행 파일과 패키지 이름에 박을 버전
                      (생략하면 Cargo.toml 에 적힌 것)
  --skip-tests        테스트를 건너뛴다
  --skip-cross-check  Windows 쪽 타입 검사를 건너뛴다
  --skip-package      .deb / .tar.gz 를 만들지 않는다
  -h, --help          이 도움말
USAGE
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version)          VERSION="${2:?--version 에 값이 없습니다}"; shift 2 ;;
        --skip-tests)       SKIP_TESTS=1; shift ;;
        --skip-cross-check) SKIP_CROSS=1; shift ;;
        --skip-package)     SKIP_PACKAGE=1; shift ;;
        -h|--help)          usage; exit 0 ;;
        *)                  echo "모르는 옵션입니다: $1" >&2; usage >&2; exit 2 ;;
    esac
done

# 색은 터미널일 때만. 로그 파일로 넘길 때 제어 문자가 섞이면 읽기 나쁘다.
if [ -t 1 ]; then
    C_STEP=$'\033[36m'; C_OK=$'\033[32m'; C_DIM=$'\033[90m'; C_OFF=$'\033[0m'
else
    C_STEP=''; C_OK=''; C_DIM=''; C_OFF=''
fi
step() { printf '\n%s[%s] %s%s\n' "$C_STEP" "$1" "$2" "$C_OFF"; }
note() { printf '    %s%s%s\n' "$C_DIM" "$1" "$C_OFF"; }
ok()   { printf '    %s%s%s\n' "$C_OK" "$1" "$C_OFF"; }

# 넷이 **같은 폴더**에 있어야 한다. 서로를 자기 옆에서 찾는다
# (crates/qc-core/src/common/paths.rs 의 sibling_path).
BINS=(quriCapture quriEditor quriWatchdog qc-capture-test)

case "$(uname -s)" in
    Linux) ;;
    *) echo "이 스크립트는 리눅스 전용입니다. Windows 에서는 scripts/build-windows.ps1 을 쓰세요." >&2
       exit 1 ;;
esac

cd "$ROOT"

# 버전을 임시로 박았다면 **무슨 일이 있어도** 되돌린다. Ctrl+C 로 끊었을 때
# Cargo.toml 이 고쳐진 채 남으면, 다음에 커밋할 때 엉뚱한 줄이 섞인다.
BACKUP=""
restore() {
    if [ -n "$BACKUP" ] && [ -f "$BACKUP" ]; then
        mv -f "$BACKUP" "$CARGO_TOML"
        printf '\n    %sCargo.toml 의 버전을 되돌렸습니다%s\n' "$C_DIM" "$C_OFF"
    fi
}
trap restore EXIT INT TERM

# ---------------------------------------------------------------------------
step 1 '도구 확인'

# **터미널을 연 뒤에 Rust 를 깔면 그 셸에는 cargo 가 없다.** 설치 프로그램은
# `~/.profile` 에 적어 두지만, 이미 떠 있는 셸의 환경은 그대로다.
# "터미널을 새로 여세요" 라고 말하고 끝낼 수도 있지만, 어디를 봐야 하는지
# 우리가 알고 있으면서 사람에게 떠넘길 이유가 없다.
if ! command -v cargo >/dev/null 2>&1; then
    for d in "${CARGO_HOME:-}/bin" "$HOME/.cargo/bin"; do
        if [ -x "$d/cargo" ]; then
            PATH="$d:$PATH"
            export PATH
            note "cargo 를 $d 에서 찾았습니다 (이 셸의 PATH 에 없었습니다)"
            break
        fi
    done
fi

if ! command -v cargo >/dev/null 2>&1; then
    cat >&2 <<'MSG'
cargo 를 찾지 못했습니다. Rust 를 설치하세요.

    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

~/.cargo 안에만 들어가므로 sudo 가 필요 없습니다.

이미 깔았는데 이 메시지가 나온다면 설치 자리가 표준이 아닙니다.
cargo 가 있는 폴더를 PATH 에 넣거나 CARGO_HOME 을 맞춰 두세요.
MSG
    exit 1
fi
note "$(cargo -V)"
note "$(rustc -V)"

if [ "$SKIP_CROSS" -eq 0 ]; then
    if ! rustup target list --installed 2>/dev/null | grep -qx "$WIN_TARGET"; then
        note "$WIN_TARGET 타깃을 추가합니다"
        rustup target add "$WIN_TARGET"
    fi
fi

if [ "$SKIP_PACKAGE" -eq 0 ] && ! command -v dpkg-deb >/dev/null 2>&1; then
    echo "dpkg-deb 가 없습니다. 데비안 계열이 아니면 --skip-package 를 쓰세요." >&2
    exit 1
fi

# ---------------------------------------------------------------------------
step 2 '버전'

# `grep -oP` 를 쓰지 않는다. PCRE 가 없는 grep 이 있고, 있어도 로케일이
# UTF-8 이 아니면 "-P supports only unibyte and UTF-8 locales" 로 거절한다.
# sed 는 어디서나 같게 돈다.
#
# `\r\?` 는 CRLF 로 체크아웃된 작업 트리 대비다. 그 경우 버전 줄을 **못
# 찾고도 조용히 넘어가서**, zip 이름만 새 버전이고 exe 는 옛 버전을 말하게
# 된다 — 이 스크립트가 막으려던 바로 그 어긋남이다.
read_version() {
    sed -n 's/^version = "\(.*\)"\r\?$/\1/p' "$CARGO_TOML" | head -1
}

CURRENT="$(read_version)"
[ -n "$CURRENT" ] || { echo "Cargo.toml 에서 version 줄을 찾지 못했습니다" >&2; exit 1; }

if [ -n "$VERSION" ]; then
    # 파일 이름만 버전을 따르고 `quriCapture --version` 은 옛 값을 말하면,
    # 사용자가 신고한 버전과 받은 파일이 어긋난다. CI 도 같은 일을 한다.
    BACKUP="$(mktemp "${TMPDIR:-/tmp}/Cargo.toml.XXXXXX")"
    cp "$CARGO_TOML" "$BACKUP"
    sed -i "0,/^version = \".*\"\r\?$/s//version = \"$VERSION\"/" "$CARGO_TOML"

    # 정말로 바뀌었는지 되읽어 확인한다. 조용히 안 바뀌는 것이 이 자리에서
    # 가장 나쁜 결과다 — 빌드는 통과하고 산출물만 거짓말을 한다.
    AFTER="$(read_version)"
    [ "$AFTER" = "$VERSION" ] || {
        echo "버전을 박지 못했습니다 (지금 '$AFTER')" >&2; exit 1; }
    ok "$CURRENT → $VERSION (끝나면 되돌립니다)"
else
    VERSION="$CURRENT"
    note "Cargo.toml 의 $VERSION 을 씁니다 (--version 으로 바꿀 수 있습니다)"
fi

# ---------------------------------------------------------------------------
step 3 '빌드 (release)'
cargo build --release

for b in "${BINS[@]}"; do
    p="$ROOT/target/release/$b"
    [ -x "$p" ] || { echo "$b 가 나오지 않았습니다" >&2; exit 1; }
    ok "$(printf '%-18s %6s KB' "$b" "$(( $(stat -c%s "$p") / 1024 ))")"
done

# ---------------------------------------------------------------------------
if [ "$SKIP_TESTS" -eq 1 ]; then
    step 4 '테스트 — 건너뜀 (--skip-tests)'
else
    step 4 '테스트'
    # 캡처는 X 서버가 없으면 못 도는 부분이 있지만, 테스트는 전부 순수 로직이다.
    cargo test --workspace --quiet
    ok '통과'
fi

# ---------------------------------------------------------------------------
if [ "$SKIP_CROSS" -eq 1 ]; then
    step 5 'Windows 쪽 타입 검사 — 건너뜀 (--skip-cross-check)'
else
    step 5 'Windows 쪽이 깨지지 않았는지'
    # 링크하지 않으므로 Windows 링커도 SDK 도 없어도 된다. 한쪽에서
    # 개발하면서 반대쪽을 조용히 깨뜨리는 일이 이 저장소에서 이미 한 번
    # 있었다 (docs/ARCHITECTURE.md §10.1).
    cargo check --quiet --workspace --all-targets --target "$WIN_TARGET"
    ok "통과 ($WIN_TARGET)"
fi

# ---------------------------------------------------------------------------
if [ "$SKIP_PACKAGE" -eq 1 ]; then
    step 6 '묶기 — 건너뜀 (--skip-package)'
    note "실행 파일은 target/release/ 에 있습니다"
else
    step 6 '묶기'
    # 파일 이름과 Depends 는 이 스크립트가 /etc/os-release 를 보고 정한다.
    bash "$ROOT/packaging/deb/build_deb.sh" "$VERSION"

    for f in "$ROOT"/dist/*"$VERSION"*; do
        [ -f "$f" ] || continue
        ok "$(printf 'dist/%-46s %6s KB' "$(basename "$f")" "$(( $(stat -c%s "$f") / 1024 ))")"
        ok "  SHA256  $(sha256sum "$f" | cut -d' ' -f1)"
    done
fi

# ---------------------------------------------------------------------------
printf '\n%s끝났습니다.%s\n' "$C_OK" "$C_OFF"
if [ "$SKIP_PACKAGE" -eq 0 ]; then
    note "sudo apt install ./dist/quricapture_${VERSION}_*.deb 로 설치해 볼 수 있습니다"
    note "이 빌드는 여기 glibc 에 맞춰져 있습니다 — 더 낮은 배포판에서는 실행되지 않습니다"
fi

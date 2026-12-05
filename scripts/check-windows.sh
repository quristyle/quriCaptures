#!/usr/bin/env bash
# Windows 쪽이 깨지지 않았는지 우분투에서 확인한다.
#
# 링크까지 하지 않고 **타입 검사만** 한다 (`cargo check`). 링크에는
# mingw-w64 같은 링커가 필요하지만 타입 검사에는 필요 없다 — Windows 머신도
# 추가 패키지도 없이, 편집기를 고칠 때마다 Windows 빌드가 성립하는지 바로
# 알 수 있다. 실제 실행 파일은 Windows에서 MSVC로 만든다 (README 참고).
#
# 검사 대상은 두 OS를 함께 보는 크레이트뿐이다. quriCapture 본체와 워치독은
# X11·D-Bus에 바로 묶여 있어 Windows 대응이 따로 있다 (quriCapture_win).
set -euo pipefail

TARGET=x86_64-pc-windows-gnu
CRATES=(qc-core qc-ui quri-editor)

cd "$(dirname "$0")/.."

if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "→ $TARGET 타깃을 추가합니다"
    rustup target add "$TARGET"
fi

fail=0
for c in "${CRATES[@]}"; do
    printf '→ %-12s ' "$c"
    if out=$(cargo check --quiet --target "$TARGET" -p "$c" 2>&1); then
        echo "ok"
    else
        echo "실패"
        echo "$out"
        fail=1
    fi
done

if [ "$fail" -ne 0 ]; then
    echo
    echo "Windows 빌드가 깨졌습니다."
    exit 1
fi

echo
echo "Windows 타입 검사 통과 (${CRATES[*]})"

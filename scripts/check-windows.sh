#!/usr/bin/env bash
# Windows 쪽이 깨지지 않았는지 우분투에서 확인한다.
#
# 링크까지 하지 않고 **타입 검사만** 한다 (`cargo check`). 링크에는
# 링커가 필요하지만 타입 검사에는 필요 없다 — Windows 머신도 추가 패키지도
# 없이, 고칠 때마다 Windows 빌드가 성립하는지 바로 알 수 있다.
#
# `scripts/check-linux.sh` 가 이것의 거울이다. 이행하는 동안 둘 다 통과해야
# 다음으로 간다.
#
# 전에는 공용 세 크레이트만 봤다. 캡처 본체까지 Rust 로 옮긴 뒤로는
# **워크스페이스 전체**가 두 OS 에서 성립해야 하므로 범위를 넓혔다.
#
# 타깃이 `-gnu` 인 것은 MSVC 타깃이 Windows 의 링커와 라이브러리를
# 요구하기 때문이다. 타입 검사에는 둘 다 필요 없고, OS 별 코드를 가르는
# `cfg(windows)` 는 두 타깃에서 똑같이 켜진다. 실제 실행 파일은 Windows 에서
# MSVC 로 만든다.
set -euo pipefail

TARGET=x86_64-pc-windows-gnu

cd "$(dirname "$0")/.."

if ! rustup target list --installed 2>/dev/null | grep -qx "$TARGET"; then
    echo "→ $TARGET 타깃을 추가합니다"
    rustup target add "$TARGET"
fi

printf '→ %-14s ' "워크스페이스"
if out=$(cargo check --quiet --workspace --all-targets --target "$TARGET" 2>&1); then
    echo "ok"
else
    echo "실패"
    echo "$out"
    echo
    echo "Windows 빌드가 깨졌습니다."
    exit 1
fi

echo
echo "Windows 타입 검사 통과 ($TARGET)"

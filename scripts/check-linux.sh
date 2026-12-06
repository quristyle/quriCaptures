#!/usr/bin/env bash
# 우분투 쪽이 깨지지 않았는지 Windows(또는 아무 데서나) 확인한다.
#
# `scripts/check-windows.sh` 의 거울이다. 링크까지 하지 않고 **타입 검사만**
# 하므로(`cargo check`) 리눅스 링커도 X 서버도 필요 없다 — Windows 에서
# 캡처 본체를 고칠 때마다 우분투 빌드가 성립하는지 바로 알 수 있다.
#
# 이행하는 동안 두 스크립트가 **모두** 통과해야 다음 단계로 간다.
# 한쪽에서만 개발하면서 반대쪽을 조용히 깨뜨리는 일이 이 프로젝트에서
# 이미 한 번 있었다 (docs/ARCHITECTURE.md §10.1).
set -euo pipefail

TARGET=x86_64-unknown-linux-gnu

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
    echo "우분투 빌드가 깨졌습니다."
    exit 1
fi

echo
echo "우분투 타입 검사 통과 ($TARGET)"

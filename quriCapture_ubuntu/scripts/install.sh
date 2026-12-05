#!/usr/bin/env bash
# quriCapture 설치 — sudo 없이 사용자 홈에만 넣는다.
#
#   ~/.local/bin/{quriCapture,quriEditor,quriWatchdog,qc-capture-test}
#   ~/.local/share/applications/quriCapture.desktop
#   ~/.local/share/icons/hicolor/<크기>/apps/quriCapture.png
#
# 세 실행 파일은 반드시 **같은 폴더**에 있어야 한다. 서로를 자기 옆에서
# 찾기 때문이다. 빠져 있으면 그 기능만 조용히 동작하지 않는다 —
# quriEditor가 없으면 편집 모드 대신 평소 경로(클립보드·파일)로 가고,
# quriWatchdog이 없으면 자동 복구와 자동 실행 등록이 캡처 본체로 되돌아간다.

set -euo pipefail

# 워크스페이스는 저장소 루트 하나다 — target/도 거기에 있다.
cd "$(dirname "$0")/../.."
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_ROOT="${HOME}/.local/share/icons/hicolor"
TARGET="target/release"

if [ ! -x "${TARGET}/quriCapture" ]; then
    echo "먼저 빌드하세요:  cargo build --release" >&2
    exit 1
fi

echo "→ 실행 파일 ${BIN_DIR}"
mkdir -p "${BIN_DIR}"
for b in quriCapture quriEditor quriWatchdog qc-capture-test; do
    if [ -x "${TARGET}/${b}" ]; then
        install -m 0755 "${TARGET}/${b}" "${BIN_DIR}/${b}"
        printf '   %-16s %s\n' "${b}" "$(du -h "${BIN_DIR}/${b}" | cut -f1)"
    fi
done

echo "→ 아이콘 ${ICON_ROOT}"
for size in 16 22 24 32 48 64 128 256; do
    dir="${ICON_ROOT}/${size}x${size}/apps"
    mkdir -p "${dir}"
    "${BIN_DIR}/qc-capture-test" --write-icon "${size}" "${dir}/quriCapture.png" 2>/dev/null \
        || true
done
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${ICON_ROOT}" >/dev/null 2>&1 || true
fi

echo "→ 애플리케이션 메뉴 ${APP_DIR}"
mkdir -p "${APP_DIR}"
cat > "${APP_DIR}/quriCapture.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=quriCapture
Name[ko]=quriCapture 화면 캡처
GenericName=Screen Capture
GenericName[ko]=화면 캡처
Comment=Lightweight screen capture with annotation
Comment[ko]=주석까지 되는 가벼운 화면 캡처
Exec=${BIN_DIR}/quriCapture
Icon=quriCapture
Terminal=false
Categories=Graphics;Utility;
Keywords=screenshot;capture;screen;캡처;스크린샷;
StartupNotify=false
Actions=Region;Monitor;Window;Settings;

[Desktop Action Region]
Name=영역 선택 캡처
Exec=${BIN_DIR}/quriCapture --region

[Desktop Action Monitor]
Name=모니터 전체 캡처
Exec=${BIN_DIR}/quriCapture --monitor

[Desktop Action Window]
Name=활성 창 캡처
Exec=${BIN_DIR}/quriCapture --window

[Desktop Action Settings]
Name=설정
Exec=${BIN_DIR}/quriCapture --settings
DESKTOP
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
fi

echo
echo "설치했습니다."
case ":${PATH}:" in
    *":${BIN_DIR}:"*) echo "  실행:  quriCapture" ;;
    *)
        echo "  ⚠ ${BIN_DIR} 이(가) PATH에 없습니다. 다음 줄을 ~/.profile에 넣으세요:"
        echo "      export PATH=\"\$HOME/.local/bin:\$PATH\""
        echo "  지금 실행하려면:  ${BIN_DIR}/quriCapture"
        ;;
esac
echo "  로그인할 때 자동 실행은 트레이 메뉴의 [설정…]에서 켜세요."

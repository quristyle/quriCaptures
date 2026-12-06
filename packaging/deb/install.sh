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

# 자동 실행 등록과 지금 띄우기.
#
# 설치만 하고 끝내면 **트레이에 아무것도 안 나타난다.** 파일만 놓였을 뿐
# 프로그램은 떠 있지 않기 때문인데, 쓰는 사람 눈에는 "설치가 안 됐다"로
# 보인다. 실제로 그 보고가 왔다. 그래서 설치의 마지막은 둘이다 —
# 다음 로그인부터 뜨도록 등록하고, 지금도 한 번 띄운다.
#
# 등록 내용은 손으로 적지 않고 프로그램에게 시킨다(`--enable-autostart`).
# `.desktop`에 들어갈 Exec= 는 캡처 본체가 아니라 **워치독**이어야 하는데,
# 그 판단이 crates/qc-core/src/app/autostart.rs 한 곳에만 있어야 어긋나지
# 않는다.
echo "→ 로그인할 때 자동 실행"
if "${BIN_DIR}/quriCapture" --enable-autostart >/dev/null; then
    printf '   %s\n' "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/quriCapture.desktop"
else
    echo "   ⚠ 등록하지 못했습니다. 트레이 메뉴의 [설정…]에서 켤 수 있습니다." >&2
fi

echo "→ 지금 띄우기"
if [ -n "${DISPLAY:-}" ]; then
    # 이미 떠 있으면 새로 뜨지 않고 설정 창만 올라온다(main.rs 머리말).
    # 그래서 재설치할 때는 먼저 재워야 새 실행 파일로 바뀐다.
    "${BIN_DIR}/quriCapture" --quit >/dev/null 2>&1 || true
    sleep 1
    setsid "${BIN_DIR}/quriCapture" >/dev/null 2>&1 < /dev/null &
    disown 2>/dev/null || true
    echo "   트레이 아이콘을 확인하세요."
else
    echo "   DISPLAY가 없습니다 — X11 세션에서 'quriCapture'로 띄우세요."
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
echo "  자동 실행을 끄려면 트레이 메뉴의 [설정…]에서 체크를 해제하세요."

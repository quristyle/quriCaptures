#!/usr/bin/env bash
# quriCapture 제거.
#
# 데스크톱에서 가져왔던 단축키를 **먼저 돌려준다.** 그냥 지우면 GNOME의
# Super+Shift+S가 비어 있는 채로 남아, 나중에 왜 캡처 UI가 안 뜨는지
# 알기 어려워진다.

set -euo pipefail

BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_ROOT="${HOME}/.local/share/icons/hicolor"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/quriCapture"

echo "→ 실행 중이면 끝냅니다"
"${BIN_DIR}/quriCapture" --quit 2>/dev/null || true
sleep 1
pkill -x quriEditor 2>/dev/null || true
pkill -x quriWatchdog 2>/dev/null || true

echo "→ 데스크톱 단축키 되돌리기"
if [ -f "${CONFIG}/config.json" ] && command -v python3 >/dev/null 2>&1; then
    python3 - "$CONFIG/config.json" <<'PY'
import json, subprocess, sys
try:
    cfg = json.load(open(sys.argv[1]))
except Exception:
    sys.exit(0)
for b in cfg.get("released_bindings", []):
    try:
        subprocess.run(["gsettings", "set", b["schema"], b["key"], b["original"]], check=False)
        print(f"   {b['schema']} {b['key']} → {b['original']}")
    except FileNotFoundError:
        break
PY
fi

echo "→ 자동 실행 해제"
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/quriCapture.desktop"

echo "→ 파일 지우기"
for b in quriCapture quriEditor quriWatchdog qc-capture-test; do
    rm -f "${BIN_DIR}/${b}"
done
rm -f "${APP_DIR}/quriCapture.desktop"
find "${ICON_ROOT}" -name 'quriCapture.png' -delete 2>/dev/null || true
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/quriCapture"

echo
echo "제거했습니다."
echo "  설정은 남겨 두었습니다: ${CONFIG}"
echo "  로그:                   ${XDG_STATE_HOME:-$HOME/.local/state}/quriCapture"
echo "  캡처한 그림은 건드리지 않았습니다."

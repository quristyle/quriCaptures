#!/usr/bin/env bash
#
# quriCapture 의 Linux 빌드 산출물을 배포 패키지로 만든다.
#
#   사용법: bash packaging/deb/build_deb.sh <버전>
#   예:     bash packaging/deb/build_deb.sh 1.2.0
#
# 선행 조건: 저장소 루트에서 `cargo build --release` 가 끝나 있을 것.
#
# 산출물 (dist/):
#   quricapture_<버전>_<배포판>_<arch>.deb        ← 주력
#   quriCapture-<버전>-<배포판>-<arch>.tar.gz     ← deb 를 못 쓰는 환경용
#
#
# ── 왜 파일 이름에 배포판이 들어가나 ──────────────────────────
#
# 사실 이 프로그램은 **배포판을 가리지 않는다.** 순수 Rust 라 링크하는 것이
# glibc 와 libgcc 뿐이고, 시스템 개발 패키지를 하나도 쓰지 않는다. 그래도
# 이름에 넣는 이유는 둘이다.
#
#   1) glibc 는 여전히 **빌드한 곳 이상**을 요구한다. ubuntu24(2.39)에서
#      만든 것은 ubuntu22(2.35)에서 실행되지 않는다. 받는 사람이 파일
#      이름만 보고 자기 환경에 맞는지 알 수 있어야 한다.
#   2) 사이니지 플레이어(Funeralv2)가 같은 규칙을 쓴다. 두 프로그램이
#      같은 다운로드 화면에 나란히 뜨므로 이름 규칙을 맞춘다.
#
#
# ── Depends 가 왜 거의 비어 있나 ──────────────────────────────
#
# x11rb·tiny-skia·ab_glyph·zbus 가 전부 순수 Rust 구현이라 libX11 도
# libcairo 도 libdbus 도 링크하지 않는다. 그래서 실행에 필요한 것은
# X 서버와 (트레이를 쓴다면) D-Bus 세션뿐이고, 둘 다 데스크톱이면 이미 있다.
# 자세한 사정은 docs/ARCHITECTURE.md 12절에 있다.
#
# 환경변수로 덮어쓸 수 있다.
#   QC_DISTRO_TAG     파일 이름에 넣을 배포판 태그 (ubuntu24 · debian13 …)
#   QC_DEB_DEPENDS    Depends 줄 전체
#   QC_DEB_ARCH       dpkg 아키텍처 (기본: dpkg --print-architecture)
#   QC_OS_RELEASE     배포판을 읽을 파일 (기본: /etc/os-release)
#   DEB_MAINTAINER    패키지 관리자 주소
#
set -euo pipefail

VERSION="${1:?사용법: bash packaging/deb/build_deb.sh <버전>}"

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TARGET="$ROOT/target/release"
DIST="$ROOT/dist"

PKG_NAME="quricapture"
ARCH="${QC_DEB_ARCH:-$(dpkg --print-architecture)}"
MAINTAINER="${DEB_MAINTAINER:-quristyle <quristyle@users.noreply.github.com>}"

# 네 개가 **같은 폴더**에 있어야 한다. 서로를 자기 옆에서 찾는다
# (crates/qc-core/src/common/paths.rs 의 sibling_path).
BINS=(quriCapture quriEditor quriWatchdog qc-capture-test)

# 실제 실행 파일을 두는 자리. /usr/bin 에는 심볼릭 링크만 건다.
#
# 넷을 /usr/bin 에 늘어놓지 않는 이유는 qc-capture-test 때문이다. 진단용
# CLI 가 PATH 에 섞여 있을 이유가 없다. current_exe() 는 /proc/self/exe 를
# 읽어 **링크를 따라간 실제 경로**를 주므로, 링크로 실행해도 형제를 찾는다.
LIBDIR="/usr/lib/$PKG_NAME"

# ---------------------------------------------------------------------------
# 대상 배포판 판별
# ---------------------------------------------------------------------------
detect_target() {
    local id='' ver=''
    local os_release="${QC_OS_RELEASE:-/etc/os-release}"

    # `/etc/os-release` 에는 VERSION 이라는 이름이 있다. 그대로 읽어 들이면
    # 인자로 받은 **패키지 버전이 통째로 덮인다** — dpkg-deb 가 공백이 든
    # 버전 문자열을 거절하면서 깨진다. local 로 가려 둔다.
    local VERSION VERSION_CODENAME PRETTY_NAME NAME ID_LIKE

    if [ -r "$os_release" ]; then
        # shellcheck disable=SC1091
        . "$os_release"
        id="${ID:-}"
        ver="${VERSION_ID:-}"
    fi

    case "$id:$ver" in
        ubuntu:22*) DISTRO_TAG='ubuntu22' ;;
        ubuntu:24*) DISTRO_TAG='ubuntu24' ;;
        ubuntu:*)   DISTRO_TAG="ubuntu${ver%%.*}" ;;
        debian:12*) DISTRO_TAG='debian12' ;;
        debian:13*) DISTRO_TAG='debian13' ;;
        debian:*)   DISTRO_TAG="debian${ver%%.*}" ;;
        *)          DISTRO_TAG='linux' ;;
    esac

    # libc6 와 libgcc-s1 만 있으면 된다. 버전 하한은 dpkg-shlibdeps 를 쓰지
    # 않고 비워 둔다 — 빌드한 배포판 이상이라는 것은 파일 이름이 말한다.
    #
    # zenity 는 Recommends 다. 없으면 파일 선택 창만 빠지고 경로를 글자로
    # 입력하게 된다(README). 그것 때문에 설치를 막을 이유가 없다.
    DEPENDS="${QC_DEB_DEPENDS:-libc6, libgcc-s1}"
    DISTRO_TAG="${QC_DISTRO_TAG:-$DISTRO_TAG}"
}

detect_target
echo "대상: $DISTRO_TAG / $ARCH"
echo "의존: $DEPENDS"

for b in "${BINS[@]}"; do
    if [ ! -x "$TARGET/$b" ]; then
        echo "오류: 빌드 산출물이 없다 → $TARGET/$b" >&2
        echo "      먼저 저장소 루트에서 'cargo build --release' 를 실행할 것." >&2
        exit 1
    fi
done

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$DIST"

# ---------------------------------------------------------------------------
# 공통 구성요소
# ---------------------------------------------------------------------------

# 데스크톱 항목. 오른쪽 클릭 메뉴(Actions)로 캡처 모드를 바로 고른다.
write_desktop() {
    cat > "$1" <<DESKTOP
[Desktop Entry]
Type=Application
Name=quriCapture
Name[ko]=quriCapture 화면 캡처
GenericName=Screen Capture
GenericName[ko]=화면 캡처
Comment=Lightweight screen capture with annotation
Comment[ko]=주석까지 되는 가벼운 화면 캡처
Exec=/usr/bin/quriCapture
Icon=quriCapture
Terminal=false
Categories=Graphics;Utility;
Keywords=screenshot;capture;screen;캡처;스크린샷;
StartupNotify=false
Actions=Region;Monitor;Window;Settings;

[Desktop Action Region]
Name=영역 선택 캡처
Exec=/usr/bin/quriCapture --region

[Desktop Action Monitor]
Name=모니터 전체 캡처
Exec=/usr/bin/quriCapture --monitor

[Desktop Action Window]
Name=활성 창 캡처
Exec=/usr/bin/quriCapture --window

[Desktop Action Settings]
Name=설정
Exec=/usr/bin/quriCapture --settings
DESKTOP
    chmod 644 "$1"
}

# 아이콘 테마에 넣을 PNG 를 크기별로 뽑는다.
#
# qc-capture-test 가 실행 파일에 박힌 .ico 에서 꺼내 준다(app/icon.rs).
# 패키지 안에 PNG 를 따로 넣어 두지 않는 이유는, 아이콘 원본이 하나뿐이고
# 그 하나가 이미 실행 파일 안에 있기 때문이다 — 두 벌이 되면 어긋난다.
write_icons() {
    local root="$1" size dir
    for size in 16 22 24 32 48 64 128 256; do
        dir="$root/usr/share/icons/hicolor/${size}x${size}/apps"
        mkdir -p "$dir"
        if ! "$TARGET/qc-capture-test" --write-icon "$size" "$dir/quriCapture.png" >/dev/null 2>&1; then
            echo "경고: ${size}px 아이콘을 뽑지 못했다." >&2
            rmdir -p "$dir" 2>/dev/null || true
        fi
    done
}

# ---------------------------------------------------------------------------
# .deb
# ---------------------------------------------------------------------------
DEB_ROOT="$STAGE/deb"
mkdir -p "$DEB_ROOT/DEBIAN" \
         "$DEB_ROOT$LIBDIR" \
         "$DEB_ROOT/usr/bin" \
         "$DEB_ROOT/usr/share/applications"

for b in "${BINS[@]}"; do
    install -m 755 "$TARGET/$b" "$DEB_ROOT$LIBDIR/$b"
done
# 사용자가 직접 부르는 둘만 PATH 에 건다. quriWatchdog 은 캡처가 띄우고,
# qc-capture-test 는 진단용이라 경로를 알고 부르는 쪽이 낫다.
ln -s "$LIBDIR/quriCapture" "$DEB_ROOT/usr/bin/quriCapture"
ln -s "$LIBDIR/quriEditor"  "$DEB_ROOT/usr/bin/quriEditor"

write_desktop "$DEB_ROOT/usr/share/applications/quriCapture.desktop"
write_icons   "$DEB_ROOT"

INSTALLED_SIZE="$(du -sk "$DEB_ROOT" | cut -f1)"

cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: $PKG_NAME
Version: $VERSION
Section: graphics
Priority: optional
Architecture: $ARCH
Maintainer: $MAINTAINER
Installed-Size: $INSTALLED_SIZE
Depends: $DEPENDS
Recommends: zenity
Suggests: tesseract-ocr, tesseract-ocr-kor
Description: 주석까지 되는 가벼운 화면 캡처 ($DISTRO_TAG)
 트레이에 상주하며 전역 단축키로 영역·모니터·창을 캡처한다. 캡처한 그림에
 도형·텍스트·모자이크 주석을 넣는 편집 창과, 화면에 띄워 두는 핀 기능이
 함께 들어 있다.
 .
 순수 Rust 로 만들어 시스템 개발 패키지를 쓰지 않는다 — 실행에 필요한 것은
 X 서버와 (트레이를 쓴다면) D-Bus 세션뿐이다.
 .
 X11 세션에서만 동작한다. Wayland 세션에서는 Xwayland 위의 창만 보인다.
 이 패키지는 $DISTRO_TAG 에서 빌드했으므로 더 낮은 버전의 배포판에서는
 glibc 가 맞지 않아 실행되지 않는다.
CONTROL

cat > "$DEB_ROOT/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e

case "$1" in
  configure)
    # 아이콘과 데스크톱 항목을 데스크톱이 바로 알아보게 한다. 둘 다 없어도
    # 되는 도구라 실패해도 설치를 깨뜨리지 않는다.
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
      gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
    fi
    if command -v update-desktop-database >/dev/null 2>&1; then
      update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
    fi

    # 여기서는 자동 실행을 등록하지 않는다. postinst 는 root 로 돌고,
    # 등록할 자리는 **사용자 홈**(~/.config/autostart)이다. 어느 사용자의
    # 홈인지 알 수 없고, /etc/xdg/autostart 에 넣으면 그 기계의 모든
    # 계정에 켜진다 — 패키지 하나 깔았다고 할 일이 아니다.
    #
    # 대신 quriCapture 를 처음 띄울 때 본인이 등록한다. 기본값이
    # 「로그인할 때 자동 실행」이고, 설정 파일이 없던 첫 실행에서 그
    # 기본값을 실제 .desktop 으로 옮긴다(quri-capture 의 App::new).
    echo "설치했습니다. 'quriCapture' 로 실행하거나 앱 목록에서 엽니다."
    echo "처음 실행하면 로그인할 때 자동 실행이 함께 켜집니다."
    echo "끄려면 트레이 메뉴의 [설정…]에서 체크를 해제합니다."
    ;;
esac

exit 0
POSTINST

cat > "$DEB_ROOT/DEBIAN/prerm" <<'PRERM'
#!/bin/sh
set -e

case "$1" in
  remove|upgrade|deconfigure)
    # 돌고 있으면 먼저 재운다. --quit 은 워치독까지 같이 끝내고, 데스크톱에서
    # 빼앗아 온 단축키를 돌려준 뒤 나간다 — 그냥 kill 하면 그 단축키가
    # 사라진 채로 남는다.
    if command -v quriCapture >/dev/null 2>&1; then
      quriCapture --quit >/dev/null 2>&1 || true
    fi
    ;;
esac

exit 0
PRERM

cat > "$DEB_ROOT/DEBIAN/postrm" <<'POSTRM'
#!/bin/sh
set -e

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi

# 설정·로그·캡처한 그림은 사용자 홈에 있고 건드리지 않는다. purge 에서도
# 지우지 않는다 — 찍어 둔 그림을 패키지 제거로 잃으면 안 된다.
exit 0
POSTRM

chmod 755 "$DEB_ROOT/DEBIAN/postinst" "$DEB_ROOT/DEBIAN/prerm" "$DEB_ROOT/DEBIAN/postrm"

DEB_FILE="$DIST/${PKG_NAME}_${VERSION}_${DISTRO_TAG}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB_FILE" >/dev/null
echo "생성: $DEB_FILE"

# ---------------------------------------------------------------------------
# .tar.gz (deb 를 못 쓰는 환경용)
# ---------------------------------------------------------------------------
TAR_NAME="quriCapture-${VERSION}-${DISTRO_TAG}-${ARCH}"
TAR_ROOT="$STAGE/$TAR_NAME"
mkdir -p "$TAR_ROOT/bin"

for b in "${BINS[@]}"; do
    install -m 755 "$TARGET/$b" "$TAR_ROOT/bin/$b"
done
write_desktop "$TAR_ROOT/quriCapture.desktop"

# 루트 없이 홈에만 넣는 설치 스크립트를 그대로 넣는다. 저장소의
# packaging/deb/install.sh 와 하는 일이 같지만, 그쪽은 target/release 를 보고
# 이쪽은 같이 풀린 bin/ 을 본다.
cat > "$TAR_ROOT/install.sh" <<'INSTALL'
#!/usr/bin/env bash
# quriCapture 설치 — sudo 없이 사용자 홈에만 넣는다.
set -euo pipefail

cd "$(dirname "$0")"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_ROOT="${HOME}/.local/share/icons/hicolor"

mkdir -p "$BIN_DIR"
# 넷이 같은 폴더에 있어야 한다. 서로를 자기 옆에서 찾는다.
install -m 755 bin/* "$BIN_DIR/"
echo "→ 실행 파일 $BIN_DIR"

for size in 16 22 24 32 48 64 128 256; do
    dir="${ICON_ROOT}/${size}x${size}/apps"
    mkdir -p "$dir"
    "$BIN_DIR/qc-capture-test" --write-icon "$size" "$dir/quriCapture.png" >/dev/null 2>&1 || true
done
command -v gtk-update-icon-cache >/dev/null 2>&1 &&
    gtk-update-icon-cache -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
echo "→ 아이콘 $ICON_ROOT"

mkdir -p "$APP_DIR"
sed "s|/usr/bin/quriCapture|${BIN_DIR}/quriCapture|g" \
    quriCapture.desktop > "${APP_DIR}/quriCapture.desktop"
command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
echo "→ 애플리케이션 메뉴 $APP_DIR"

# 설치만 하고 끝내면 트레이에 아무것도 안 나타난다 — 파일만 놓였을 뿐
# 프로그램이 떠 있지 않아서다. 다음 로그인부터 뜨도록 등록하고, 지금도
# 한 번 띄운다. 등록 내용은 손으로 적지 않고 프로그램에게 시킨다
# (Exec= 에 들어갈 것이 워치독이라는 판단은 autostart.rs 한 곳에 있다).
echo "→ 로그인할 때 자동 실행"
printf '   %s\n' "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/quriCapture.desktop"
"$BIN_DIR/quriCapture" --enable-autostart >/dev/null ||
    echo "   ⚠ 등록하지 못했습니다. 트레이 메뉴의 [설정…]에서 켤 수 있습니다." >&2

echo "→ 지금 띄우기"
if [ -n "${DISPLAY:-}" ]; then
    # 이미 떠 있으면 새 실행 파일로 안 바뀐다. 먼저 재운다.
    "$BIN_DIR/quriCapture" --quit >/dev/null 2>&1 || true
    sleep 1
    setsid "$BIN_DIR/quriCapture" >/dev/null 2>&1 < /dev/null &
    disown 2>/dev/null || true
    echo "   트레이 아이콘을 확인하세요."
else
    echo "   DISPLAY 가 없습니다 — X11 세션에서 'quriCapture' 로 띄우세요."
fi

echo
echo "설치했습니다."
case ":${PATH}:" in
    *":${BIN_DIR}:"*) echo "  실행:  quriCapture" ;;
    *) echo "  실행:  ${BIN_DIR}/quriCapture   (PATH 에 ${BIN_DIR} 를 넣으면 이름만으로 됩니다)" ;;
esac
echo "  자동 실행을 끄려면 트레이 메뉴의 [설정…]에서 체크를 해제하세요."
INSTALL
chmod 755 "$TAR_ROOT/install.sh"

# 버전·배포판을 끼워 넣어야 해서 **비따옴표 히어독**이다. 그래서 본문의
# $ 가 전부 전개된다 — 글자로 남겨야 하는 것은 \$ 로 적는다.
# (set -u 가 걸려 있어, 러너처럼 그 변수가 없는 곳에서는 전개가 아니라
#  스크립트가 그 자리에서 죽는다. 실제로 릴리스 CI 가 여기서 깨졌다.)
cat > "$TAR_ROOT/README.txt" <<README
quriCapture $VERSION ($DISTRO_TAG/$ARCH)

이 빌드는 $DISTRO_TAG 에서 만들었다. 더 낮은 버전의 배포판에서는 glibc 가
맞지 않아 실행되지 않는다(그 반대는 된다).

가능하면 .deb 를 쓸 것. 이 tar.gz 는 **sudo 없이 홈에만** 넣고 싶을 때 쓴다.

    ./install.sh

넣는 곳
    ~/.local/bin/{quriCapture,quriEditor,quriWatchdog,qc-capture-test}
    ~/.local/share/applications/quriCapture.desktop
    ~/.local/share/icons/hicolor/<크기>/apps/quriCapture.png

네 실행 파일은 반드시 **같은 폴더**에 있어야 한다. 서로를 자기 옆에서
찾는다. 빠져 있으면 그 기능만 조용히 동작하지 않는다 — quriEditor 가
없으면 편집 모드 대신 클립보드·파일로 가고, quriWatchdog 이 없으면
자동 복구와 자동 실행 등록이 캡처 본체로 되돌아간다.

필요한 것
    X11 세션. Wayland 세션에서는 Xwayland 위의 창만 보인다
    (\$XDG_SESSION_TYPE 으로 확인).
    트레이 아이콘은 D-Bus 세션과 StatusNotifierItem 을 그릴 쪽이 필요하다.
    GNOME 이라면 [확장] 앱에서 Ubuntu AppIndicators 를 켠다.
    파일 선택 창은 zenity 를 부른다. 없으면 경로를 글자로 입력한다.

설정 · 로그 · 저장 위치
    ~/.config/quriCapture/config.json
    ~/.local/state/quriCapture/quriCapture.log
    ~/Pictures/quriCapture/

제거
    rm -f ~/.local/bin/{quriCapture,quriEditor,quriWatchdog,qc-capture-test}
    rm -f ~/.local/share/applications/quriCapture.desktop
    rm -f ~/.local/share/icons/hicolor/*/apps/quriCapture.png
    rm -f ~/.config/autostart/quriCapture.desktop

    먼저 'quriCapture --quit' 으로 끝낼 것. 데스크톱에서 빼앗아 온 단축키를
    돌려준 뒤에 나간다.
README

TAR_FILE="$DIST/${TAR_NAME}.tar.gz"
tar -czf "$TAR_FILE" -C "$STAGE" "$TAR_NAME"
echo "생성: $TAR_FILE"

ls -lh "$DIST"

#!/usr/bin/env bash
# Build the Debian package (t1-customizer_<version>_amd64.deb) for
# T1-Customizer. Run from anywhere; paths resolve from this script.
#
# The release binaries are built with cargo first (unless both already
# exist under rust/target/release). The Depends: line of the control
# file is derived from the binaries' actual DT_NEEDED entries.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_DIR="$ROOT/rust"
OUT_DIR="$ROOT/dist-deb"
PKG_NAME="t1-customizer"

VERSION="$(grep -m1 '^version' "$RUST_DIR/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
if [ -z "$VERSION" ]; then
    echo "could not read version from $RUST_DIR/Cargo.toml" >&2
    exit 1
fi

BIN_GUI="$RUST_DIR/target/release/t1-keyboard-config-gui"
BIN_CLI="$RUST_DIR/target/release/t1-keyboard-config"

if [ ! -x "$BIN_GUI" ] || [ ! -x "$BIN_CLI" ]; then
    echo "building release binaries..."
    (cd "$RUST_DIR" && cargo build --release)
fi

# Map a shared-library soname to the Debian package that provides it.
deb_pkg_for_soname() {
    case "$1" in
        libc.so.*|libm.so.*|libdl.so.*|libpthread.so.*|librt.so.*|libgcc_s.so.*) echo "libc6" ;;
        libgtk-3.so.*)        echo "libgtk-3-0t64 | libgtk-3-0" ;;
        libgdk-3.so.*)        echo "libgtk-3-0t64 | libgtk-3-0" ;;
        libglib-2.0.so.*|libgobject-2.0.so.*|libgio-2.0.so.*) echo "libglib2.0-0t64 | libglib2.0-0" ;;
        libgmodule-2.0.so.*)  echo "libglib2.0-0t64 | libglib2.0-0" ;;
        libcairo.so.*)        echo "libcairo2" ;;
        libcairo-gobject.so.*) echo "libcairo-gobject2" ;;
        libpango-1.0.so.*)    echo "libpango-1.0-0" ;;
        libpangocairo-1.0.so.*) echo "libpangocairo-1.0-0" ;;
        libpangoft2-1.0.so.*) echo "libpangoft2-1.0-0" ;;
        libatk-1.0.so.*)      echo "libatk1.0-0t64 | libatk1.0-0" ;;
        libgdk_pixbuf-2.0.so.*) echo "libgdk-pixbuf-2.0-0" ;;
        libayatana-appindicator3.so.*) echo "libayatana-appindicator3-1" ;;
        libdbusmenu-glib.so.*) echo "libdbusmenu-glib4" ;;
        libepoxy.so.*)        echo "libepoxy0" ;;
        libGL.so.*)           echo "libgl1" ;;
        libEGL.so.*)          echo "libegl1" ;;
        libxkbcommon.so.*)    echo "libxkbcommon0" ;;
        libwayland-client.so.*) echo "libwayland-client0" ;;
        libwayland-cursor.so.*) echo "libwayland-cursor0" ;;
        libwayland-egl.so.*)  echo "libwayland-egl1" ;;
        libX11.so.*)          echo "libx11-6" ;;
        libXcursor.so.*)      echo "libxcursor1" ;;
        libXrandr.so.*)       echo "libxrandr2" ;;
        libXi.so.*)           echo "libxi6" ;;
        libXinerama.so.*)     echo "libxinerama1" ;;
        libudev.so.*)         echo "libudev1" ;;
        libfontconfig.so.*)   echo "libfontconfig1" ;;
        libfreetype.so.*)     echo "libfreetype6" ;;
        libharfbuzz.so.*)     echo "libharfbuzz0b" ;;
        libz.so.*)            echo "zlib1g" ;;
        *) echo "" ;;
    esac
}

declare -A DEPS=()
for bin in "$BIN_GUI" "$BIN_CLI"; do
    # Direct DT_NEEDED entries only: transitive libraries are pulled in
    # by the Depends of the packages listed here.
    while read -r soname; do
        [ -n "$soname" ] || continue
        pkg="$(deb_pkg_for_soname "$soname")"
        if [ -n "$pkg" ]; then
            DEPS["$pkg"]=1
        else
            echo "warning: no Debian package mapping for $soname (from $bin)" >&2
        fi
    done < <(readelf -d "$bin" | awk '/NEEDED/ {gsub(/[][]/, "", $NF); print $NF}' | sort -u)
done

# tray-icon loads libayatana-appindicator3 via dlopen at runtime, so it
# never shows up in ldd output, but the tray icon needs it installed.
DEPS["libayatana-appindicator3-1"]=1

DEPENDS="$(printf '%s\n' "${!DEPS[@]}" | sort | awk 'NR > 1 { printf ", " } { printf "%s", $0 } END { printf "\n" }')"
echo "version: $VERSION"
echo "depends: $DEPENDS"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/DEBIAN" \
         "$STAGE/usr/bin" \
         "$STAGE/usr/share/applications" \
         "$STAGE/usr/share/icons/hicolor/1024x1024/apps" \
         "$STAGE/usr/lib/udev/rules.d" \
         "$STAGE/usr/share/doc/$PKG_NAME"

install -m 0755 "$BIN_GUI" "$STAGE/usr/bin/t1-keyboard-config-gui"
install -m 0755 "$BIN_CLI" "$STAGE/usr/bin/t1-keyboard-config"
install -m 0644 "$ROOT/packaging/t1-customizer.desktop" \
    "$STAGE/usr/share/applications/t1-customizer.desktop"
install -m 0644 "$ROOT/icons/app-1024.png" \
    "$STAGE/usr/share/icons/hicolor/1024x1024/apps/t1-customizer.png"
install -m 0644 "$ROOT/packaging/udev/99-t1-keyboard.rules" \
    "$STAGE/usr/lib/udev/rules.d/99-t1-keyboard.rules"
install -m 0644 "$ROOT/LICENSE" "$STAGE/usr/share/doc/$PKG_NAME/copyright"

cat > "$STAGE/DEBIAN/control" <<EOF
Package: $PKG_NAME
Version: $VERSION
Section: utils
Priority: optional
Architecture: amd64
Maintainer: AppWizz Kai
Depends: $DEPENDS
Recommends: pipewire-utils
Description: T1 mini keyboard configuration tool
 Free configuration tool for the T1 mini keyboard (VID 1189 / PID 8890):
 key assignments, media/mouse actions, LED modes, device presets and a
 resident monitor that maps the dial to OS volume.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
    udevadm trigger || true
fi
#DEBHELPER#
exit 0
EOF
chmod 0755 "$STAGE/DEBIAN/postinst"

# dpkg-deb insists on 0755 directories regardless of the build umask.
find "$STAGE" -type d -exec chmod 0755 {} +

mkdir -p "$OUT_DIR"
DEB_FILE="$OUT_DIR/${PKG_NAME}_${VERSION}_amd64.deb"
rm -f "$DEB_FILE"
if command -v fakeroot >/dev/null 2>&1; then
    fakeroot dpkg-deb --build "$STAGE" "$DEB_FILE"
else
    dpkg-deb --root-owner-group --build "$STAGE" "$DEB_FILE"
fi
echo "built: $DEB_FILE"

#!/usr/bin/env bash
# Bangun AppImage Drop Runner (x86_64) dengan runtime type2 statis sehingga tidak
# membutuhkan libfuse2 di komputer pengguna.
#
# Pemakaian:
#   ./scripts/build-appimage.sh
#   VERSION=0.1.0 OUT_DIR=dist ./scripts/build-appimage.sh
#
# Untuk rilis resmi, jalankan di Ubuntu 22.04 (glibc 2.35, GTK 4.6) agar AppImage
# dapat berjalan di banyak distro Linux x86_64. Alat bantu diunduh ke
# target/appimage/tools dan dijalankan dengan APPIMAGE_EXTRACT_AND_RUN=1, jadi FUSE
# juga tidak diperlukan saat membangun.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}"
if [ -z "$VERSION" ]; then
  echo "Error: versi tidak bisa dibaca dari Cargo.toml; set VERSION." >&2
  exit 1
fi
ARCH="${ARCH:-x86_64}"
if [ "$ARCH" != "x86_64" ]; then
  echo "Error: skrip ini hanya mendukung x86_64 (ARCH=$ARCH)." >&2
  exit 1
fi

OUT_DIR="${OUT_DIR:-$ROOT/dist}"
BUILD_DIR="${BUILD_DIR:-$ROOT/target/appimage}"
TOOLS_DIR="${TOOLS_DIR:-$BUILD_DIR/tools}"
APPDIR="$BUILD_DIR/DropRunner.AppDir"

# Versi alat bantu yang dipatok agar hasil build dapat diulang.
LINUXDEPLOY_TAG="1-alpha-20251107-1"
PLUGIN_GTK_COMMIT="87d45fbe85bfcb31d885c4c66baba34b26443997"
LINUXDEPLOY_URL="https://github.com/linuxdeploy/linuxdeploy/releases/download/${LINUXDEPLOY_TAG}/linuxdeploy-${ARCH}.AppImage"
PLUGIN_GTK_URL="https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/${PLUGIN_GTK_COMMIT}/linuxdeploy-plugin-gtk.sh"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage"
RUNTIME_URL="https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-${ARCH}"

need() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "Error: '$1' tidak ditemukan di PATH. Pasang paket yang menyediakannya lalu coba lagi." >&2
    exit 1
  fi
}
need cargo
need curl
need rsvg-convert
need sed
need sha256sum

mkdir -p "$TOOLS_DIR" "$BUILD_DIR" "$OUT_DIR"

fetch() {
  local url="$1" dest="$2"
  if [ ! -s "$dest" ]; then
    echo "Mengunduh $(basename "$dest")..."
    curl -fsSL --retry 3 -o "$dest.part" "$url"
    mv "$dest.part" "$dest"
  fi
}

LINUXDEPLOY="$TOOLS_DIR/linuxdeploy-${ARCH}.AppImage"
PLUGIN_GTK="$TOOLS_DIR/linuxdeploy-plugin-gtk.sh"
APPIMAGETOOL="$TOOLS_DIR/appimagetool-${ARCH}.AppImage"
RUNTIME="$TOOLS_DIR/runtime-${ARCH}"

fetch "$LINUXDEPLOY_URL" "$LINUXDEPLOY"
fetch "$PLUGIN_GTK_URL" "$PLUGIN_GTK"
fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL"
fetch "$RUNTIME_URL" "$RUNTIME"
chmod +x "$LINUXDEPLOY" "$PLUGIN_GTK" "$APPIMAGETOOL" "$RUNTIME"

# Plugin GTK 4 mengharuskan direktori $libdir/gtk-4.0 ada. Arch dan sebagian distro
# lain tidak mengirim direktori itu karena tidak punya modul GTK 4 terpisah. Lewati
# penyalinannya bila tidak ada; di Debian/Ubuntu tetap berjalan seperti biasa.
if ! grep -q 'skip-if-missing' "$PLUGIN_GTK"; then
  sed -i 's|^        copy_lib_tree "$gtk4_libdir" "$APPDIR/"$|        if [ -d "$gtk4_libdir" ]; then copy_lib_tree "$gtk4_libdir" "$APPDIR/"; fi # skip-if-missing|' "$PLUGIN_GTK"
fi

echo "==> Membangun binary rilis (versi $VERSION)"
cargo build --release --locked

prepare_appdir() {
  rm -rf "$APPDIR"
  mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
    "$APPDIR/usr/share/metainfo"
  install -Dm755 target/release/drop-runner "$APPDIR/usr/bin/drop-runner"
  sed "s|@EXEC@|drop-runner|" packaging/id.ikas.DropRunner.desktop \
    > "$APPDIR/usr/share/applications/id.ikas.DropRunner.desktop"
  rsvg-convert -w 256 -h 256 assets/drop-runner.svg \
    -o "$APPDIR/usr/share/icons/hicolor/256x256/apps/drop-runner.png"
  install -Dm644 assets/drop-runner.svg \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/drop-runner.svg"
  install -Dm644 packaging/id.ikas.DropRunner.appdata.xml \
    "$APPDIR/usr/share/metainfo/id.ikas.DropRunner.appdata.xml"
}

run_linuxdeploy() {
  "$LINUXDEPLOY" \
    --appdir "$APPDIR" \
    --executable "$APPDIR/usr/bin/drop-runner" \
    --desktop-file "$APPDIR/usr/share/applications/id.ikas.DropRunner.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/256x256/apps/drop-runner.png" \
    --plugin gtk
}

export PATH="$TOOLS_DIR:$PATH"
export DEPLOY_GTK_VERSION=4
export APPIMAGE_EXTRACT_AND_RUN=1
export ARCH

echo "==> Menyiapkan AppDir"
prepare_appdir
if [ -n "${NO_STRIP:-}" ]; then
  echo "==> Menjalankan linuxdeploy + plugin GTK 4 (NO_STRIP aktif)"
  run_linuxdeploy
else
  echo "==> Menjalankan linuxdeploy + plugin GTK 4"
  unset NO_STRIP
  if ! run_linuxdeploy; then
    # strip bawaan linuxdeploy bisa terlalu lama untuk pustaka distro yang lebih baru
    # (mis. section .relr.dyn). Ulangi tanpa strip agar build tetap berhasil.
    echo "Peringatan: linuxdeploy gagal, kemungkinan karena strip bawaan terlalu lama." >&2
    echo "Mencoba ulang tanpa strip (NO_STRIP=1)..." >&2
    prepare_appdir
    NO_STRIP=1 run_linuxdeploy
  fi
fi

echo "==> Membuat AppImage dengan runtime type2 statis"
ln -sfn usr/share/icons/hicolor/256x256/apps/drop-runner.png "$APPDIR/.DirIcon"
OUT_FILE="$OUT_DIR/DropRunner-${VERSION}-${ARCH}.AppImage"
rm -f "$OUT_FILE" "$OUT_FILE.sha256"
VERSION="$VERSION" ARCH="$ARCH" "$APPIMAGETOOL" \
  --runtime-file "$RUNTIME" \
  "$APPDIR" "$OUT_FILE"

(
  cd "$OUT_DIR"
  sha256sum "$(basename "$OUT_FILE")" > "$(basename "$OUT_FILE").sha256"
)

echo "Selesai:"
echo "  $OUT_FILE"
echo "  $OUT_FILE.sha256"

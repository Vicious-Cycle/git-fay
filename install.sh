#!/usr/bin/env sh
set -eu

REPO="Vicious-Cycle/git-fay"
INSTALL_DIR="${FAY_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Linux)
    case "$ARCH" in
      x86_64|amd64) TARGET="x86_64-unknown-linux-gnu" ;;
      *) echo "Unsupported Linux architecture: $ARCH" >&2; exit 1 ;;
    esac
    ;;
  Darwin)
    case "$ARCH" in
      arm64|aarch64) TARGET="aarch64-apple-darwin" ;;
      x86_64) TARGET="x86_64-apple-darwin" ;;
      *) echo "Unsupported macOS architecture: $ARCH" >&2; exit 1 ;;
    esac
    ;;
  *)
    echo "Unsupported OS: $OS (for Windows, download the .zip from GitHub Releases)" >&2
    exit 1
    ;;
esac

URL="https://github.com/${REPO}/releases/latest/download/git-fay-${TARGET}.tar.gz"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading git-fay for ${TARGET}..."
curl -fsSL "$URL" -o "${TMP_DIR}/git-fay.tar.gz"
tar -xzf "${TMP_DIR}/git-fay.tar.gz" -C "$TMP_DIR"

mkdir -p "$INSTALL_DIR"
install -m 755 "${TMP_DIR}/git-fay" "${INSTALL_DIR}/git-fay"
install -m 755 "${TMP_DIR}/fay" "${INSTALL_DIR}/fay"

echo "Installed git-fay and fay to ${INSTALL_DIR}"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "Add to your PATH: export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
esac

"${INSTALL_DIR}/git-fay" --version

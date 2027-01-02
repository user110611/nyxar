#!/bin/sh
# nyxar installer for macOS and Linux.
#   curl -fsSL https://raw.githubusercontent.com/nyxar-project/nyxar/main/install.sh | sh
# Installs the latest release to ~/.local/bin (or $NYXAR_INSTALL_DIR).
set -eu

repo="nyxar-project/nyxar"
dir="${NYXAR_INSTALL_DIR:-$HOME/.local/bin}"

case "$(uname -s)" in
  Linux) os="unknown-linux-gnu" ;;
  Darwin) os="apple-darwin" ;;
  *) echo "nyxar: unsupported OS $(uname -s); use: cargo install --git https://github.com/$repo nyxar" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  arm64 | aarch64) arch="aarch64" ;;
  *) echo "nyxar: unsupported CPU $(uname -m)" >&2; exit 1 ;;
esac
target="$arch-$os"

tag=$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n1)
[ -n "$tag" ] || { echo "nyxar: could not find the latest release" >&2; exit 1; }
name="nyxar-$tag-$target"
url="https://github.com/$repo/releases/download/$tag/$name.tar.gz"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "nyxar: downloading $name..."
curl -fsSL "$url" -o "$tmp/nyxar.tar.gz"
tar -xzf "$tmp/nyxar.tar.gz" -C "$tmp"
mkdir -p "$dir"
install -m 755 "$tmp/$name/nyxar" "$dir/nyxar"

echo "nyxar $tag installed to $dir/nyxar"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add it to your PATH:  export PATH=\"$dir:\$PATH\"" ;;
esac

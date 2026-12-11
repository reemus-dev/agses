#!/usr/bin/env bash
# Builds and checks the release archives, and writes the Homebrew formula and
# npm package that install them. The release workflow runs all four.
#
#   release.sh build [target]   archive for this machine or a target, into dist/release
#   release.sh check [target]   run the target's archive, and the npm package on this machine
#   release.sh formula          Homebrew formula for the archives in dist/release/checksums.txt
#   release.sh npm              npm package in dist/npm, with a build from each archive in dist/release
#
# Cargo.toml holds the version, and the release workflow checks that the tag
# matches it.
set -euo pipefail

USAGE="usage: release.sh build [target]|check [target]|formula|npm"
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/dist/release
cd "$ROOT"
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)

archive() { echo "agses_${VERSION}_$1_$2.tar.gz"; }

host() { rustc -vV | sed -n 's/^host: //p'; }

# Sets target, os and arch for a target triple, this machine's by default.
platform() {
  target=${1:-$(host)}
  case $target in
    aarch64-apple-darwin) os=darwin arch=arm64 ;;
    x86_64-apple-darwin) os=darwin arch=x86_64 ;;
    aarch64-unknown-linux-gnu) os=linux arch=arm64 ;;
    x86_64-unknown-linux-gnu) os=linux arch=x86_64 ;;
    *) echo "release.sh: unsupported target $target" >&2; exit 1 ;;
  esac
}

build() {
  platform "$1"
  rustup target add "$target"
  cargo build --release --locked --target "$target"
  mkdir -p "$OUT"
  tar -czf "$OUT/$(archive "$os" "$arch")" -C "target/$target/release" agses -C "$ROOT" LICENSE
  ls -l "$OUT"
}

# Checks the version a binary prints, then lists the fixture sessions with it.
smoke() {
  local printed
  printed=$("$1" --version)
  if [ "$printed" != "$VERSION" ]; then
    echo "release.sh: $1 --version printed '$printed', not '$VERSION'" >&2
    exit 1
  fi
  CLAUDE_CONFIG_DIR=$ROOT/tests/fixtures "$1" sessions --all --format json >/dev/null
}

check() {
  platform "$1"
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  tar -xzf "$OUT/$(archive "$os" "$arch")" -C "$dir"
  smoke "$dir/agses"

  # The npm package runs the build for the machine's own architecture, so only
  # this machine's target runs through it.
  if [ "$target" = "$(host)" ]; then
    npm_package
    npm pack --silent --pack-destination "$dir" ./dist/npm >/dev/null
    npm install --global --silent --prefix "$dir/npm" "$dir"/agses-cli-*.tgz
    smoke "$dir/npm/bin/agses"
  fi
}

formula() {
  local base=https://github.com/reemus-dev/agses/releases/download/v$VERSION
  sha() {
    awk -v file="$(archive "$1" "$2")" '
      $2 == file {print $1; found = 1}
      END {if (!found) {print "release.sh: " file " is not in checksums.txt" >"/dev/stderr"; exit 1}}
    ' "$OUT/checksums.txt"
  }
  local darwin_arm64 darwin_x86_64 linux_arm64 linux_x86_64
  darwin_arm64=$(sha darwin arm64)
  darwin_x86_64=$(sha darwin x86_64)
  linux_arm64=$(sha linux arm64)
  linux_x86_64=$(sha linux x86_64)
  cat <<EOF
class Agses < Formula
  desc "Find, outline, read, search and rename Claude Code sessions"
  homepage "https://github.com/reemus-dev/agses"
  version "$VERSION"
  license "MIT"

  # Homebrew's style check allows no url in on_arm and on_intel blocks.
  on_macos do
    if Hardware::CPU.arm?
      url "$base/$(archive darwin arm64)"
      sha256 "$darwin_arm64"
    else
      url "$base/$(archive darwin x86_64)"
      sha256 "$darwin_x86_64"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "$base/$(archive linux arm64)"
      sha256 "$linux_arm64"
    else
      url "$base/$(archive linux x86_64)"
      sha256 "$linux_x86_64"
    end
  end

  def install
    bin.install "agses"
    generate_completions_from_executable(bin/"agses", "complete")
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/agses --version")
  end
end
EOF
}

npm_package() {
  local package=$ROOT/dist/npm file build
  rm -rf "$package"
  mkdir -p "$package"
  cp npm/package.json npm/bin.js README.md LICENSE "$package"
  (cd "$package" && npm pkg set version="$VERSION")
  for file in "$OUT/agses_${VERSION}_"*.tar.gz; do
    # bin.js finds a build by Node's platform and arch names.
    build=${file%.tar.gz}
    build=${build#"$OUT/agses_${VERSION}_"}
    build=${build/_/-}
    build=${build/x86_64/x64}
    mkdir -p "$package/bin/$build"
    tar -xzf "$file" -C "$package/bin/$build" --exclude LICENSE
  done
  ls "$package/bin"
}

case ${1:-} in
  build) build "${2:-}" ;;
  check) check "${2:-}" ;;
  formula) formula ;;
  npm) npm_package ;;
  *) echo "$USAGE" >&2; exit 2 ;;
esac

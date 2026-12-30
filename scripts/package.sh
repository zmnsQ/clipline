#!/usr/bin/env bash
# Usage: scripts/package.sh [windows|macos|all]
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(awk -F'"' '/^version *=/ {print $2; exit}' Cargo.toml)
: "${version:?missing package version}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
out="$PWD/release"
mkdir -p "$out"
work=$(mktemp -d "$out/.clipline.XXXXXX")
trap 'rm -r "$work"' EXIT

write_notices() {
  local target=$1 dest=$2 package release license folder text
  cp LICENSE assets/*LICENSE*.txt assets/credits.txt "$dest/"
  # Include dependency licenses, font notices and source links for this target.
  cargo tree --locked --target "$target" --edges normal --prefix none --format '{p} {l}' |
    sed 's/ (\*)$//' | LC_ALL=C sort -u |
    while read -r package release license; do
      if [[ "$package" == clipline ]]; then continue; fi
      release=${release#v}
      printf '\n%s %s — %s\nhttps://crates.io/crates/%s/%s\n' "$package" "$release" "$license" "$package" "$release"
      for folder in "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/"$package-$release"; do
        for text in "$folder"/{LICENSE*,NOTICE*,COPYING*,fonts/*.txt}; do
          if [[ -f "$text" ]]; then
            printf '\n'
            cat "$text"
            printf '\n'
          fi
        done
      done
    done > "$dest/THIRD_PARTY_NOTICES.txt"
}

archive() {
  local zipfile="Clipline-$version-$1.zip"
  (cd "$work" && zip -qry "$zipfile" "$2" && unzip -tq "$zipfile")
  mv "$work/$zipfile" "$out/"
  (cd "$out" && shasum -a 256 "$zipfile" > "$zipfile.sha256" && shasum -a 256 -c "$zipfile.sha256")
}

build_windows() {
  local target=x86_64-pc-windows-gnullvm
  local dest="$work/Clipline"
  mkdir "$dest"
  sed "s/@VERSION@/$version/g; s/@NUMERIC_VERSION@/${version//./,},0/g" scripts/Clipline.rc > "$work/icon.rc"
  x86_64-w64-mingw32-windres -i "$work/icon.rc" -O coff -o "$work/icon.o"
  export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER:-x86_64-w64-mingw32-clang}"
  cargo rustc --locked --release --target "$target" --bin clipline -- -C "link-arg=$work/icon.o"
  cp "$CARGO_TARGET_DIR/$target/release/clipline.exe" "$dest/Clipline.exe"
  write_notices "$target" "$dest"
  archive win32-x64 Clipline
}

build_mac() {
  local target=$1
  local app="$work/Clipline.app"
  local bundle="$app/Contents"
  export MACOSX_DEPLOYMENT_TARGET=11.0
  if [[ $(uname -s) != Darwin ]]; then
    : "${SDKROOT:?Set SDKROOT to the macOS SDK directory}"
    export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS='-C linker=rust-lld -C linker-flavor=ld64.lld'
    export CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS="$CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS"
  fi
  cargo build --locked --release --target "$target" --bin clipline
  mkdir -p "$bundle/MacOS" "$bundle/Resources"
  install -m 755 "$CARGO_TARGET_DIR/$target/release/clipline" "$bundle/MacOS/Clipline"
  cp build/icon.icns "$bundle/Resources/Clipline.icns"
  sed "s/@VERSION@/$version/g" scripts/Info.plist > "$bundle/Info.plist"
  write_notices "$target" "$bundle/Resources"
  chmod 755 "$app" "$bundle" "$bundle/MacOS" "$bundle/Resources"
  chmod 644 "$bundle/Info.plist" "$bundle/Resources/"*
  if [[ $(uname -s) == Darwin ]]; then
    codesign --force --sign - "$app"
    codesign --verify --strict "$app"
  else
    # Ad-hoc signature, no Developer ID or notarization.
    "${RCODESIGN:-rcodesign}" sign "$app"
    "${RCODESIGN:-rcodesign}" print-signature-info "$bundle/MacOS/Clipline" > "$work/signature.txt"
    grep -q 'ADHOC' "$work/signature.txt"
    grep -q 'identifier: com.clipline.desktop' "$work/signature.txt"
  fi
  archive "darwin-$2" Clipline.app
  mv "$app" "$work/Clipline-$2.app"
}

case "${1:-all}" in
  windows) build_windows ;;
  macos) build_mac aarch64-apple-darwin arm64; build_mac x86_64-apple-darwin x64 ;;
  all) build_windows; build_mac aarch64-apple-darwin arm64; build_mac x86_64-apple-darwin x64 ;;
  *) echo "Usage: $0 [windows|macos|all]" >&2; exit 2 ;;
esac

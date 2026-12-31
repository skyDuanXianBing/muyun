#!/bin/sh
# Both binaries come from the same checkout. Never install or update a server.
set -eu
cd "$(dirname "$0")/../../.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}"
unset HERDR_SOCKET_PATH HERDR_CLIENT_SOCKET_PATH
# The stable channel ignores HERDR_BUILD_ID. Never ship an ambiguous personal
# build, even when Cargo has a previously built stable CLI in the same target.
[ "${HERDR_BUILD_CHANNEL:-}" = preview ] || {
    echo "Set HERDR_BUILD_CHANNEL=preview for a desktop build" >&2
    exit 1
}
case "${HERDR_BUILD_ID:-}" in
    ''|*[!a-zA-Z0-9.-]*|[.-]*|*..*|*.)
        echo "Set HERDR_BUILD_ID to a nonempty build identifier" >&2
        exit 1 ;;
esac
base=crates/herdr-desktop
ui="$base/ui"
name=$(awk -F"'" '/^export const APP_NAME_EN = / { print $2 }' "$ui/js/app-name.js")
display=$(awk -F"'" '/^export const APP_NAME = / { print $2 }' "$ui/js/app-name.js")
case "$name" in ''|*[!a-zA-Z0-9_-]*) echo "Invalid application name" >&2; exit 1;; esac
[ -n "$display" ] || exit 1
out=${1:-"$CARGO_TARGET_DIR/$name.app"}
[ ! -e "$out" ] || { echo "Output already exists; choose a new destination" >&2; exit 1; }
# Panic messages embed source paths. Never ship the builder's home or checkout.
# The encoded form keeps paths with spaces intact and wins over RUSTFLAGS.
sep=$(printf '\037')
flags=${CARGO_ENCODED_RUSTFLAGS:-$(printf '%s' "${RUSTFLAGS:-}" | tr -s ' ' '\037')}
export CARGO_ENCODED_RUSTFLAGS="${flags:+$flags$sep}--remap-path-prefix=$HOME=/build${sep}--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo${sep}--remap-path-prefix=$PWD=/muyun"
case "${CARGO_BUILD_TARGET:-}" in
    '') bins="$CARGO_TARGET_DIR/release";;
    aarch64-apple-darwin|x86_64-apple-darwin) bins="$CARGO_TARGET_DIR/$CARGO_BUILD_TARGET/release";;
    *) echo "Expected a macOS target" >&2; exit 1;;
esac
cargo build --release --locked -p herdr -p herdr-desktop
for bin in herdr herdr-desktop; do
    for private in "$HOME/" "$PWD/"; do
        if LC_ALL=C grep -aqF "$private" "$bins/$bin"; then
            echo "$bin contains a local path; refusing to package it" >&2
            exit 1
        fi
    done
done
pkg=$(cargo pkgid --locked -p herdr)
version=${pkg##*#}
expected="herdr ${version##*@}-$HERDR_BUILD_CHANNEL.$HERDR_BUILD_ID"
actual=$("$bins/herdr" --version)
[ "$actual" = "$expected" ] || {
    echo "Desktop CLI build identity mismatch; expected $expected" >&2
    exit 1
}
mkdir -p "$(dirname "$out")"
work=$(mktemp -d "$(dirname "$out")/.desktop-app.XXXXXX")
trap 'rm -rf "$work"' EXIT
stage="$work/$name.app"
resources="$stage/Contents/Resources"
mkdir -p "$stage/Contents/MacOS" "$resources/ui"
# An explicit allowlist: never ship the mock transport, demos, fixtures or tools.
if find "$ui" -type l -print -quit | grep -q .; then
    echo "UI resources must not include symlinks" >&2; exit 1
fi
export COPYFILE_DISABLE=1
cp -R "$ui/index.html" "$ui/css" "$ui/js" "$ui/vendor" "$resources/ui/"
test -s "$resources/ui/vendor/mermaid/THIRD_PARTY_NOTICES"
swift "$base/packaging/icon/build-icon.swift" cloud-dog "$work" >/dev/null
test -s "$work/$name.icns"
cp "$work/$name.icns" "$resources/"
plist="$stage/Contents/Info.plist"
cp "$base/packaging/Info.plist" "$plist"
cp "$bins/herdr" "$bins/herdr-desktop" "$stage/Contents/MacOS/"
plutil -insert CFBundleIconFile -string "$name.icns" "$plist"
plutil -insert CFBundleName -string "$name" "$plist"
plutil -insert CFBundleDisplayName -string "$display" "$plist"
plutil -insert NSHumanReadableCopyright -string "Herdr 内核 ${version##*@}" "$plist"
plutil -lint "$plist"
# Intel linkers need not ad-hoc sign command line tools. Check the copy
# first, then seal the nested CLI before the bundle, never Cargo's output.
cmp "$bins/herdr" "$stage/Contents/MacOS/herdr"
codesign --force --sign - --timestamp=none "$stage/Contents/MacOS/herdr"
codesign --verify --strict "$stage/Contents/MacOS/herdr"
codesign --force --sign - --timestamp=none "$stage"
codesign --verify --deep --strict "$stage"
[ "$("$stage/Contents/MacOS/herdr" --version)" = "$expected" ]
mv "$stage" "$out"
printf '%s\n' "$out"

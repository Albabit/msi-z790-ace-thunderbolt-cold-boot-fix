#!/bin/sh
# Builds an EFI program with a normal Rust install on Windows (from Git Bash). No extra target is needed.
# Usage: sh build.sh <output folder> [go2sx|power_cycle]
set -e
cd "$(dirname "$0")"
N=${2:-go2sx}
SRC=${N}_efi.rs
[ "$N" = go2sx ] && SRC=go2sx.rs
mkdir -p "$1"
MSYS_NO_PATHCONV=1 rustc --edition 2021 --crate-name "$N" --crate-type bin -C panic=abort -C opt-level=s -C debuginfo=0 -C strip=symbols \
  -C linker=rust-lld -C linker-flavor=lld-link -C link-arg=/subsystem:efi_application -C link-arg=/entry:efi_main \
  -C link-arg=/nodefaultlib -C link-arg=/dynamicbase -C link-arg=/fixed:no -C link-arg=/debug:none -C link-arg=/brepro \
  -o "$1/$N.efi" "$SRC"

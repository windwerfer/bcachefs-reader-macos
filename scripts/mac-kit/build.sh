#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# On a Mac: packs the kit with which somebody without developer tools tries bcm on their own Mac: one optimized bcm for
# both processors, with an ad-hoc signature, check.sh, GUIDE.txt and the samples. The archive is
# /var/tmp/macbcachefs/mac-kit/bcm-mac-kit.tar.gz, with its sha256 and the guide beside it. Runs nothing of the kit but `bcm version`.
# Works with macOS's own bash 3.2.
# usage: scripts/mac-kit/build.sh SAMPLES
#        SAMPLES: the folder samples/ that `scripts/images/bundle.sh kit` made on Linux
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
[[ $# -eq 1 && "$1" != -* ]] || { echo "usage: scripts/mac-kit/build.sh SAMPLES" >&2; exit 2; }
# shellcheck source=scripts/lib.sh
. "$ROOT/scripts/lib.sh"
[[ "$(uname -s)" = Darwin ]] || die "Apple's linker, lipo and codesign are needed; run this on a Mac"
[[ -f "$1/sound/codes" ]] || die "$1 is not what scripts/images/bundle.sh kit makes"
[[ -f "$ENGINE/Cargo.toml" ]] || die "no engine in $ENGINE; run scripts/apply-patches.sh"

OUTPUT=$OUT/mac-kit
KIT=$OUTPUT/bcm-mac-kit
ARCHIVE=$KIT.tar.gz
rm -rf "${OUTPUT:?}"
mkdir -p "$KIT"

name_commit
export CARGO_TARGET_DIR=$OUT/target-macos
export MACOSX_DEPLOYMENT_TARGET=$MACOS_MIN
built=()
# Apple's SDK and clang make programs for both processors on either.
for target in x86_64-apple-darwin aarch64-apple-darwin; do
  (cd "$ROOT/crates" && cargo build --locked --release -p bcm --target "$target")
  built+=("$CARGO_TARGET_DIR/$target/release/bcm")
done
lipo -create "${built[@]}" -output "$KIT/bcm"
codesign --force -s - "$KIT/bcm"
codesign --verify --strict --all-architectures --verbose "$KIT/bcm"
lipo -info "$KIT/bcm"
lipo "$KIT/bcm" -verify_arch x86_64 arm64 || die "bcm is not for both processors"
for arch in x86_64 arm64; do
  minimum=$(vtool -arch "$arch" -show-build "$KIT/bcm" | awk '$1 == "minos" {print $2}')
  [[ "$minimum" = "$MACOS_MIN" ]] || die "bcm for $arch asks for macOS $minimum, not $MACOS_MIN"
done
# Nothing but macOS's own libraries: others are not on every Mac.
foreign=$(otool -arch all -L "$KIT/bcm" | awk '/^\t/ && $1 !~ "^/(usr/lib|System/Library)/"')
[[ -z "$foreign" ]] || die "bcm needs libraries that a Mac does not have: $foreign"
[[ "$("$KIT/bcm" version)" = *"${BCM_COMMIT:-unknown}"* ]] || die "$KIT/bcm is not of commit ${BCM_COMMIT:-unknown}"

cp "$ROOT/scripts/mac-kit/check.sh" "$ROOT/scripts/mac-kit/GUIDE.txt" "$ROOT/LICENSE" "$KIT"
cp -R "$1" "$KIT/samples"
chmod 755 "$KIT/bcm" "$KIT/check.sh"
cp "$KIT/GUIDE.txt" "$OUTPUT"
# Without the ._ files in which macOS's tar would keep extended attributes
COPYFILE_DISABLE=1 tar -czf "$ARCHIVE" -C "$OUTPUT" bcm-mac-kit
(cd "$OUTPUT" && shasum -a 256 "${ARCHIVE##*/}" > "${ARCHIVE##*/}.sha256" && cat "${ARCHIVE##*/}.sha256")
echo "mac-kit: ok: $("$KIT/bcm" version), $(du -h "$ARCHIVE" | cut -f 1) in $ARCHIVE"

#!/bin/sh
set -eu
export LC_ALL=C
umask 077

die() { printf '%s\n' "$*" >&2; exit 1; }
[ "$#" = 1 ] || die "usage: sh .github/ci/build-linux.sh ABS_OUTPUT_DIRECTORY"
case $1 in /*) ;; *) die "output directory must be absolute";; esac
[ "$(id -u)" -ne 0 ] || die "build as an unprivileged user"
out=$1
mkdir -p "$out"
entries=$(find "$out/" -mindepth 1 -maxdepth 1 -printf x -quit)
[ -z "$entries" ] || die "output directory must be empty"
. /etc/os-release
arch=$(uname -m)
case $arch in
    x86_64) machine='Advanced Micro Devices X86-64' cpu='-C target-cpu=x86-64' ;;
    aarch64) machine='AArch64' cpu='' ;;
    *) die "unsupported builder architecture: $arch" ;;
esac
[ "$ID:$VERSION_ID" = "ubuntu:22.04" ] || die "requires the pinned Ubuntu 22.04 builder"

# A static musl executable: Rust's target brings its own C library and start files,
# and the builder's cc only links them.
target=$arch-unknown-linux-musl
name=milo-$target
src=$(pwd -P)
cargo=$(rustup which --toolchain 1.91.0 cargo)
tools=$(dirname "$cargo")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/home" "$tmp/cargo"
cat > "$tmp/remap" <<'SH'
#!/bin/sh
exec "$@" --remap-path-prefix="$MILO_SOURCE=/src/milo" --remap-path-prefix="$CARGO_HOME=/cargo" --remap-path-prefix="$CARGO_TARGET_DIR=/target"
SH
chmod 700 "$tmp/remap"
env -i HOME="$tmp/home" PATH="$tools:/usr/bin:/bin" LC_ALL=C SOURCE_DATE_EPOCH=0 \
    CARGO_HOME="$tmp/cargo" CARGO_TARGET_DIR="$tmp/target" MILO_SOURCE="$src" \
    MILO_DISTRIBUTION_COUNTS="${MILO_DISTRIBUTION_COUNTS-}" \
    RUSTC_WRAPPER="$tmp/remap" RUSTFLAGS="$cpu" \
    "$cargo" build --release --locked --target "$target" --bin milo

bin=$tmp/target/$target/release/milo
readelf -hW "$bin" > "$tmp/header"
grep -Eq 'Class: +ELF64$' "$tmp/header" &&
    grep -Eq "Machine: +$machine\$" "$tmp/header" || die "not a 64-bit $arch ELF"
readelf -lW "$bin" > "$tmp/program"
if grep -Eq 'INTERP|Requesting program interpreter' "$tmp/program"; then die "asks for a dynamic loader"; fi
readelf -dW "$bin" > "$tmp/dynamic"
if grep -Eq '\((NEEDED|RPATH|RUNPATH)\)' "$tmp/dynamic"; then die "links a shared library"; fi
if grep -aFq -e "$src/" -e "$tmp/" -e "$tools/" "$bin"; then die "build path in executable"; fi
install -m 755 "$bin" "$out/$name"
(cd "$out" && sha256sum "$name" > SHA256SUMS)

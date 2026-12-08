#!/bin/sh
# Exercise the two-file release, without a Git checkout or network at install time.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P)
umask 077
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
trap 'exit 1' HUP INT TERM
export HOME="$lab/home"
unset MILO_BIN_DIR CDPATH
case $(uname -m) in
    x86_64) arch=x86_64 other=aarch64 ;;
    aarch64) arch=aarch64 other=x86_64 ;;
    *) echo "Run this on x86-64 or ARM64 Linux." >&2; exit 1 ;;
esac
asset=milo-$arch-unknown-linux-musl
destination="$HOME/.local/bin"
binary=$destination/milo
receipt=$destination/.milo-install-receipt
mkdir -p "$lab/first" "$lab/second" "$lab/caller" "$HOME/.config/milo"
cd "$lab/caller"

refuses() {
    message=$1
    shift
    if output=$("$@" 2>&1); then echo "Expected refusal: $message" >&2; exit 1; fi
    printf '%s\n' "$output" | grep -Fq -- "$message" || { echo "$output" >&2; exit 1; }
}

# Stand-in builds. The first release stages this architecture alone, as a local
# candidate does; the second pins both, as the two CI jobs do.
for release in first second; do
    (cd "$lab/$release" && printf '%s\n' "$release" > "$asset" && sha256sum "$asset" > SHA256SUMS)
done
elsewhere=$(printf 'other\n' | sha256sum)
elsewhere=${elsewhere%% *}
own=$(cd "$lab/second" && sha256sum "$asset")
own=${own%% *}
stage=$root/.github/ci/stage-linux.sh
pins() { if [ "$arch" = x86_64 ]; then echo "$1 $2"; else echo "$2 $1"; fi; }
# shellcheck disable=SC2046
refuses "differs from the pinned $arch build" sh "$stage" "$lab/second" $(pins "$elsewhere" "$elsewhere")
# shellcheck disable=SC2046
refuses 'Not a SHA-256: nope' sh "$stage" "$lab/second" $(pins "$own" nope)
cp "$lab/second/SHA256SUMS" "$lab/build-sums"
printf 'tampered\n' >> "$lab/second/SHA256SUMS"
refuses 'Build checksum does not match' sh "$stage" "$lab/second"
cp "$lab/build-sums" "$lab/second/SHA256SUMS"
touch "$lab/second/milo-$other-unknown-linux-musl"
refuses 'Expected exactly one Linux build' sh "$stage" "$lab/second"
rm "$lab/second/milo-$other-unknown-linux-musl"
[ ! -e "$lab/second/install-linux.sh" ]
sh "$stage" "$lab/first"
# shellcheck disable=SC2046
sh "$stage" "$lab/second" $(pins "$own" "$elsewhere")
(cd "$lab/first" && sha256sum -c SHA256SUMS && [ "$(wc -l < SHA256SUMS)" = 2 ])
grep -Fqx "$elsewhere  milo-$other-unknown-linux-musl" "$lab/second/SHA256SUMS"
(cd "$lab/second" && grep -v "milo-$other" SHA256SUMS | sha256sum -c - && [ "$(wc -l < SHA256SUMS)" = 3 ])

first=$lab/first/install-linux.sh
second=$lab/second/install-linux.sh
mkdir "$lab/tools"
for tool in uname mkdir sha256sum mktemp rm cp chmod mv; do
    ln -s "$(command -v "$tool")" "$lab/tools/$tool"
done
isolated() {
    env -i HOME="$HOME" PATH="$lab/tools" LC_ALL=C MILO_TELEMETRY=0 /bin/sh "$@"
}
installed_hashes() {
    sha256sum "$binary" "$receipt"
}

isolated "$first"
cmp "$binary" "$lab/first/$asset"
[ "$(stat -c %a "$binary")" = 755 ]
[ "$(stat -c %a "$receipt")" = 600 ]
printf 'kept\n' > "$HOME/.config/milo/fixture"
printf 'neighbor\n' > "$destination/neighbor"
before=$(installed_hashes)
refuses 'Install or restore cmp (from diffutils) on PATH, then retry.' isolated "$second"
[ "$(installed_hashes)" = "$before" ]
refuses 'Install or restore cmp (from diffutils) on PATH, then retry.' isolated "$first"
[ "$(installed_hashes)" = "$before" ]
refuses 'Install or restore cmp (from diffutils) on PATH, then retry.' isolated "$first" --uninstall
[ "$(installed_hashes)" = "$before" ]

mv "$receipt" "$lab/missing-receipt"
before=$(sha256sum "$binary")
refuses 'no matching installer receipt' isolated "$second"
refuses 'no matching installer receipt' isolated "$first" --uninstall
[ "$(sha256sum "$binary")" = "$before" ]
[ ! -e "$receipt" ]
mv "$lab/missing-receipt" "$receipt"
[ -z "$(find "$destination" -name '.milo.*' -print)" ]

ln -s "$(command -v cmp)" "$lab/tools/cmp"
isolated "$second"
cmp "$binary" "$lab/second/$asset"
before=$(installed_hashes)
isolated "$second"
[ "$(installed_hashes)" = "$before" ]
cp "$receipt" "$lab/good-receipt"
printf 'damaged\n' > "$lab/first/$asset"
refuses 'SHA-256 mismatch' sh "$first"
rm "$lab/first/$asset"
refuses 'beside this installer' sh "$first"
cmp "$binary" "$lab/second/$asset"
cmp "$lab/good-receipt" "$receipt"
[ -z "$(find "$destination" -name '.milo.*' -print)" ]

printf 'unmanaged\n' > "$binary"
before=$(installed_hashes)
refuses 'no matching installer receipt' isolated "$second"
refuses 'no matching installer receipt' isolated "$second" --uninstall
[ "$(installed_hashes)" = "$before" ]
rm "$binary"
ln -s "$destination/neighbor" "$binary"
refuses 'not a regular file' sh "$second"
refuses 'not a regular file' sh "$second" --uninstall
rm "$binary"
cp "$lab/second/$asset" "$binary"
mv "$receipt" "$lab/real-receipt"
ln -s "$lab/real-receipt" "$receipt"
refuses 'not a regular file' sh "$second"
refuses 'not a regular file' sh "$second" --uninstall
rm "$receipt"
mv "$lab/real-receipt" "$receipt"
isolated "$second" --uninstall
[ ! -e "$binary" ]
[ ! -e "$receipt" ]
[ "$(cat "$HOME/.config/milo/fixture")" = kept ]
[ "$(cat "$destination/neighbor")" = neighbor ]
rm "$lab/tools/cmp"
isolated "$second" --uninstall

# Releases up to v0.2.1 installed a glibc build with the same receipt, so the
# static build replaces it in place.
printf 'glibc build\n' > "$binary"
chmod 755 "$binary"
old=$(sha256sum < "$binary")
printf '%s\n%s\n' "${old%% *}" "$(CDPATH= cd -P -- "$destination" && pwd -P)/milo" > "$receipt"
chmod 600 "$receipt"
ln -s "$(command -v cmp)" "$lab/tools/cmp"
isolated "$second"
cmp "$binary" "$lab/second/$asset"
isolated "$second" --uninstall
rm "$lab/tools/cmp"
[ ! -e "$binary" ]

# Only these command-scoped probes see the stand-ins. No user PATH or files change.
mkdir "$lab/probes"
printf '#!/bin/sh\ncase "$1" in -s) echo "$OS";; -m) echo "$ARCH";; esac\n' > "$lab/probes/uname"
chmod +x "$lab/probes/uname"
probe() {
    release=$1 os=$2 machine=$3
    shift 3
    env PATH="$lab/probes:/usr/bin:/bin" OS="$os" ARCH="$machine" sh "$lab/$release/install-linux.sh" "$@"
}
case $arch in x86_64) alias=amd64 other_alias=arm64 ;; aarch64) alias=arm64 other_alias=amd64 ;; esac
refuses 'This installer is for Linux.' probe second Darwin arm64
refuses 'x86-64 and ARM64 (aarch64), not i686' probe second Linux i686
refuses 'x86-64 and ARM64 (aarch64), not armv7l' probe second Linux armv7l
refuses "This release has no Milo build for $other Linux." probe first Linux "$other"
refuses "This release has no Milo build for $other_alias Linux." probe first Linux "$other_alias"
# The other architecture's pin chooses the other file, which this lab does not have.
refuses "Place milo-$other-unknown-linux-musl beside this installer first." probe second Linux "$other"
refuses "Place milo-$other-unknown-linux-musl beside this installer first." probe second Linux "$other_alias"
[ ! -e "$binary" ]
[ ! -e "$receipt" ]
probe second Linux "$alias"
cmp "$binary" "$lab/second/$asset"
probe second Linux "$alias" --uninstall
[ ! -e "$binary" ]
[ ! -e "$receipt" ]
echo 'Linux install, upgrade, architecture choice, refusal and receipt-only removal passed.'

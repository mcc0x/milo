#!/bin/sh
# Stage the offline installer only after verifying the build's recorded checksum.
# The installer pins both architectures. A build directory holds one of them; the
# other comes from the matching job's build, or stays empty for a one-architecture
# candidate, whose installer then refuses the other architecture.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd -P)
fail() { printf '%s\n' "$*" >&2; exit 1; }
[ "$#" = 1 ] || [ "$#" = 3 ] || fail 'Usage: sh stage-linux.sh BUILD_DIRECTORY [X86_64_SHA256 AARCH64_SHA256]'
cd -- "$1"
x86_64=${2-}
aarch64=${3-}
built=
for arch in x86_64 aarch64; do
    [ ! -e "milo-$arch-unknown-linux-musl" ] || built="$built $arch"
done
case $built in
    ' x86_64' | ' aarch64') arch=${built# } ;;
    *) fail 'Expected exactly one Linux build.' ;;
esac
asset=milo-$arch-unknown-linux-musl
sum=$(sha256sum "$asset")
# Accept only the build's exact one-entry manifest, not other paths from a file.
printf '%s\n' "$sum" | cmp -s - SHA256SUMS || fail 'Build checksum does not match.'
digest=${sum%% *}
case $arch in
    x86_64) pin=$x86_64 x86_64=$digest ;;
    aarch64) pin=$aarch64 aarch64=$digest ;;
esac
[ -z "$pin" ] || [ "$pin" = "$digest" ] || fail "This $arch build differs from the pinned $arch build."
for pin in "$x86_64" "$aarch64"; do
    [ -z "$pin" ] || printf '%s\n' "$pin" | grep -Eqx '[0-9a-f]{64}' || fail "Not a SHA-256: $pin"
done
sed -e "s/^x86_64=@SHA256_X86_64@$/x86_64=$x86_64/" -e "s/^aarch64=@SHA256_AARCH64@$/aarch64=$aarch64/" \
    "$root/linux/install.sh.in" > install-linux.sh
[ "$(grep -Ec '^(x86_64|aarch64)=[0-9a-f]*$' install-linux.sh)" = 2 ] || fail 'The installer template has no pins.'
sh -n install-linux.sh
{
    [ -z "$x86_64" ] || printf '%s  %s\n' "$x86_64" milo-x86_64-unknown-linux-musl
    [ -z "$aarch64" ] || printf '%s  %s\n' "$aarch64" milo-aarch64-unknown-linux-musl
    sha256sum install-linux.sh
} > SHA256SUMS.new
mv SHA256SUMS.new SHA256SUMS

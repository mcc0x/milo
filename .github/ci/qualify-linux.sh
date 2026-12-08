#!/bin/sh
# Build the static Linux executable for this machine's architecture in pinned
# containers, stage the offline installer and exercise both where nothing else
# could have supplied a library.
#
#   qualify-linux.sh OUT                      build twice, compare, stage this architecture only
#   qualify-linux.sh --build-only OUT         build once; the first half of a two-job candidate
#   qualify-linux.sh OUT X86_64 AARCH64       build once more, require this architecture's pin,
#                                             and stage an installer that pins both
set -eu
umask 077

usage() {
    echo "usage (non-root, Linux x86-64 or ARM64, Docker): sh .github/ci/qualify-linux.sh [--build-only] ABS_OUTPUT_DIRECTORY [X86_64_SHA256 AARCH64_SHA256]" >&2
    exit 1
}
build_only=
if [ "${1-}" = --build-only ]; then build_only=1; shift; fi
[ "$(id -u)" -ne 0 ] || usage
case $#:$build_only in 1:*) ;; 3:) ;; *) usage ;; esac
case $1 in /*) ;; *) echo "output directory must be absolute" >&2; exit 1;; esac
out=$1
shift
mkdir -p "$out"
entries=$(find "$out/" -mindepth 1 -maxdepth 1 -printf x -quit)
[ -z "$entries" ] || { echo "output directory must be empty" >&2; exit 1; }
arch=$(uname -m)
case $arch in
    x86_64) platform=linux/amd64 ;;
    aarch64) platform=linux/arm64 ;;
    *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac
target=$arch-unknown-linux-musl
name=milo-$target
if [ -n "$build_only" ]; then
    trees=first
elif [ "$#" = 2 ]; then
    # Different paths from the first job's build, so the pin also checks reproducibility.
    trees=second-build
else
    trees='first second-build'
fi
w=$(mktemp -d)
trap 'rm -rf "$w"' EXIT
# Multi-architecture indexes: the platform below selects this machine's image.
builder=buildpack-deps@sha256:b7ada1fce26ea89df6080ac1903bdd2ca434fd46e72a19f48ea42f3c4f7f7dad
jammy=ubuntu@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb
bionic=ubuntu@sha256:152dc042452c496007f07ca9127571cb9c29697f42acbfad72324b2bb2e43c98
alpine=alpine@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab
run() {
    docker run --rm --hostname milo-test --platform "$platform" --user "$(id -u):$(id -g)" --cap-drop ALL \
        --security-opt no-new-privileges --read-only --tmpfs /tmp:exec "$@"
}
mkdir -p "$w/tools/bin" "$w/tools/rustup"
cp "$(command -v rustup)" "$w/tools/bin/rustup"
env -i HOME="$w/tools" CARGO_HOME="$w/tools" RUSTUP_HOME="$w/tools/rustup" PATH=/usr/bin:/bin \
    "$w/tools/bin/rustup" toolchain install 1.91.0 --profile minimal --target "$target" --no-self-update
git archive --format=tar HEAD > "$w/source.tar"
for tree in $trees; do
    mkdir -p "$w/$tree/src" "$w/$tree/tmp" "$w/$tree/out"
    tar -xf "$w/source.tar" -C "$w/$tree/src"
    run -v "$w/tools:/tooling:ro" -v "$w/$tree/src:/$tree/src:ro" \
        -v "$w/$tree/tmp:/$tree/tmp" -v "$w/$tree/out:/$tree/out" -w "/$tree/src" \
        -e PATH=/tooling/bin:/usr/bin:/bin -e RUSTUP_HOME=/tooling/rustup -e HOME=/tmp \
        -e MILO_DISTRIBUTION_COUNTS="${MILO_DISTRIBUTION_COUNTS-}" \
        -e TMPDIR="/$tree/tmp" "$builder" sh .github/ci/build-linux.sh "/$tree/out"
    built=$w/$tree
done
[ "$trees" != 'first second-build' ] || cmp "$w/first/out/$name" "$w/second-build/out/$name"
if [ -n "$build_only" ]; then
    cp "$built/out/$name" "$built/out/SHA256SUMS" "$out/"
    cat "$out/SHA256SUMS"
    exit 0
fi
sh "$built/src/.github/ci/stage-linux.sh" "$built/out" "$@"
# The C library must not matter: old glibc (Ubuntu 18.04, 2.27), Jammy's 2.35 and musl (Alpine).
for runtime in "$bionic" "$jammy" "$alpine"; do
    run --network none -v "$built/out:/candidate:ro" -w /candidate "$runtime" \
        env -i HOME=/tmp/home PATH=/usr/bin:/bin LC_ALL=C MILO_TELEMETRY=0 ASSET="$name" sh -ec '
            mkdir -m 700 "$HOME"
            for tool in cc gcc rustc cargo rex; do
                if command -v "$tool"; then exit 1; fi
            done
            grep -E "  ($ASSET|install-linux\.sh)\$" SHA256SUMS | sha256sum -c -
            sh install-linux.sh
            cmp "$ASSET" "$HOME/.local/bin/milo"
            "$HOME/.local/bin/milo" --version
            "$HOME/.local/bin/milo" doctor >/dev/null
            sh install-linux.sh --uninstall
        '
done
cp "$built/out/$name" "$built/out/install-linux.sh" "$built/out/SHA256SUMS" "$out/"
cat "$out/SHA256SUMS"

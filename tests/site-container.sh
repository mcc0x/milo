#!/bin/sh
# Exercise the shipped website image over loopback: the pages nginx serves, its
# redirects and its 404, as an unprivileged user and with a clean stop.
set -eu
image=${1:?supply a locally built website image}
cid=$(docker run -d --read-only --tmpfs /tmp -p 127.0.0.1::8080 "$image")
trap 'docker rm -f "$cid" >/dev/null' EXIT
base=http://$(docker port "$cid" 8080/tcp | head -n 1)
i=0
until curl -fsS -o /dev/null "$base/healthz" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -ge 50 ]; then echo 'Website never answered /healthz' >&2; exit 1; fi
  sleep 0.1
done
expect() {
  got=$(curl -sS -o /dev/null -w '%{http_code} %{redirect_url}' "$base$1")
  if [ "$got" != "$2" ]; then echo "$1: expected '$2', got '$got'" >&2; exit 1; fi
}
expect / '200 '
expect /install/ '200 '
expect /install.sh '200 '
expect /llms-full.txt '200 '
# A redirect names a path only, so curl resolves it against the address it asked.
expect /install "308 $base/install/"
expect /install.sh/ "308 $base/install.sh"
expect //example.com "308 $base/"
expect /no-such-page/ '404 '
expect /_next/static/no-such-file.js '404 '
curl -sS "$base/no-such-page/" | grep -q '<html' || { echo '404 is not the site page' >&2; exit 1; }
uid=$(docker exec "$cid" id -u)
if [ "$uid" = 0 ]; then echo 'nginx runs as root' >&2; exit 1; fi
docker stop -t 10 "$cid" >/dev/null
test "$(docker inspect -f '{{.State.ExitCode}}' "$cid")" = 0

#!/bin/sh
set -eu

image=${1:?usage: smoke.sh IMAGE VERSION}
version=${2:?usage: smoke.sh IMAGE VERSION}
cli=${CONTAINER_CLI:-docker}
name=pcc-smoke-$$

fail() { echo "smoke: FAIL: $*" >&2; exit 1; }
ok() { echo "smoke: ok: $*"; }

$cli run -d --name "$name" --read-only --tmpfs /tmp --cap-drop=ALL \
  --security-opt=no-new-privileges "$image" >/dev/null
trap '$cli logs "$name" 2>&1 | tail -20; $cli rm -f "$name" >/dev/null' EXIT

uid=$($cli exec "$name" id -u)
[ "$uid" != 0 ] || fail "runs as root"
ok "runs as uid $uid"

i=0
until $cli exec "$name" th3-pcc health; do
  i=$((i + 1))
  [ "$i" -lt 30 ] || fail "health did not pass in 30 s"
  sleep 1
done
ok "health"

got=$($cli exec "$name" th3-pcc --version)
[ "$got" = "th3-pcc $version" ] || fail "version: got '$got', want 'th3-pcc $version'"
ok "$got"

magic=$(printf 'ตัวอย่าง DRAFT hello\n' | $cli exec -i "$name" sh -c \
  'cat > /tmp/t.txt && cupsfilter -m application/vnd.cups-raster /tmp/t.txt 2>/dev/null' | head -c 4)
case $magic in
  RaS2 | RaS3 | 2SaR | 3SaR) ok "cupsfilter made CUPS raster ($magic)" ;;
  *) fail "cupsfilter output starts with '$magic'" ;;
esac

langs=$($cli exec "$name" tesseract --list-langs 2>&1)
for l in eng tha; do
  echo "$langs" | grep -qx "$l" || fail "tesseract has no '$l'"
done
ok "tesseract has eng and tha"

#!/usr/bin/env bash
# Publish a Cantrip release to the website (cantrip.just-be.dev): build Cantrip.app, zip it, and
# upload it through the site in parts (/api/releases/<version>/upload, an R2 multipart upload),
# since a zip may be bigger than the 100 MB Cloudflare allows a request. The site checks the
# assembled zip's SHA-256 before it offers it at /download and through /install.sh.
#
# You don't run this by hand: .github/workflows/release.yml runs it on GitHub Actions for every
# push to main that touches the app, and the site trusts that workflow's GitHub OIDC token.
#
#   scripts/release.sh            → build and publish
#   scripts/release.sh --no-build → publish build/Cantrip.app as it is
#
# The token: in GitHub Actions (with `id-token: write`), the run's OIDC token for the site; else
# CANTRIP_RELEASE_TOKEN, which only an `alchemy dev` site accepts (its RELEASE_TOKEN, in
# .alchemy/state). CANTRIP_SITE picks the site, e.g. http://localhost:1337 for `alchemy dev`.
#
# The version is Info.plist's CFBundleShortVersionString plus the commit, e.g. 0.1.0-0da9964, so
# every commit can be released; bump Info.plist for a release worth naming. Publishing a version
# that's already there changes nothing and succeeds.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
site="${CANTRIP_SITE:-https://cantrip.just-be.dev}"
site="${site%/}"
app="$root/build/Cantrip.app"
plist="$root/app/Info.plist"

# GitHub's OIDC tokens are short-lived, so in Actions each request asks for a fresh one.
token() {
  if [[ -n "${CANTRIP_RELEASE_TOKEN:-}" ]]; then
    printf '%s' "$CANTRIP_RELEASE_TOKEN"
  elif [[ -n "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]]; then
    curl -fsS -H "authorization: bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" \
      "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$site" | sed -E 's/.*"value":"([^"]+)".*/\1/'
  fi
}
[[ -n "$(token)" ]] || {
  echo "✗ no token: releases publish from GitHub Actions (.github/workflows/release.yml)," >&2
  echo "  or set CANTRIP_RELEASE_TOKEN for an alchemy dev site" >&2
  exit 1
}

if [[ -n "$(git -C "$root" status --porcelain)" && -z "${CANTRIP_ALLOW_DIRTY:-}" ]]; then
  echo "✗ the working tree has changes; commit them first (or set CANTRIP_ALLOW_DIRTY=1)" >&2
  exit 1
fi

commit="$(git -C "$root" rev-parse --short HEAD)"
base_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")"
min_macos="$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$plist")"
version="$base_version-$commit"

if [[ "${1:-}" != "--no-build" ]]; then
  "$root/scripts/bundle.sh"
fi
[[ -d "$app" ]] || { echo "✗ no $app; run scripts/bundle.sh" >&2; exit 1; }

arch="$(lipo -archs "$app/Contents/MacOS/Cantrip")"
[[ "$arch" == *" "* ]] && arch="universal"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
zip="$tmp/Cantrip-$version.zip"

echo "→ zipping Cantrip $version ($arch)"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
sha256="$(shasum -a 256 "$zip" | cut -d' ' -f1)"
echo "  $(du -h "$zip" | cut -f1) · sha256 $sha256"

# Uploads go in parts, so Cloudflare's 100 MB body limit doesn't bound the zip; this is only a
# sanity check that the bundle hasn't run away. Keep the runtime pruned (scripts/prune-runtime.sh).
limit=$((500 * 1000 * 1000))
size="$(stat -f %z "$zip")"
if ((size > limit)); then
  echo "✗ the zip is $((size / 1000000)) MB, over $((limit / 1000000)) MB; slim the bundle" >&2
  exit 1
fi

endpoint="$site/api/releases/$version/upload"
# api METHOD URL [curl args…]: the status, with the body in $tmp/response.
api() {
  local method="$1" url="$2"
  shift 2
  curl -sS -o "$tmp/response" -w '%{http_code}' -X "$method" "$url" \
    -H "authorization: Bearer $(token)" "$@"
}
field() { jq -r ".$1 // empty" "$tmp/response"; }

echo "→ publishing to $site"
# The site deploys on the same push that starts this workflow; give it time to serve the
# upload route (a 404 until it does) rather than fail the release.
for attempt in $(seq 1 40); do
  status="$(api POST "$endpoint")"
  [[ "$status" == 404 && "$attempt" -lt 40 ]] || break
  echo "  the site has no upload route yet; waiting for its deploy"
  sleep 15
done
case "$status" in
  201) ;;
  409) cat "$tmp/response"; echo; echo "✓ Cantrip $version was already published"; exit 0 ;;
  *) cat "$tmp/response" >&2; echo >&2; echo "✗ starting the upload failed ($status)" >&2; exit 1 ;;
esac
upload_id="$(field uploadId)"
query="uploadId=$(printf '%s' "$upload_id" | jq -sRr @uri)"

# On any failure from here, drop the parts; latest.json is only written by a complete.
completed=""
abort() {
  if [[ -z "$completed" ]]; then
    echo "→ aborting the upload" >&2
    api DELETE "$endpoint?$query" >/dev/null || true
  fi
  rm -rf "$tmp"
}
trap abort EXIT

# 50 MiB parts: each request well under the limit, all but the last the same size (R2's rule).
mkdir "$tmp/parts"
split -b 50m "$zip" "$tmp/parts/part-"
parts=""
n=0
for file in "$tmp/parts"/part-*; do
  n=$((n + 1))
  for attempt in 1 2 3; do
    status="$(api PUT "$endpoint?$query&part=$n" -H "content-type: application/octet-stream" \
      --data-binary "@$file")"
    [[ "$status" == 200 ]] && break
    echo "  part $n failed ($status), retrying" >&2
    sleep 5
  done
  [[ "$status" == 200 ]] || { cat "$tmp/response" >&2; echo >&2; echo "✗ uploading part $n failed" >&2; exit 1; }
  echo "  part $n: $(($(stat -f %z "$file") / 1000000)) MB"
  parts="$parts${parts:+,}{\"partNumber\":$n,\"etag\":\"$(field etag)\"}"
done

status="$(api POST "$endpoint?$query" -H "content-type: application/json" --data-binary @- <<JSON
{"parts":[$parts],"sha256":"$sha256","size":$size,"arch":"$arch","minimumSystemVersion":"$min_macos","commit":"$(git -C "$root" rev-parse HEAD)"}
JSON
)"
cat "$tmp/response"
echo
case "$status" in
  201) completed=1; echo "✓ Cantrip $version is live: $site/download" ;;
  409) completed=1; echo "✓ Cantrip $version was already published" ;;
  *) echo "✗ publishing failed ($status)" >&2; exit 1 ;;
esac

#!/usr/bin/env bash
# Prune a staged runtime (its `bun install --production` node_modules) down to what Cantrip runs.
# bundle.sh calls it on Cantrip.app's copy; the releases are uploaded in one request, which has
# to stay under the site's body limit, and node_modules is most of the app.
#
#   scripts/prune-runtime.sh <runtime dir>
#
# The host runs from source with bun, so nothing here is bundled: packages stay where bun
# resolves them, and spells keep sharing the host's `effect` through the grimoire's links
# (Registry.ts). Only files nothing imports at run time go:
#   - TypeScript compilers (typescript, @typescript/*): just-bash and run list them, but neither
#     loads one at run time.
#   - source maps, docs, tests, changelogs.
#   - `src/` of packages whose exports point at `dist/` (effect, @effect/*, @tardie/ai-*, zod).
#     Not tardie's: it runs from its .ts sources.
#   - type declarations, except the ones a grimoire's editor reads through the host's links
#     (effect, @effect/*, bun-types, @types/*); the cantrip SDK is its own .ts sources.
#   - sql.js builds other than the default wasm one (debug, asm.js, worker, zips).
#   - just-bash's CLI (dist/bin) and CPython (vendor/cpython-emscripten): tardie only imports
#     `just-bash/browser`, for virtual workspaces; Cantrip's agent works in a local one.
# bundle.sh then smoke-tests the result (scripts/smoke-bundle.sh), so a prune that breaks an
# import fails the build rather than a release.
set -euo pipefail

runtime="${1:?usage: prune-runtime.sh <runtime dir>}"
modules="$runtime/node_modules"
[[ -d "$modules" ]] || { echo "✗ no $modules" >&2; exit 1; }

before="$(du -sk "$modules" | cut -f1)"

# Whole packages, wherever bun put them.
find "$modules" -depth -type d \( -path '*/node_modules/typescript' -o -path '*/node_modules/@typescript' \) \
  -exec rm -rf {} +

# Files nothing loads.
find "$modules" -type f \( -name '*.map' -o -iname 'CHANGELOG*' -o -iname 'HISTORY.md' \
  -o -iname 'README*' -o -iname 'CONTRIBUTING*' -o -name '*.mdx' -o -name '.npmignore' \
  -o -name '*.tsbuildinfo' \) -delete
# Only a package's own top-level test and docs folders: one deeper may be a module.
for pkg in "$modules"/*/ "$modules"/@*/*/; do
  for dir in test tests __tests__ docs example examples benchmark benchmarks; do
    rm -rf "${pkg}$dir"
  done
done

# Sources shipped beside a dist/ build that the exports point at (zod's are its
# `@zod/source` condition, which nothing here sets).
for pkg in "$modules"/effect "$modules"/@effect/* "$modules"/@tardie/ai*; do
  if [[ -d "$pkg/src" && -d "$pkg/dist" ]]; then rm -rf "$pkg/src"; fi
done
rm -rf "$modules/zod/src"

# Declarations nobody's editor reads.
find "$modules" -type f \( -name '*.d.ts' -o -name '*.d.mts' -o -name '*.d.cts' \) \
  ! -path "$modules/effect/*" ! -path "$modules/@effect/*" \
  ! -path "$modules/bun-types/*" ! -path "$modules/@types/*" -delete

# sql.js: keep dist/sql-wasm.js (its main) and dist/sql-wasm.wasm, plus the browser pair.
if [[ -d "$modules/sql.js/dist" ]]; then
  find "$modules/sql.js/dist" -type f ! -name 'sql-wasm.js' ! -name 'sql-wasm.wasm' \
    ! -name 'sql-wasm-browser.js' ! -name 'sql-wasm-browser.wasm' -delete
fi

# just-bash: the library, not its CLI or the Python it runs for `python3` in virtual shells.
rm -rf "$modules/just-bash/dist/bin" "$modules/just-bash/vendor/cpython-emscripten"

find "$modules" -depth -type d -empty -delete

after="$(du -sk "$modules" | cut -f1)"
echo "  node_modules: $((before / 1024)) MB → $((after / 1024)) MB"

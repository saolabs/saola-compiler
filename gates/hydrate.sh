#!/usr/bin/env bash
# Cổng hydrate: HTML SSR (MiniJinja, `fixtures/ssr/*.expected.html`) phải được client thật CLAIM — không nhân đôi DOM, không đổi chữ.
# JS của fixture do compiler Rust biên dịch; client chạy từ mã nguồn `../client` trong jsdom (vitest). Cần `client/node_modules`.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
CLIENT="$HERE/../../client"
[ -d "$CLIENT/node_modules" ] || { echo "⏭ hydrate: bỏ qua (chưa cài client/node_modules)"; exit 0; }
rm -rf "$HERE/hydrate/.tmp"; mkdir -p "$HERE/hydrate/.tmp"
for f in "$HERE"/fixtures/ssr/*.sao; do
  "$BIN" view-file "$f" > "$HERE/hydrate/.tmp/$(basename "${f%.sao}").js" 2>/dev/null || { echo "❌ hydrate: $(basename "$f") không biên dịch được ra JS"; exit 1; }
done
# HTML do saola-kit render (cần cargo + saola-kit; thiếu thì bỏ phần này, không đỏ)
KIT="$HERE/../../saola-kit"
if [ -d "$KIT" ] && command -v cargo >/dev/null; then
  rm -rf "$HERE/hydrate/.tmp/kit"; mkdir -p "$HERE/hydrate/.tmp/kit/js"
  for f in layout badge landing; do
    "$BIN" view-ssr "$KIT/tests/ssr/$f.sao" | cmp -s - "$KIT/tests/ssr/$f.html" || { echo "❌ hydrate: saola-kit/tests/ssr/$f.html cũ so với compiler (sinh lại bằng rust-saoc view-ssr)"; exit 1; }
    "$BIN" view-file "$KIT/tests/ssr/$f.sao" > "$HERE/hydrate/.tmp/kit/js/$f.js" 2>/dev/null || { echo "❌ hydrate: kit $f không biên dịch ra JS"; exit 1; }
  done
  kout="$(cd "$KIT" && SSR_DUMP="$HERE/hydrate/.tmp/kit" cargo test --offline --features view --test ssr_page 2>&1)" || { echo "❌ hydrate: test saola-kit ssr_page đỏ"; echo "$kout" | tail -20; exit 1; }
  export KIT_DIR="$HERE/hydrate/.tmp/kit/" KIT_JS="$HERE/hydrate/.tmp/kit/js/"
fi
out="$(cd "$CLIENT" && SSR_DIR="$HERE/fixtures/ssr/" SSR_TMP="$HERE/hydrate/.tmp/" VITE_CONFIG_NATIVE_IGNORE_WARNING=true npx vitest run --config "$HERE/hydrate/vitest.config.ts" 2>&1)"; rc=$?
if [ "$rc" != 0 ]; then echo "❌ hydrate: client không claim được HTML SSR"; echo "$out" | tail -40; exit 1; fi
echo "✅ hydrate: $(echo "$out" | grep -Eo 'Tests +[0-9]+ passed' | head -1) — HTML SSR Jinja được client thật claim, không nhân đôi DOM"

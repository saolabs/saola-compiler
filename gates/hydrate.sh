#!/usr/bin/env bash
# Cổng hydrate: HTML SSR (MiniJinja, `fixtures/ssr/*.expected.html`) phải được client thật CLAIM — không nhân đôi DOM, không đổi chữ.
# JS của fixture do compiler Rust biên dịch; client chạy từ mã nguồn `../client` trong jsdom (vitest). Cần `client/node_modules`.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="$HERE/../target/debug/rust-saoc"
CLIENT="$HERE/../../client"
[ -d "$CLIENT/node_modules" ] || { echo "⏭ hydrate: bỏ qua (chưa cài client/node_modules)"; exit 0; }
rm -rf "$HERE/hydrate/.tmp"; mkdir -p "$HERE/hydrate/.tmp"
for f in "$HERE"/fixtures/ssr/*.sao; do
  "$BIN" view-file "$f" > "$HERE/hydrate/.tmp/$(basename "${f%.sao}").js" 2>/dev/null || { echo "❌ hydrate: $(basename "$f") không biên dịch được ra JS"; exit 1; }
done
out="$(cd "$CLIENT" && SSR_DIR="$HERE/fixtures/ssr/" SSR_TMP="$HERE/hydrate/.tmp/" VITE_CONFIG_NATIVE_IGNORE_WARNING=true npx vitest run --config "$HERE/hydrate/vitest.config.ts" 2>&1)"; rc=$?
if [ "$rc" != 0 ]; then echo "❌ hydrate: client không claim được HTML SSR"; echo "$out" | tail -40; exit 1; fi
echo "✅ hydrate: $(echo "$out" | grep -Eo 'Tests +[0-9]+ passed' | head -1) — HTML SSR Jinja được client thật claim, không nhân đôi DOM"

#!/usr/bin/env bash
# Cổng view-script (cũng so `view-meta`: cờ cấu hình + prerender()): ba mảnh sinh từ <script setup> (import kéo lên đầu, thân chép vào constructor, `setUserDefinedConfig`)
# phải GIỐNG compiler PHP trên fixture `view-script/` và trên MỌI tệp .sao thật mà Rust chịu biên dịch và có <script>.
# Tệp ngoài phạm vi phải bị từ chối (thoát 3), không được sinh sai. Dùng: gates/script.sh (đã build rust-saoc).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../target/debug/rust-saoc"
ok=0; bad=0; skip=0; real=0; tmp="$(mktemp)"
check() { # $1 tệp, $2 = fixture|real
  local out rc
  out="$("$BIN" view-script "$1" 2>&1)"; rc=$?
  if [ "$rc" = "3" ]; then
    if [ "$2" = fixture ]; then echo "❌ view-script: fixture $(basename "$1") không được hỗ trợ: $out"; bad=$((bad+1)); else skip=$((skip+1)); fi
    return
  fi
  printf '%s\n' "$out" > "$tmp.rs"
  printf '%s\n' "$(php "$HERE/../tools/php_script_frags.php" "$ROOT" "$1" 2>/dev/null)" > "$tmp.php"
  printf '%s\n' "$("$BIN" view-meta "$1" 2>&1)" >> "$tmp.rs"
  printf '%s\n' "$(php "$HERE/../tools/php_view_meta.php" "$ROOT" "$1" 2>/dev/null)" >> "$tmp.php"
  if diff -q "$tmp.rs" "$tmp.php" >/dev/null; then ok=$((ok+1)); [ "$2" = real ] && real=$((real+1)); else echo "❌ view-script: $(basename "$1") lệch PHP"; diff "$tmp.rs" "$tmp.php" | head -8; bad=$((bad+1)); fi
}
for f in "$HERE"/fixtures/view-script/*.sao "$HERE"/fixtures/view-await/*.sao "$HERE"/fixtures/view-extends/*.sao; do check "$f" fixture; done
for r in vn360plus lamson.ai saola; do
  [ -d "$ROOT/$r/resources" ] || continue
  while IFS= read -r f; do grep -q '<script' "$f" && check "$f" real; done < <(find "$ROOT/$r" -name '*.sao' -not -path '*/node_modules/*' -not -path '*/vendor/*')
done
rm -f "$tmp" "$tmp.rs" "$tmp.php"
if [ "$bad" != 0 ]; then echo "❌ view-script: $bad lệch/đỏ"; exit 1; fi
echo "✅ view-script: $ok tệp khớp PHP (trong đó $real tệp thật có <script>), $skip tệp thật ngoài phạm vi bị từ chối đúng"

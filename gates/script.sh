#!/usr/bin/env bash
# Cổng view-script (cũng so `view-meta`: cờ cấu hình + prerender()): ba mảnh sinh từ <script setup> (import kéo lên đầu, thân chép vào constructor, `setUserDefinedConfig`)
# phải GIỐNG compiler PHP trên fixture `view-script/` và trên MỌI tệp .sao thật mà Rust chịu biên dịch và có <script>.
# Tệp ngoài phạm vi phải bị từ chối (thoát 3), không được sinh sai. Dùng: gates/script.sh (đã build rust-saoc).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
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
  # cấu hình `__VIEW_CONFIG__` + `superView`: từng byte; thân `prerender()`: sau chuẩn hoá hình thức (PHP nén khoảng trắng quanh `+`, nháy…)
  m_rs="$("$BIN" view-meta "$1" 2>&1)"; m_php="$(php "$HERE/../tools/php_view_meta.php" "$ROOT" "$1" 2>/dev/null)"
  printf '%s\n' "${m_rs%%---PRERENDER---*}" >> "$tmp.rs"; printf '%s\n' "${m_php%%---PRERENDER---*}" >> "$tmp.php"
  printf '%s\n' "${m_rs#*---PRERENDER---}" > "$tmp.pr.rs"; printf '%s\n' "${m_php#*---PRERENDER---}" > "$tmp.pr.php"
  pr_same=1
  if [ "$2" = fixture ]; then diff -q "$tmp.pr.rs" "$tmp.pr.php" >/dev/null || pr_same=0; else "$BIN" policy-same "$tmp.pr.rs" "$tmp.pr.php" >/dev/null || pr_same=0; fi
  if [ "$2" = real ]; then # PHP xuất thêm hàm chỉ được gọi lồng trong đối số handler (hàm vẫn trong phạm vi constructor): bỏ tên thừa mà Rust có `function tên(`
    awk 'NR==FNR{rs[$0]=1; if (match($0,/function [A-Za-z_$][A-Za-z0-9_$]*\(/)) fn[substr($0,RSTART+9,RLENGTH-10)]=1; next}
         { if ($0 ~ /^            [A-Za-z_$][A-Za-z0-9_$]*,$/ && !($0 in rs)) { n=$1; sub(/,$/,"",n); if (n in fn) next } print }' "$tmp.rs" "$tmp.php" > "$tmp.php2" && mv "$tmp.php2" "$tmp.php"
  fi
  if diff -q "$tmp.rs" "$tmp.php" >/dev/null && [ "$pr_same" = 1 ]; then ok=$((ok+1)); [ "$2" = real ] && real=$((real+1)); else echo "❌ view-script: $(basename "$1") lệch PHP"; diff "$tmp.rs" "$tmp.php" | head -8; bad=$((bad+1)); fi
}
for f in "$HERE"/fixtures/view-script/*.sao "$HERE"/fixtures/view-await/*.sao "$HERE"/fixtures/view-extends/*.sao; do check "$f" fixture; done
for r in vn360plus lamson.ai saola; do
  [ -d "$ROOT/$r/resources" ] || continue
  while IFS= read -r f; do check "$f" real; done < <(find "$ROOT/$r" -name '*.sao' -not -path '*/node_modules/*' -not -path '*/vendor/*')
done
rm -f "$tmp" "$tmp.rs" "$tmp.php" "$tmp.pr.rs" "$tmp.pr.php"
if [ "$bad" != 0 ]; then echo "❌ view-script: $bad lệch/đỏ"; exit 1; fi
echo "✅ view-script: $ok tệp khớp PHP (trong đó $real tệp thật), $skip tệp thật ngoài phạm vi bị từ chối đúng"

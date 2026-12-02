#!/usr/bin/env bash
# Cổng khối: với MỖI khối `@foreach` thật trong các dự án, dựng view nhỏ (khai báo của chính tệp + khối đó), biên dịch bằng PHP và Rust, so thân render().
# Đòi: CHƯA GIẢI THÍCH = 0; phần Rust nhận được phải khớp PHP >= 98%; số khối bị từ chối không tăng quá trần (không để lùi âm thầm sang "từ chối").
# Cần php. Dùng BLOCK_ORACLE=<tệp> để tái dùng oracle đã sinh (nhanh khi chạy đột biến).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../target/debug/rust-saoc"
REJECT_CEILING=230
oracle="${BLOCK_ORACLE:-}"
if [ -z "$oracle" ] || [ ! -s "$oracle" ]; then
  oracle="${BLOCK_ORACLE:-$(mktemp)}"
  php "$HERE/../tools/oracle_blocks.php" "$ROOT" foreach > "$oracle"
fi
out="$("$BIN" handler-diff "$oracle")"
head="$(echo "$out" | head -1)"
field() { echo "$head" | tr ';' '\n' | grep -F "$1" | sed 's/.*: //' | tr -d ' ' | head -1; }
total="$(field 'handler thật')"; same="$(field 'KHỚP từng byte')"; fmt="$(field 'khác biệt hình thức')"; rej="$(field 'Rust từ chối')"
pol="$(field 'KHÁC DO CHÍNH SÁCH')"; keys="$(field 'stateKeys PHP rộng hơn')"; un="$(field 'CHƯA GIẢI THÍCH')"
ok=$((same + fmt + pol + keys)); accepted=$((total - rej))
if [ "${un:-1}" = "0" ] && [ "$accepted" -gt 0 ] && [ $((ok * 100 / accepted)) -ge 98 ] && [ "$rej" -le "$REJECT_CEILING" ]; then
  echo "✅ blocks: $ok/$accepted khối @foreach thật khớp PHP ($same từng byte, $fmt hình thức, $pol chính sách, $keys stateKeys rộng hơn); $rej bị từ chối đúng (trần $REJECT_CEILING); chưa giải thích 0"
  exit 0
fi
echo "❌ blocks: chưa giải thích ${un:-?}, khớp $ok/$accepted, từ chối $rej (trần $REJECT_CEILING)"; echo "$out" | sed -n '/nhóm khác biệt/,$p' | head -20
exit 1

#!/usr/bin/env bash
# Cổng khối: với MỖI khối `@foreach` thật trong các dự án, dựng view nhỏ (khai báo của chính tệp + khối đó), biên dịch bằng PHP và Rust, so thân render().
# Đòi: CHƯA GIẢI THÍCH = 0; phần Rust nhận được phải khớp PHP >= 98%; số khối bị từ chối không tăng quá trần (không để lùi âm thầm sang "từ chối").
# Cần php. Dùng BLOCK_ORACLE=<tệp> để tái dùng oracle đã sinh (nhanh khi chạy đột biến).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
# mỗi họ khối: <tên> <directive cho oracle_blocks.php> <biến môi trường oracle> <trần từ chối>
check() {
  local name="$1" dir="$2" envvar="$3" ceiling="$4" oracle="${!3:-}"
  if [ -z "$oracle" ] || [ ! -s "$oracle" ]; then
    oracle="${!3:-$(mktemp)}"
    php "$HERE/../tools/oracle_blocks.php" "$ROOT" "$dir" > "$oracle"
  fi
  local out head total same fmt rej pol keys un ok accepted
  out="$("$BIN" handler-diff "$oracle")"
  head="$(echo "$out" | head -1)"
  field() { echo "$head" | tr ';' '\n' | grep -F "$1" | sed 's/.*: //' | tr -d ' ' | head -1; }
  total="$(field 'handler thật')"; same="$(field 'KHỚP từng byte')"; fmt="$(field 'khác biệt hình thức')"; rej="$(field 'Rust từ chối')"
  pol="$(field 'KHÁC DO CHÍNH SÁCH')"; keys="$(field 'stateKeys PHP rộng hơn')"; un="$(field 'CHƯA GIẢI THÍCH')"
  ok=$((same + fmt + pol + keys)); accepted=$((total - rej))
  if [ "${un:-1}" = "0" ] && [ "$accepted" -gt 0 ] && [ $((ok * 100 / accepted)) -ge 98 ] && [ "$rej" -le "$ceiling" ]; then
    echo "✅ blocks $name: $ok/$accepted khối thật khớp PHP ($same từng byte, $fmt hình thức, $pol chính sách, $keys stateKeys rộng hơn); $rej bị từ chối đúng (trần $ceiling); chưa giải thích 0"
    return 0
  fi
  echo "❌ blocks $name: chưa giải thích ${un:-?}, khớp $ok/$accepted, từ chối $rej (trần $ceiling)"; echo "$out" | sed -n '/nhóm khác biệt/,$p' | head -20
  return 1
}
rc=0
check '@foreach' foreach BLOCK_ORACLE 200 || rc=1
check '#foreach' '#foreach' BLOCK_ORACLE_ATTR 30 || rc=1
check '@include' include BLOCK_ORACLE_INCLUDE 45 || rc=1
check '#if' '#if' BLOCK_ORACLE_IF 40 || rc=1
exit $rc

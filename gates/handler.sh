#!/usr/bin/env bash
# Cổng handler: với MỖI handler thật trong các dự án, dựng view nhỏ (khai báo state/vars của chính tệp đó + một nút `@click(HANDLER)`),
# biên dịch bằng PHP và bằng Rust, so thân render(). Đòi: CHƯA GIẢI THÍCH = 0 (mọi khác biệt phải là chính sách đã chốt hoặc chỉ về hình thức)
# và tỉ lệ khớp >= 98%. Cần python3 + php. Dùng HANDLER_ORACLE=<tệp> để tái dùng oracle đã sinh (nhanh hơn khi chạy đột biến).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
oracle="${HANDLER_ORACLE:-}"
if [ -z "$oracle" ] || [ ! -s "$oracle" ]; then
  corpus="$(mktemp)"; oracle="${HANDLER_ORACLE:-$(mktemp)}"
  python3 "$HERE/../tools/extract_expressions.py" "$ROOT" > "$corpus"
  php "$HERE/../tools/oracle_handler.php" "$ROOT" < "$corpus" > "$oracle"
  rm -f "$corpus"
fi
out="$("$BIN" handler-diff "$oracle")"
unexplained="$(echo "$out" | sed -n 's/.*CHƯA GIẢI THÍCH: \([0-9]*\).*/\1/p' | head -1)"
total="$(echo "$out" | sed -n 's/^handler thật (khác nhau theo tệp): \([0-9]*\);.*/\1/p')"
same="$(echo "$out" | sed -n 's/.*KHỚP từng byte: \([0-9]*\);.*/\1/p')"
fmt="$(echo "$out" | sed -n 's/.*hình thức (khoảng cách\/kiểu nháy): \([0-9]*\);.*/\1/p')"
rej="$(echo "$out" | sed -n 's/.*Rust từ chối: \([0-9]*\);.*/\1/p')"
pol="$(echo "$out" | sed -n 's/.*giữ nguyên): \([0-9]*\);.*/\1/p')"
ok=$((same + fmt + pol))
if [ "${unexplained:-1}" = "0" ] && [ "$total" -gt 0 ] && [ $((ok * 100 / total)) -ge 98 ]; then
  echo "✅ handler: $ok/$total handler thật khớp PHP ($same từng byte, $fmt chỉ khác hình thức, $pol theo chính sách); $rej bị từ chối đúng; chưa giải thích 0"
  exit 0
fi
echo "❌ handler: chưa giải thích ${unexplained:-?}, khớp $ok/$total, từ chối $rej"; echo "$out" | sed -n '/nhóm khác biệt/,$p' | head -20
exit 1

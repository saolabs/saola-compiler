#!/usr/bin/env bash
# Cổng view-file: TỆP JS ĐẦY ĐỦ (khung, khai báo, cấu hình, render) của Rust phải giống compiler PHP: từng byte trên fixture `view-file/`,
# và qua bộ so chính sách trên mọi tệp .sao thật mà Rust chịu phát cả khung. Tệp ngoài phạm vi bị từ chối (thoát 3), không được sinh sai.
# Dùng: gates/file.sh (đã build rust-saoc).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../target/debug/rust-saoc"
ok=0; bad=0; skip=0; real=0; tmp="$(mktemp)"
check() { # $1 tệp, $2 = fixture|real
  local out rc
  out="$("$BIN" view-file "$1" 2>&1)"; rc=$?
  if [ "$rc" = "3" ]; then
    if [ "$2" = fixture ]; then echo "❌ view-file: fixture $(basename "$1") không được hỗ trợ: $out"; bad=$((bad+1)); else skip=$((skip+1)); fi
    return
  fi
  printf '%s' "$out" > "$tmp.rs"; php "$HERE/../tools/php_file_js.php" "$ROOT" "$1" > "$tmp.php" 2>/dev/null
  if [ "$2" = fixture ]; then
    if cmp -s "$tmp.rs" "$tmp.php"; then ok=$((ok+1)); else echo "❌ view-file: $(basename "$1") lệch PHP"; diff "$tmp.rs" "$tmp.php" | head -8 | cut -c1-160; bad=$((bad+1)); fi
  else
    if "$BIN" policy-same "$tmp.rs" "$tmp.php" >/dev/null 2>&1; then ok=$((ok+1)); real=$((real+1)); else echo "❌ view-file: tệp THẬT $1 lệch PHP (biên dịch sai trong im lặng)"; bad=$((bad+1)); fi
  fi
}
for f in "$HERE"/fixtures/view-file/*.sao; do [ -e "$f" ] && check "$f" fixture; done
for f in "$HERE"/fixtures/view-file-unsupported/*.sao; do
  [ -e "$f" ] || continue
  "$BIN" view-file "$f" >/dev/null 2>&1; rc=$?
  if [ "$rc" != "3" ]; then echo "❌ view-file: $(basename "$f") PHẢI bị từ chối nhưng không (rc=$rc)"; bad=$((bad+1)); fi
done
for r in vn360plus lamson.ai saola; do
  [ -d "$ROOT/$r/resources" ] || continue
  while IFS= read -r f; do check "$f" real; done < <(find "$ROOT/$r" -name '*.sao' -not -path '*/node_modules/*' -not -path '*/vendor/*')
done
rm -f "$tmp" "$tmp.rs" "$tmp.php"
if [ "$bad" != 0 ]; then echo "❌ view-file: $bad lệch/đỏ"; exit 1; fi
echo "✅ view-file: $ok tệp JS đầy đủ khớp PHP (trong đó $real tệp thật), $skip tệp thật ngoài phạm vi bị từ chối đúng"

#!/usr/bin/env bash
# Cổng view-render (IR view, lát cắt đầu): thân render() của emitter Rust phải GIỐNG TỪNG BYTE compiler PHP trên các tệp
# nằm trong phạm vi (fixture + examples). Tệp ngoài phạm vi phải bị TỪ CHỐI (thoát 3), không được biên dịch sai.
# Dùng: gates/view.sh (đã build rust-saoc). Thoát 0 nếu đạt. In một dòng kết quả.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../target/debug/rust-saoc"
vr_ok=0; vr_skip=0; vr_bad=0
for f in "$HERE"/fixtures/view/*.sao "$ROOT"/compiler/examples/src/*.sao; do
  out="$("$BIN" view-render "$f")"; rc=$?
  if [ "$rc" = "3" ]; then
    case "$f" in */fixtures/view/*) echo "❌ view-render: fixture $(basename "$f") không được hỗ trợ: $out"; vr_bad=$((vr_bad+1));; *) vr_skip=$((vr_skip+1));; esac
    continue
  fi
  if [ "$out" = "$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f")" ]; then
    vr_ok=$((vr_ok+1))
  else
    echo "❌ view-render: $(basename "$f") lệch PHP"; vr_bad=$((vr_bad+1))
  fi
done
for f in "$HERE"/fixtures/view-unsupported/*.sao; do
  "$BIN" view-render "$f" >/dev/null; rc=$?
  if [ "$rc" != "3" ]; then echo "❌ view-render: $(basename "$f") PHẢI bị từ chối nhưng không"; vr_bad=$((vr_bad+1)); fi
done
if [ "$vr_bad" = "0" ] && [ "$vr_ok" -gt 0 ]; then
  echo "✅ view-render: $vr_ok tệp khớp PHP từng byte, $vr_skip ví dụ ngoài phạm vi (bị từ chối đúng)"
else
  echo "❌ view-render: $vr_bad lỗi"; exit 1
fi

exit 0

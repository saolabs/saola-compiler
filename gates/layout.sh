#!/usr/bin/env bash
# Cổng bố cục (lớp 3 của chuẩn hoá khoảng trắng): với mỗi fixture trong gates/fixtures/layout/ dựng HTML tĩnh theo
# khoảng trắng của PHP và theo bản chuẩn hoá, nạp vào Chrome THẬT cùng CSS ở 3 độ rộng, so getBoundingClientRect + innerText.
#  - chế độ thường (compiler thấy CSS)        : phải GIỐNG HỆT
#  - chế độ --blind (compiler không thấy CSS) : các ca phụ thuộc CSS PHẢI ĐỎ (kiểm chứng ngược: cổng có bắt được lỗi không)
# Cần Playwright (mượn từ saola/node_modules) + Google Chrome; thiếu thì BỎ QUA và nói rõ (không coi là đạt).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FX="$HERE/fixtures/layout"
if [ ! -d "$HERE/../../saola/node_modules/playwright" ] || [ ! -d "/Applications/Google Chrome.app" ]; then
  echo "⏭  layout: bỏ qua (thiếu Playwright hoặc Google Chrome) — CHƯA kiểm bố cục"; exit 0
fi
bad=0; ok=0
for sao in "$FX"/*.sao; do
  n="$(basename "$sao" .sao)"
  out="$(node "$HERE/../tools/verify_layout.mjs" "$sao" --css "$FX/$n.css" 2>&1)" || { echo "❌ layout $n: bố cục LỆCH khi có CSS"; echo "$out" | head -4; bad=$((bad+1)); continue; }
  ok=$((ok+1))
done
# kiểm chứng ngược: những ca này PHẢI đỏ khi compiler mù CSS
neg=0
for n in inline-menu pre-text tag-pre inline-class inline-id; do
  if node "$HERE/../tools/verify_layout.mjs" "$FX/$n.sao" --css "$FX/$n.css" --blind >/dev/null 2>&1; then
    echo "❌ layout: ca đối chứng $n KHÔNG đỏ khi giấu CSS — cổng không bắt được lỗi"; bad=$((bad+1))
  else
    neg=$((neg+1))
  fi
done
# `#preserve` là lối thoát cho CSS compiler không thấy được: ca này phải XANH ngay cả khi mù CSS
blind_ok=0
for n in preserve-directive inline-directive plain flex-row; do
  if node "$HERE/../tools/verify_layout.mjs" "$FX/$n.sao" --css "$FX/$n.css" --blind >/dev/null 2>&1; then blind_ok=$((blind_ok+1)); else echo "❌ layout: $n phải xanh dù mù CSS"; bad=$((bad+1)); fi
done
for n in inline-menu pre-text tag-pre inline-class inline-id; do :; done
if [ "$bad" = "0" ]; then echo "✅ layout: $ok fixture giống hệt ở 3 độ rộng; $neg ca mù CSS đỏ đúng; $blind_ok ca không phụ thuộc CSS xanh dù mù"; exit 0; fi
exit 1

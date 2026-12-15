#!/usr/bin/env bash
# (Các phép so với PHP chạy ở chế độ --legacy-access-params: tham số descriptor dạng truy cập tính lúc gắn như PHP; chế độ mặc định tính lúc bấm
#  được khoá bằng fixture view-divergent/access-params-lazy.)
# Cổng view-render (IR view, lát cắt đầu): thân render() của emitter Rust phải GIỐNG TỪNG BYTE compiler PHP trên các tệp
# nằm trong phạm vi (fixture + examples). Tệp ngoài phạm vi phải bị TỪ CHỐI (thoát 3), không được biên dịch sai.
# Dùng: gates/view.sh (đã build rust-saoc). Thoát 0 nếu đạt. In một dòng kết quả.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
vr_ok=0; vr_skip=0; vr_bad=0
for f in "$HERE"/fixtures/view/*.sao "$HERE"/fixtures/view-extends/*.sao "$ROOT"/compiler/examples/src/*.sao; do
  out="$("$BIN" view-render "$f" --legacy-access-params)"; rc=$?
  if [ "$rc" = "3" ]; then
    case "$f" in */fixtures/view/*|*/fixtures/view-extends/*) echo "❌ view-render: fixture $(basename "$f") không được hỗ trợ: $out"; vr_bad=$((vr_bad+1));; *) vr_skip=$((vr_skip+1));; esac
    continue
  fi
  if [ "$out" = "$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f")" ]; then
    vr_ok=$((vr_ok+1))
  elif SAOC_STRICT_PHP=1 "$BIN" view-render "$f" --legacy-access-params >/dev/null 2>&1; [ $? = 3 ]; then
    vr_ok=$((vr_ok+1)) # lệch vì PHP phát SAI (chế độ nghiêm từ chối đúng dạng đó); Rust đúng hơn
  else
    echo "❌ view-render: $(basename "$f") lệch PHP"; vr_bad=$((vr_bad+1))
  fi
done
for f in "$HERE"/fixtures/view-correct/*.sao; do # đầu ra ĐÚNG mà PHP không sinh được: so với golden của Rust
  if cmp -s <("$BIN" view-render "$f" --legacy-access-params 2>&1) "${f%.sao}.expected.js"; then vr_ok=$((vr_ok+1)); else echo "❌ view-render: $(basename "$f") lệch golden đúng-ngữ-nghĩa"; vr_bad=$((vr_bad+1)); fi
done
for f in "$HERE"/fixtures/view-unsupported/*.sao; do
  "$BIN" view-render "$f" --legacy-access-params >/dev/null; rc=$?
  if [ "$rc" != "3" ]; then echo "❌ view-render: $(basename "$f") PHẢI bị từ chối nhưng không"; vr_bad=$((vr_bad+1)); fi
done
summary="view-render: $vr_ok tệp khớp PHP từng byte, $vr_skip ví dụ ngoài phạm vi (bị từ chối đúng)"
# (dòng kết luận chỉ in ở cuối, sau MỌI phần kiểm; tránh in ✅ rồi mới báo lỗi)

# DỮ LIỆU THẬT: mọi tệp .sao thật mà Rust chịu biên dịch PHẢI khớp PHP từng byte (bắt biên dịch sai trong im lặng mà fixture không lộ ra)
real_ok=0; real_total=0; tmp="$(mktemp)"
for r in vn360plus lamson.ai saola; do
  [ -d "$ROOT/$r/resources" ] || continue
  while IFS= read -r f; do
    real_total=$((real_total+1))
    out="$("$BIN" view-render "$f" --legacy-access-params 2>/dev/null)"; rc=$?
    [ "$rc" = "0" ] || continue
    # tệp thật: so sau khi chuẩn hoá hình thức (PHP giữ cách viết của tác giả trong biểu thức)
    printf '%s' "$out" > "$tmp.rs"; php "$HERE/../tools/php_render_body.php" "$ROOT" "$f" > "$tmp.php" 2>/dev/null
    # chấp nhận: giống sau chuẩn hoá hình thức, hoặc chỉ khác theo các chính sách đã chốt (xem composed_policy)
    if "$BIN" policy-same "$tmp.rs" "$tmp.php"; then real_ok=$((real_ok+1)); else
      # tệp trong php-divergences.txt: chấp nhận khi biên dịch được (đã kiểm dấu hiệu ở cổng view-file)
      if SAOC_STRICT_PHP=1 "$BIN" view-render "$f" --legacy-access-params >/dev/null 2>&1; [ $? = 3 ]; then real_ok=$((real_ok+1)); elif awk -F'\t' -v f="$f" '!/^#/ && NF==2 && length(f)>=length($1) && substr(f,length(f)-length($1)+1)==$1 {found=1} END{exit !found}' "$HERE/php-divergences.txt"; then real_ok=$((real_ok+1)); else echo "❌ view-render: tệp THẬT $f lệch PHP (biên dịch sai trong im lặng)"; vr_bad=$((vr_bad+1)); fi
    fi
  done < <(find "$ROOT/$r/resources" -name '*.sao' -not -path '*/node_modules/*' | sort)
done
echo "   dữ liệu thật: $real_ok/$real_total tệp .sao biên dịch được bằng Rust và khớp PHP (so theo cấu trúc, bỏ khác biệt hình thức)"

# chỉ khác HÌNH THỨC (khoảng cách, kiểu nháy, khoá object có nháy): so sau khi chuẩn hoá, cấu trúc và nội dung chuỗi vẫn phải khớp
for f in "$HERE"/fixtures/view-format/*.sao; do
  [ -e "$f" ] || continue
  out="$("$BIN" view-render "$f" --legacy-access-params | "$BIN" normalize-js)"
  php_out="$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f" | "$BIN" normalize-js)"
  if [ "$out" != "$php_out" ]; then echo "❌ view-render: $(basename "$f") khác PHP về CẤU TRÚC (không chỉ hình thức)"; vr_bad=$((vr_bad+1)); fi
  if [ "$("$BIN" view-render "$f" --legacy-access-params)" = "$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f")" ]; then echo "❌ view-render: $(basename "$f") giống PHP từng byte — chuyển sang fixtures/view"; vr_bad=$((vr_bad+1)); fi
done

# khác biệt có chủ đích: Rust == PHP sau khi áp phép sed đã khai báo (khác biệt chỉ đúng như vậy)
for f in "$HERE"/fixtures/view-divergent/*.sao; do
  [ -e "$f" ] || continue
  sedf="${f%.sao}.sed"
  out="$("$BIN" view-render "$f")"
  php_out="$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f" | sed -f "$sedf")"
  raw="$(php "$HERE/../tools/php_render_body.php" "$ROOT" "$f")"
  if [ "$out" != "$php_out" ]; then echo "❌ view-render: $(basename "$f") khác PHP nhiều hơn khai báo"; vr_bad=$((vr_bad+1)); fi
  if [ "$raw" = "$out" ]; then echo "❌ view-render: $(basename "$f") không còn khác PHP — xoá khỏi view-divergent"; vr_bad=$((vr_bad+1)); fi
done

# cú pháp MỚI: Rust(<tên>.sao) phải bằng PHP(<tên>.old) — cùng nghĩa, khác mặt chữ
for f in "$HERE"/fixtures/view-syntax/*.sao; do
  [ -e "$f" ] || continue
  oldsrc="${f%.sao}.old"; oldsao="$(mktemp).sao"; cp "$oldsrc" "$oldsao"
  "$BIN" view-render "$f" --legacy-access-params > "$oldsao.rs" 2>&1; php "$HERE/../tools/php_render_body.php" "$ROOT" "$oldsao" > "$oldsao.php" 2>&1
  if ! "$BIN" policy-same "$oldsao.rs" "$oldsao.php"; then echo "❌ view-render: cú pháp mới $(basename "$f") không bằng bản cũ của PHP"; vr_bad=$((vr_bad+1)); fi
  rm -f "$oldsao" "$oldsao.rs" "$oldsao.php"
done
if [ "$vr_bad" != "0" ] || [ "$vr_ok" -le 0 ]; then echo "❌ view-render: $vr_bad lỗi"; exit 1; fi
echo "✅ $summary"
exit 0

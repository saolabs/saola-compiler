#!/usr/bin/env bash
# Cổng SSR Jinja: (1) render bằng MiniJinja thật các fixture `fixtures/ssr/` (cargo test --test ssr_render);
# (2) trên mọi tệp .sao thật mà emitter Jinja chịu phát, tập id (thẻ + marker output) phải TRÙNG tập id mà JS CỦA RUST dùng (`this.html/output`) —
# đây là hợp đồng hydrate (client claim DOM theo id). So với JS của Rust, không phải Blade: Rust đã cố ý quyết định khác PHP ở vài chỗ
# (vd `{{ trans() }}` là text thường, không marker), và JS đi kèm SSR mới là thứ client chạy. Tệp ngoài phạm vi bị từ chối (thoát 3).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$HERE/../.."
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
if ! (cd "$HERE/.." && cargo test --offline --test ssr_render -q >/tmp/ssr_test.log 2>&1); then echo "❌ ssr-jinja: fixture render lệch"; tail -15 /tmp/ssr_test.log; exit 1; fi
ok=0; skip=0; bad=0
for r in vn360plus lamson.ai saola gehihi-app; do
  [ -d "$ROOT/$r/resources" ] || continue
  while IFS= read -r f; do
    out="$("$BIN" view-ssr "$f" 2>&1)"; rc=$?
    if [ "$rc" = 3 ]; then skip=$((skip+1)); continue; fi
    js="$("$BIN" view-file "$f" 2>/dev/null)"
    if SSR="$out" python3 - "$js" <<'PY'
import os, re, sys
blade_ids = set(re.findall(r"this\.(?:html|output|reactive|include|blockOutlet)\(`([^`$]+)`", sys.argv[1]))
ssr = os.environ['SSR']
rust_ids = set(re.findall(r"<!--s:(?:o|r|c|bo):\{\{ __VIEW_ID__ \}\}-([A-Za-z0-9_]+(?:-[A-Za-z0-9_]+)*)-s-->", ssr)) | set(re.findall(r"\{\{ __VIEW_ID__ \}\}-([A-Za-z0-9_]+(?:-[A-Za-z0-9_]+)*)(?=[ \"])", ssr))
sys.exit(0 if blade_ids == rust_ids else 1)
PY
    then ok=$((ok+1)); else echo "❌ ssr-jinja: $f lệch tập id so với JS"; bad=$((bad+1)); fi
  done < <(find "$ROOT/$r" -name '*.sao' -not -path '*/node_modules/*' -not -path '*/vendor/*')
done
if [ "$bad" != 0 ]; then echo "❌ ssr-jinja: $bad tệp lệch id"; exit 1; fi
echo "✅ ssr-jinja: fixture render đúng bằng MiniJinja; $ok tệp thật trùng id với JS của Rust, $skip tệp thật chưa hỗ trợ (bị từ chối đúng)"

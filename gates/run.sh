#!/usr/bin/env bash
# Chạy các cổng golden của compiler PHP với bản Rust. Mỗi cổng: cùng stdin, stdout phải
# khớp expected*.txt từng byte. Chỉ liệt kê cổng đã port.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PARITY="$HERE/../../compiler/tests/Parity"
cargo build -q --manifest-path "$HERE/../Cargo.toml" --bin rust-saoc || exit 1
BIN="$HERE/../../.cargo-target/debug/rust-saoc"
FAILED=0

gate() { # gate <tên> <expected> [input]
  local name="$1" expected="$2" input="${3:-/dev/null}"
  if "$BIN" gate "$name" < "$input" | diff -q - "$PARITY/$name/$expected" >/dev/null; then
    echo "✅ $name"
  else
    echo "❌ $name"; FAILED=$((FAILED+1))
  fi
}

gate hydrate-id expected.txt "$PARITY/hydrate-id/corpus.txt"

# id-generator: dãy thao tác do ops.php sinh (tất định theo seed); cần php chỉ để sinh dãy này.
for c in "20000 1" "20000 1337" "5000 20260830"; do
  set -- $c
  ops="$(mktemp)"; php "$PARITY/id-generator/ops.php" "$1" "$2" > "$ops"
  if "$BIN" gate id-generator < "$ops" | diff -q - "$PARITY/id-generator/expected-$1-$2.txt" >/dev/null; then
    echo "✅ id-generator $1 $2"
  else
    echo "❌ id-generator $1 $2"; FAILED=$((FAILED+1))
  fi
  rm -f "$ops"
done

# balanced: không có ảnh chụp; oracle là chính subject.php của compiler PHP (chạy trực tiếp).
if "$BIN" gate balanced < "$PARITY/balanced/cases.jsonl" | diff -q - <(php "$PARITY/balanced/subject.php" < "$PARITY/balanced/cases.jsonl") >/dev/null; then
  echo "✅ balanced"
else
  echo "❌ balanced"; FAILED=$((FAILED+1))
fi

# source-split: golden cũ của PHP đã lệch với corpus hiện tại (đỏ sẵn bên PHP), nên oracle là
# chính subject.php chạy trực tiếp trên cùng danh sách tệp (tệp thật của saola + fixture).
ROOT="$HERE/../.."
files="$(mktemp)"
{ find "$ROOT/saola/resources" -name '*.sao' | sort; find "$PARITY/source-split/fixtures" -name '*.sao' | sort; } > "$files"
total=$(wc -l < "$files" | tr -d ' ')
if "$BIN" gate source-split < "$files" > "$files.rust" && php "$PARITY/source-split/subject.php" < "$files" > "$files.php" && diff -q "$files.rust" "$files.php" >/dev/null; then
  echo "✅ source-split ($total tệp)"
else
  echo "❌ source-split ($total tệp)"; FAILED=$((FAILED+1))
  diff "$files.rust" "$files.php" | head -4 | cut -c1-300
fi
rm -f "$files" "$files.rust" "$files.php"

# symbol-collector: golden PHP cũ đỏ 1 tệp (corpus đổi) → so trực tiếp với subject.php, cùng danh sách tệp.
files="$(mktemp)"
{ find "$ROOT/saola/resources" -name '*.sao' | sort; find "$PARITY/source-split/fixtures" -name '*.sao' | sort; } > "$files"
if "$BIN" gate symbol-collector < "$files" > "$files.rust" && php "$PARITY/symbol-collector/subject.php" < "$files" > "$files.php" && diff -q "$files.rust" "$files.php" >/dev/null; then
  echo "✅ symbol-collector ($(wc -l < "$files" | tr -d ' ') tệp)"
else
  echo "❌ symbol-collector"; FAILED=$((FAILED+1)); diff "$files.rust" "$files.php" | head -4 | cut -c1-300
fi
rm -f "$files" "$files.rust" "$files.php"

# IR-0 (parser biểu thức): trích corpus thật từ các dự án, chạy oracle PHP, so với IR. Ngưỡng cố định:
# parse >= 99.9%, round-trip lệch = 0, biểu thức CHƯA GIẢI THÍCH = 0 (emitter JS khớp PHP, trừ chính sách đã chốt).
# Cần python3 + php.
corpus="$(mktemp)"; oracle="$(mktemp)"
python3 "$HERE/../tools/extract_expressions.py" "$ROOT" > "$corpus"
php "$HERE/../tools/oracle_expr.php" "$ROOT" < "$corpus" > "$oracle"
census="$("$BIN" expr-census "$corpus")"
diffout="$("$BIN" expr-diff "$oracle" "$ROOT")"
parsed="$(echo "$census" | awk '/== TỔNG/ {gsub("%","",$7); gsub("\\(","",$7); print $5}')"
rt_bad="$(echo "$census" | grep -c 'ROUNDTRIP' || true)"
unexplained="$(echo "$diffout" | sed -n 's/.*CHƯA GIẢI THÍCH \([0-9]*\).*/\1/p')"
pct="$(echo "$census" | sed -n 's/.*(\([0-9.]*\)%).*/\1/p' | tail -1)"
if [ "$rt_bad" = "0" ] && [ "${unexplained:-999}" -eq 0 ] && awk "BEGIN{exit !($pct >= 99.9)}"; then
  echo "✅ expr (IR-0): parse ${pct}%, round-trip lệch 0, chưa giải thích ${unexplained}, khớp hệt $(echo "$diffout" | sed -n 's/.*GIỐNG HỆT \([0-9]*\);.*/\1/p')"
else
  echo "❌ expr (IR-0): parse ${pct}%, round-trip lệch ${rt_bad}, chưa giải thích ${unexplained}"; FAILED=$((FAILED+1))
fi
rm -f "$corpus" "$oracle"

# view-render: xem gates/view.sh
if "$HERE/view.sh"; then :; else FAILED=$((FAILED+1)); fi

# handler: xem gates/handler.sh
if "$HERE/handler.sh"; then :; else FAILED=$((FAILED+1)); fi

# jinja-expr: biểu thức Jinja hạ sang JS và chạy bằng Node (cần node)
if node "$HERE/jinja_expr.mjs" "$BIN"; then :; else FAILED=$((FAILED+1)); fi

# ssr: xem gates/ssr.sh (emitter Jinja: render MiniJinja + trùng id với Blade)
if "$HERE/ssr.sh"; then :; else FAILED=$((FAILED+1)); fi

# hydrate: xem gates/hydrate.sh (client thật claim HTML SSR Jinja, không nhân đôi DOM)
if "$HERE/hydrate.sh"; then :; else FAILED=$((FAILED+1)); fi

# script: xem gates/script.sh (ba mảnh sinh từ <script setup>)
if "$HERE/script.sh"; then :; else FAILED=$((FAILED+1)); fi

# file: xem gates/file.sh (tệp JS đầy đủ: khung, khai báo, cấu hình, render)
if "$HERE/file.sh"; then :; else FAILED=$((FAILED+1)); fi

# blocks: xem gates/blocks.sh (khối @foreach thật)
if "$HERE/blocks.sh"; then :; else FAILED=$((FAILED+1)); fi

# layout: xem gates/layout.sh (Chrome thật)
if "$HERE/layout.sh"; then :; else FAILED=$((FAILED+1)); fi

exit $FAILED

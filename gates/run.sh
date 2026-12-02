#!/usr/bin/env bash
# Chạy các cổng golden của compiler PHP với bản Rust. Mỗi cổng: cùng stdin, stdout phải
# khớp expected*.txt từng byte. Chỉ liệt kê cổng đã port.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PARITY="$HERE/../../compiler/tests/Parity"
cargo build -q --manifest-path "$HERE/../Cargo.toml" --bin rust-saoc || exit 1
BIN="$HERE/../target/debug/rust-saoc"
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

exit $FAILED

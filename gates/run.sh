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

exit $FAILED

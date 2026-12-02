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

exit $FAILED

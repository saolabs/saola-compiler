#!/bin/bash
# Cổng "dịch TS → Swift": dịch tests/jsmod/*.ts, chạy bản Swift trên runtime SaolaNative và so với chính Node.
# Kết quả hai bên phải khớp từng ký tự (JSON.stringify). Cần: node ≥ 22, swift, rust-saoc đã build.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
eco="$(cd "$here/.." && pwd)"
saoc="${SAOC:-$eco/.cargo-target/debug/rust-saoc}"
work="${TMPDIR:-/tmp}/jsmod-gate"
rm -rf "$work" && mkdir -p "$work/Sources/Run"
cat > "$work/Package.swift" <<P
// swift-tools-version: 5.9
import PackageDescription
let package = Package(name: "Run", platforms: [.macOS(.v14)],
  dependencies: [.package(path: "$eco/saola-native/swift")],
  targets: [.executableTarget(name: "Run", dependencies: [.product(name: "SaolaNative", package: "swift")], path: "Sources/Run")])
P
"$saoc" ts-swift "$here/tests/jsmod" "$here/tests/jsmod/core.ts" --out "$work/Sources/Run"
cat > "$work/Sources/Run/main.swift" <<'M'
import Foundation
import SaolaNative
@MainActor func show(_ v: JSVal) throws { print(try JS2.str(try JS2.callMethod(try JS2.global("JSON"), "stringify", [v]))) }
@MainActor func main() async throws {
    try JSM_core.load()
    try show(try JS2.call(JSM_core.g_run, []))
    try show(try await JS2.await(try JS2.call(JSM_core.g_runAsync, [])))
    try show(try await JS2.await(try JS2.call(JSM_core.g_asyncFinally, [])))
}
try await main()
M
mkdir -p "$work/node"
cat > "$work/node/run.mjs" <<N
import { run, runAsync, asyncFinally } from '$here/tests/jsmod/core.ts';
console.log(JSON.stringify(run()));
console.log(JSON.stringify(await runAsync()));
console.log(JSON.stringify(await asyncFinally()));
N
(cd "$work" && swift run -q Run > swift.out 2> swift.err) || { cat "$work/swift.err" | head -80; echo "Swift không chạy được"; exit 1; }
node --experimental-transform-types --no-warnings "$work/node/run.mjs" > "$work/node.out"
if diff <(python3 -c "
import json,sys
for l in open('$work/swift.out'): print(json.dumps(json.loads(l),indent=1,sort_keys=False,ensure_ascii=False))") <(python3 -c "
import json,sys
for l in open('$work/node.out'): print(json.dumps(json.loads(l),indent=1,sort_keys=False,ensure_ascii=False))"); then echo "jsmod: khớp Node"; else echo "jsmod: LỆCH Node ($work)"; exit 1; fi

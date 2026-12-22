#!/bin/bash
# Cổng "dịch TS → Swift và Kotlin": dịch tests/jsmod/*.ts (và một màn Compose mẫu ở tests/jsmod/view), chạy bản dịch trên runtime SaolaNative và so với chính Node.
# Kết quả phải khớp từng ký tự (JSON.stringify). Cần: node ≥ 22, swift, rust-saoc đã build; Kotlin cần thêm JDK 17, Android SDK
# và Gradle đã tải sẵn phụ thuộc (chạy `--offline`).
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

mkdir -p "$work/kt"
# (chạy trước ts-kotlin: native-build dọn mọi tệp sinh cũ trong thư mục đích)
# một màn Compose có `import` và script ngoài tập con portable: biên dịch cùng runtime, chạy script thật
"$saoc" native-build "$here/tests/jsmod/view/views" --out="$work/kt" --emit=compose --package=dev.saola.gate
"$saoc" ts-kotlin "$here/tests/jsmod" "$here/tests/jsmod/core.ts" --out "$work/kt" --package dev.saola.gate
cat > "$work/kt/JsmodGate.kt" <<K
package dev.saola.gate

import dev.saola.saolanative.*
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class JsmodGate {
    @Test fun view() = runBlocking {
        JSLoop.scope = this
        val m = DemoModel()
        m.__script.bind(
            mapOf<String, () -> SaolaValue>("items" to { m.items }, "label" to { SaolaValue(m.label) }),
            mapOf<String, (SaolaValue) -> Unit>("items" to { v: SaolaValue -> m.items = v }, "label" to { v: SaolaValue -> m.label = saolaText(v) }),
        )
        JSBridge.call(m.__script.ex("mounted"), emptyList())
        JSBridge.call(m.__script.ex("add"), emptyList())
        assertEquals("Tổng: 6", m.label) // [1, 2] + 1 + 2
        assertEquals("Tổng: 3", saolaText(JSBridge.call(JSM_views_lib.ex("total"), listOf(SaolaValue.Arr(listOf(SaolaValue(1.0), SaolaValue(2.0)))))))
    }

    private fun show(v: JSVal) = JS2.str(JS2.callMethod(JS2.global("JSON"), "stringify", listOf(v)))

    @Test fun run() = runBlocking {
        JSLoop.scope = this
        JSM_core.load()
        val out = listOf(
            show(JS2.call(JSM_core.g_run, listOf())),
            show(JS2.await(JS2.call(JSM_core.g_runAsync, listOf()))),
            show(JS2.await(JS2.call(JSM_core.g_asyncFinally, listOf()))),
        )
        java.io.File("$work/kotlin.out").writeText(out.joinToString("") { it + "\n" })
    }
}
K
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home}"
gradle="${GRADLE:-$(command -v gradle || ls -d "$HOME"/.gradle/wrapper/dists/gradle-9*-bin/*/*/bin/gradle | tail -1)}"
(cd "$eco/saola-native/kotlin" && "$gradle" --offline -q :saolanative:testDebugUnitTest --tests dev.saola.gate.JsmodGate --rerun -PsaolaGateSrc="$work/kt" > "$work/kotlin.log" 2>&1) \
    || { grep -E "^e:|FAILED|Exception|Test " "$work/kotlin.log" | head -40; echo "Kotlin không chạy được ($work/kotlin.log)"; exit 1; }

pretty() { python3 -I -c "
import json,sys
for l in open(sys.argv[1]): print(json.dumps(json.loads(l),indent=1,sort_keys=False,ensure_ascii=False))" "$1"; }
ok=1
for target in swift kotlin; do
    if diff <(pretty "$work/$target.out") <(pretty "$work/node.out"); then echo "jsmod $target: khớp Node"; else echo "jsmod $target: LỆCH Node ($work)"; ok=0; fi
done
[ "$ok" = 1 ]

// Cổng biểu thức Jinja: hạ từng biểu thức bằng `rust-saoc jinja-js`, chạy JS kết quả bằng Node và so với giá trị mong đợi của Jinja (bảng viết tay
// theo ngữ nghĩa Jinja/Python; chưa có oracle Jinja2/MiniJinja thật — cần cài thư viện). `ERROR` = phải bị từ chối.
import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
const bin = process.argv[2];
const rows = readFileSync(new URL('./fixtures/jinja-expr.tsv', import.meta.url), 'utf8').split('\n').filter(Boolean).map((l) => l.split('\t'));
const out = execFileSync(bin, ['jinja-js'], { input: rows.map((r) => r[0]).join('\n') + '\n' }).toString().split('\n');
// hợp đồng của helper chạy ở client (phép `in` với kiểu chưa biết lúc biên dịch): mảng/chuỗi → includes, đối tượng → khoá
const App = { Helper: { contains: (c, x) => (Array.isArray(c) || typeof c === 'string' ? c.includes(x) : c != null && typeof c === 'object' ? Object.hasOwn(c, x) : false) } };
let bad = 0;
rows.forEach(([expr, ctx, want], i) => {
  const js = out[i];
  if (want === 'ERROR') {
    if (!js.startsWith('ERROR')) { console.log(`❌ jinja-expr: \`${expr}\` phải bị từ chối nhưng ra ${js}`); bad++; }
    return;
  }
  if (js.startsWith('ERROR')) { console.log(`❌ jinja-expr: \`${expr}\` bị từ chối: ${js}`); bad++; return; }
  const c = JSON.parse(ctx);
  let got;
  try { got = JSON.stringify(new Function('App', ...Object.keys(c), `return (${js});`)(App, ...Object.values(c))); } catch (e) { got = `throw ${e.message}`; }
  if (got !== want) { console.log(`❌ jinja-expr: \`${expr}\` → ${js} cho ${got}, Jinja cho ${want}`); bad++; }
});
if (bad) process.exit(1);
console.log(`✅ jinja-expr: ${rows.length} biểu thức Jinja chạy ra đúng giá trị (hạ sang JS, thực thi bằng Node)`);

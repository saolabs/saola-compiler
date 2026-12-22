#!/usr/bin/env node
/**
 * Lớp 3 của chuẩn hoá khoảng trắng: KIỂM BỐ CỤC bằng trình duyệt thật.
 *
 * Với một tệp .sao và CSS của dự án: dựng HTML tĩnh theo quy tắc khoảng trắng của PHP (tham chiếu) và theo bản chuẩn hoá,
 * nạp cả hai vào Chrome cùng CSS, ở nhiều độ rộng cửa sổ, rồi so: số phần tử, `getBoundingClientRect()` từng phần tử
 * (dung sai 0.5px) và `innerText`. Khác ⇒ chuẩn hoá làm đổi hiển thị.
 *
 * Dùng: node tools/verify_layout.mjs <tệp.sao> [--css a.css]... [--blind] [--branch N]
 *   --blind : compiler KHÔNG được thấy CSS (kiểm chứng ngược: phải đỏ ở các ca CSS đổi display/white-space).
 * Cần: Playwright (mượn từ saola/node_modules) + Google Chrome.
 */
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';

const args = process.argv.slice(2);
const file = args[0];
const css = []; let blind = false; let branch = '0';
for (let i = 1; i < args.length; i++) {
  if (args[i] === '--css') css.push(args[++i]);
  else if (args[i] === '--blind') blind = true;
  else if (args[i] === '--branch') branch = args[++i];
}
const here = path.dirname(new URL(import.meta.url).pathname);
const bin = path.join(here, '..', '..', '.cargo-target', 'debug', 'rust-saoc');
const root = path.join(here, '..', '..');
const require = createRequire(path.join(root, 'saola', 'package.json'));
const { chromium } = require('playwright');

const run = (extra) => execFileSync(bin, ['view-html', file, '--branch', branch, ...extra], { encoding: 'utf8' });
const reference = run([]);
const condensed = run(['--html-whitespace', ...(blind ? ['--assume-no-css'] : css.flatMap((c) => ['--css', c]))]);
const cssText = css.map((c) => readFileSync(c, 'utf8')).join('\n');

const browser = await chromium.launch({ channel: 'chrome' });
const page = await browser.newPage();
const measure = async (html, width) => {
  await page.setViewportSize({ width, height: 900 });
  await page.setContent(`<!doctype html><meta charset="utf-8"><style>${cssText}</style><div id="root">${html}</div>`);
  return page.evaluate(() => {
    const root = document.getElementById('root');
    const els = [...root.querySelectorAll('*')].map((e) => {
      const r = e.getBoundingClientRect();
      return { tag: e.tagName.toLowerCase(), cls: e.className, x: r.x, y: r.y, w: r.width, h: r.height };
    });
    return { els, text: root.innerText };
  });
};

const problems = [];
for (const width of [375, 768, 1280]) {
  const a = await measure(reference, width);
  const b = await measure(condensed, width);
  if (a.els.length !== b.els.length) { problems.push(`@${width}: số phần tử ${a.els.length} ≠ ${b.els.length}`); continue; }
  if (a.text.replace(/\s+/g, ' ').trim() !== b.text.replace(/\s+/g, ' ').trim() && !a.text.includes('\n\n')) {
    problems.push(`@${width}: innerText khác`);
  }
  a.els.forEach((ea, i) => {
    const eb = b.els[i];
    const d = Math.max(Math.abs(ea.x - eb.x), Math.abs(ea.y - eb.y), Math.abs(ea.w - eb.w), Math.abs(ea.h - eb.h));
    if (d > 0.5 && problems.length < 6) problems.push(`@${width}: <${ea.tag}${ea.cls ? '.' + ea.cls : ''}> #${i} lệch ${d.toFixed(1)}px (x ${ea.x.toFixed(1)}→${eb.x.toFixed(1)}, y ${ea.y.toFixed(1)}→${eb.y.toFixed(1)})`);
  });
}
await browser.close();
const name = path.basename(file);
if (problems.length === 0) { console.log(`✅ ${name}: bố cục giống hệt ở 3 độ rộng`); process.exit(0); }
console.log(`❌ ${name}:\n   ${problems.join('\n   ')}`);
process.exit(1);

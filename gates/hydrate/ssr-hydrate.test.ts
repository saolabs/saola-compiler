/**
 * Cổng HYDRATE của SSR Jinja: HTML do MiniJinja render (`../fixtures/ssr/*.expected.html`) được client THẬT hydrate bằng JS do compiler Rust
 * biên dịch (`.tmp/*.js`, do `gates/hydrate.sh` sinh) — client phải CLAIM DOM của server: không dựng lại, không nhân đôi, không đổi chữ.
 */
import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { cleanup, hydrateCase } from './common';

// đường dẫn do `gates/hydrate.sh` truyền (import.meta.url của vite là `/@fs/…`, không dùng được cho fs)
const dir = process.env.SSR_DIR!;
const tmp = process.env.SSR_TMP!;
const stems = readdirSync(dir).filter((f) => f.endsWith('.sao')).map((f) => f.slice(0, -4));

describe('SSR Jinja → hydrate bằng client thật', () => {
    afterEach(cleanup);

    for (const stem of stems.filter((s) => existsSync(join(dir, `${s}.ctx.json`)))) {
        it(`${stem}: claim DOM của server, không nhân đôi`, async () => {
            const ctx = JSON.parse(readFileSync(join(dir, `${stem}.ctx.json`), 'utf8'));
            const { __VIEW_ID__: viewId, __component__, __layout__, ...data } = ctx;
            const registry: Record<string, any> = {};
            for (const s of stems) {
                const mod = await import(/* @vite-ignore */ join(tmp, `${s}.js`));
                registry[s] = (...a: any[]) => mod.default(...a);
            }
            const html = readFileSync(join(dir, `${stem}.expected.html`), 'utf8');
            await hydrateCase({ html, stem, viewId, data, registry, systemData: { __component__: __component__ ?? '', __layout__: __layout__ ?? '' } });
        });
    }
});

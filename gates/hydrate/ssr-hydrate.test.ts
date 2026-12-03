/**
 * Cổng HYDRATE của SSR Jinja: HTML do MiniJinja render (`../fixtures/ssr/*.expected.html`) được client THẬT hydrate bằng JS do compiler Rust
 * biên dịch (`.tmp/*.js`, do `gates/hydrate.sh` sinh) — client phải CLAIM DOM của server: không dựng lại, không nhân đôi, không đổi chữ.
 */
import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { View } from '../../../client/src/core/view/View';
import { ViewManager } from '../../../client/src/core/view/ViewManager';
import { app } from '../../../client/src/core/helpers/app';
import { HelperService } from '../../../client/src/core/services/HelperService';
import MarkerRegistry from '../../../client/src/core/services/MarkerRegistry';
import BlockManager from '../../../client/src/core/services/BlockManager';
import { StoreService } from '../../../client/src/core/services/StoreService';

void View;
if (!app.has('Registry')) app.instance('Registry', MarkerRegistry);
if (!app.has('Helper')) app.instance('Helper', new HelperService(app() as any));

// đường dẫn do `gates/hydrate.sh` truyền (import.meta.url của vite là `/@fs/…`, không dùng được cho fs)
const dir = process.env.SSR_DIR!;
const tmp = process.env.SSR_TMP!;
const stems = readdirSync(dir).filter((f) => f.endsWith('.sao')).map((f) => f.slice(0, -4));

describe('SSR Jinja → hydrate bằng client thật', () => {
    afterEach(() => {
        BlockManager.destroy();
        StoreService.instance('ViewManager').clear();
        document.body.innerHTML = '';
        vi.restoreAllMocks();
    });

    for (const stem of stems.filter((s) => existsSync(join(dir, `${s}.ctx.json`)))) {
        it(`${stem}: claim DOM của server, không nhân đôi`, async () => {
            const ctx = JSON.parse(readFileSync(join(dir, `${stem}.ctx.json`), 'utf8'));
            const { __VIEW_ID__: viewId, __component__, __layout__, ...data } = ctx;
            const registry: Record<string, any> = {};
            for (const s of stems) {
                const mod = await import(/* @vite-ignore */ join(tmp, `${s}.js`));
                registry[s] = (...a: any[]) => mod.default(...a);
            }
            const container = document.createElement('div');
            container.innerHTML = readFileSync(join(dir, `${stem}.expected.html`), 'utf8');
            document.body.appendChild(container);

            const warnings: string[] = [];
            vi.spyOn(console, 'warn').mockImplementation((...a) => void warnings.push(a.join(' ')));
            vi.spyOn(console, 'error').mockImplementation((...a) => void warnings.push(a.join(' ')));

            const vm = new ViewManager(app() as any);
            vm.setApp(app() as any);
            (app() as any).set('View', vm);
            vm.init({ container, registry, systemData: { __component__: __component__ ?? '', __layout__: __layout__ ?? '' } });

            const before = [...container.querySelectorAll('*')];
            // phần tử NẰM TRONG cặp marker `output` (`{!! !!}`) do client dựng lại từ chuỗi HTML nên không giữ node cũ — hợp lệ; mọi phần tử khác phải giữ
            const insideOutput = (el: Element) => {
                for (let n: Node | null = el.previousSibling; n; n = n.previousSibling) {
                    if (n.nodeType === 8 && /^s:o:.*-s$/.test((n as Comment).data)) return true;
                    if (n.nodeType === 8 && /^s:o:.*-e$/.test((n as Comment).data)) return false;
                }
                return false;
            };
            // thuộc tính của từng phần tử (class so theo TẬP token): hydrate không được làm đổi chúng — SSR và client phải đồng ý về class/thuộc tính
            // thuộc tính boolean: `disabled`, `disabled=""`, `disabled="true"` cùng nghĩa (client ghi `true` cho thuộc tính tĩnh không giá trị)
            const bool = new Set(['disabled', 'checked', 'readonly', 'required', 'hidden', 'selected', 'multiple', 'autofocus']);
            const attrs = (el: Element) => [...el.attributes].map((a) => (bool.has(a.name) ? `${a.name}=∅` : a.name === 'class' ? `class=${[...el.classList].sort().join(' ')}` : `${a.name}=${a.value}`)).sort().join('|');
            const snapshot = new Map(before.map((el) => [el, attrs(el)]));
            const raw = new Set(before.filter(insideOutput)); // tính TRƯỚC khi hydrate (sau đó node bị thay không còn anh em)
            const text = container.textContent;
            const result = await vm.hydrateView(stem, { __SSR_VIEW_ID__: viewId, ...data });
            await new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r())));

            expect(result).not.toBeNull();
            expect(warnings).toEqual([]);
            const after = [...container.querySelectorAll('*')];
            expect(after.length, `sau hydrate: ${container.innerHTML}`).toBe(before.length);
            expect(before.filter((el) => !el.isConnected && !raw.has(el)).map((el) => el.outerHTML), "node của server bị thay").toEqual([]);
            expect(container.textContent).toBe(text);
            const changed = before.filter((el) => el.isConnected && attrs(el) !== snapshot.get(el)).map((el) => `${snapshot.get(el)} → ${attrs(el)}`);
            expect(changed, 'thuộc tính/class đổi sau hydrate').toEqual([]);
        });
    }
});

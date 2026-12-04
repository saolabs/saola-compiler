/** Phần dùng chung của hai cổng hydrate: nạp HTML SSR vào jsdom, để client THẬT hydrate, rồi so DOM trước/sau. */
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

export function cleanup() {
    BlockManager.destroy();
    StoreService.instance('ViewManager').clear();
    document.body.innerHTML = '';
    vi.restoreAllMocks();
}

export async function hydrateCase(opts: { html: string; stem: string; viewId: string; data: Record<string, any>; registry: Record<string, any>; systemData: Record<string, any> }) {
    const { html, stem, viewId, data, registry, systemData } = opts;
            const container = document.createElement('div');
            container.innerHTML = html;
            document.body.appendChild(container);

            const warnings: string[] = [];
            vi.spyOn(console, 'warn').mockImplementation((...a) => void warnings.push(a.join(' ')));
            vi.spyOn(console, 'error').mockImplementation((...a) => void warnings.push(a.join(' ')));

            const vm = new ViewManager(app() as any);
            vm.setApp(app() as any);
            (app() as any).set('View', vm);
            vm.init({ container, registry, systemData });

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

            expect(warnings).toEqual([]);
            expect(result).not.toBeNull();
            const after = [...container.querySelectorAll('*')];
            expect(after.length, `sau hydrate: ${container.innerHTML}`).toBe(before.length);
            expect(before.filter((el) => !el.isConnected && !raw.has(el)).map((el) => el.outerHTML), "node của server bị thay").toEqual([]);
            expect(container.textContent).toBe(text);
            const changed = before.filter((el) => el.isConnected && attrs(el) !== snapshot.get(el)).map((el) => `${snapshot.get(el)} → ${attrs(el)}`);
            expect(changed, 'thuộc tính/class đổi sau hydrate').toEqual([]);
}

/** Chữ do CLIENT tự dựng (CSR, container rỗng, cùng dữ liệu) — để so với chữ SSR: hydrate chỉ "claim" nên không tự phát hiện server/client tính khác nhau. */
export async function csrText(opts: { stem: string; viewId: string; data: Record<string, any>; registry: Record<string, any>; systemData: Record<string, any> }): Promise<string> {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const vm = new ViewManager(app() as any);
    vm.setApp(app() as any);
    (app() as any).set('View', vm);
    vm.init({ container, registry: opts.registry, systemData: opts.systemData });
    await vm.mountView(opts.stem, opts.data);
    await new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r())));
    const text = container.textContent ?? '';
    BlockManager.destroy();
    StoreService.instance('ViewManager').clear();
    container.remove();
    return text;
}

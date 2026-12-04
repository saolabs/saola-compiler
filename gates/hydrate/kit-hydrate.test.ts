/**
 * Cổng HYDRATE với HTML do SAOLA-KIT render: `saola-kit/tests/ssr_page.rs` (SSR_DUMP) ghi phần `#app` mà người dùng thật nhận (layout + trang +
 * component, helper server của kit), rồi client THẬT hydrate bằng JS do compiler biên dịch từ cùng các tệp `.sao`. Ngoài việc không nhân đôi DOM,
 * cổng này so helper phía client (`text/sprintf/json_encode/count` có sẵn) với helper phía server của kit: chữ trước/sau hydrate phải trùng.
 * Helper riêng của app (`site_*`, `route`) do test cấp bản tương đương với `SsrSite`/route của test kit.
 */
import { readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { app } from '../../../client/src/core/helpers/app';
import { cleanup, csrText, hydrateCase } from './common';

const kit = process.env.KIT_DIR!;
const tmp = process.env.KIT_JS!;

describe.skipIf(!kit || !existsSync(join(kit ?? '', 'landing.html')))('saola-kit SSR → hydrate bằng client thật', () => {
    afterEach(cleanup);

    it('landing (layout + trang + component): claim DOM, chữ trùng helper server', async () => {
        const meta = JSON.parse(readFileSync(join(kit, 'landing.json'), 'utf8'));
        const html = readFileSync(join(kit, 'landing.html'), 'utf8');
        const helper: any = app('Helper');
        helper.initTranslations({ locale: meta.locale, fallbackLocale: 'en', catalogs: { [meta.locale]: { revision: 1, messages: meta.messages } } });
        // helper của ứng dụng (phía server là `SsrSite` + route index trong test kit)
        helper.site_url = (slug: string) => `https://site.test/${meta.locale}/${slug}`;
        helper.site_app_url = (path = '/') => `https://app.site.test${path}`;
        helper.site_locale = () => meta.locale;
        // `route(name)` biên dịch thành `App.Router.getURL(name)`
        app.instance('Router', { getURL: (name: string) => (name === 'web.home' ? 'http://app.test/trang-chu' : '#') });
        const registry: Record<string, any> = {};
        for (const s of ['layout', 'badge', 'landing']) {
            const mod = await import(/* @vite-ignore */ join(tmp, `${s}.js`));
            registry[s] = (...a: any[]) => mod.default(...a);
        }
        const systemData = { __component__: '', __layout__: '' };
        // chữ SSR (do kit) phải bằng chữ CSR (do client tự tính): bắt lệch giữa helper server và client
        const norm = (t: string) => t.replace(/\s+/g, ' ').trim();
        const ssr = document.createElement('div');
        ssr.innerHTML = html;
        const clientText = await csrText({ stem: 'landing', viewId: meta.viewId, data: meta.data, registry, systemData });
        expect(norm(clientText)).toBe(norm(ssr.textContent ?? ''));
        await hydrateCase({ html, stem: 'landing', viewId: meta.viewId, data: meta.data, registry, systemData });
    });
});

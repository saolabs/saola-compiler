// Chạy từ thư mục `client/` (để vitest và jsdom thuộc về nó): `npx vitest run --config ../saola-compiler/gates/hydrate/vitest.config.ts`.
// JS biên dịch của fixture import '@saolabs/client' — trỏ vào CHÍNH mã nguồn client, như `client/vitest.config.ts`.
// (không import `vitest/config`: tệp nằm ngoài client/ nên không resolve được; object thuần là đủ)
export default {
    root: new URL('.', import.meta.url).pathname,
    resolve: { alias: { '@saolabs/client': new URL('../../../client/index.ts', import.meta.url).pathname } },
    server: { fs: { strict: false } },
    test: { environment: 'jsdom', globals: true, include: ['*.test.ts'] },
};

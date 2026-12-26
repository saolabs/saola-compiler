import greet, { twice, Counter, Loud, VERSION } from './lib.ts';
import * as lib from './lib.ts';
import { twice as relayed, version, hit, count } from './relay.ts';

const PREFIX = 'p-';
let counter = 0;
function bump() { return ++counter; }

function classify(n: number): string {
    switch (true) {
        case n < 0: return 'neg';
        case n === 0: return 'zero';
        default: return 'pos';
    }
}

function sw(x: any) {
    const out: string[] = [];
    switch (x) {
        case 1: out.push('one');
        case 2: out.push('two'); break;
        case 'a': { out.push('a'); break; }
        default: out.push('other');
    }
    return out.join(',');
}

function fmt(n: number) {
    const s = String(Math.round(n * 100) / 100);
    return s.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

function money(v: any) {
    const n = Number(v);
    if (!isFinite(n)) return '—';
    return n.toLocaleString('en-US') + ' đ';
}

function tryit(f: () => any) {
    try { return { ok: f() }; } catch (e: any) { return { err: e.name === 'SyntaxError' ? 'syntax' : e.message, name: e.name }; } finally { counter += 100; }
}

function loops() {
    const out: any[] = [];
    for (let i = 0; i < 5; i++) { if (i === 1) continue; if (i === 4) break; out.push(i); }
    let w = 0; while (w < 3) { w++; }
    let d = 0; do { d += 2; } while (d < 5);
    for (const [k, v] of Object.entries({ a: 1, b: 2 })) out.push(k + v);
    for (const k in { x: 1, y: 2 }) out.push(k);
    for (const ch of 'héy') out.push(ch);
    outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { if (j === 2) continue outer; if (i === 2) break outer; out.push(`${i}${j}`); } }
    return { out, w, d };
}

function destruct() {
    const { a, b: { c = 5, ...restB }, ...rest } = { a: 1, b: { d: 4, e: 6 }, f: 7, g: 8 } as any;
    const [x, , y = 9, ...zs] = [1, 2, undefined, 4, 5];
    let p = 1, q = 2;
    [p, q] = [q, p];
    const fn = ({ n, m = 10 }: any, [first]: any) => n + m + first;
    return { a, c, restB, rest, x, y, zs, p, q, r: fn({ n: 1 }, [100]) };
}

function closures() {
    const adders = [1, 2, 3].map(n => (x: number) => x + n);
    const compose = (...fs: Function[]) => (v: any) => fs.reduceRight((acc, f) => f(acc), v);
    let count = 0;
    const inc = () => ++count;
    inc(); inc();
    function Outer() { return function inner(this: any) { return typeof this; }; }
    return { sums: adders.map(f => f(10)), c: compose((v: number) => v + 1, (v: number) => v * 2)(5), count, ty: Outer()() };
}

function objects() {
    const key = 'dyn';
    const o: any = { a: 1, [key]: 2, 'quoted-key': 3, nested: { arr: [1, 2, { z: 1 }] }, m() { return this.a + 1; }, get g() { return this.a * 10; } };
    const copy = { ...o, a: 99, extra: true };
    delete copy.nested;
    const opt = o?.nested?.arr?.[2]?.z ?? 'none';
    const none = (undefined as any)?.x?.y ?? 'none';
    const called = o.missing?.() ?? 'nocall';
    o.a += 5; o.cnt ??= 7; o.cnt ||= 8; o.a &&= 3;
    return { o: JSON.parse(JSON.stringify(o)), m: o.m(), g: o.g, copy: JSON.parse(JSON.stringify(copy)), opt, none, called, has: 'a' in o, keys: Object.keys(o) };
}

function classes() {
    const c = new Counter('x').inc().inc(5);
    c.value += 10;
    const l = new Loud('abc').inc(2) as Loud;
    return { v: c.value, label: c.label, created: Counter.created, l: l.describe(), inst: l instanceof Counter, str: JSON.stringify(c), kinds: [Counter.make().label, lib.twice(4), greet('z'), VERSION, twice(21)] };
}

function strings() {
    const s = '  Hello, World  ';
    return {
        trim: s.trim(), up: s.toUpperCase(), parts: s.trim().split(', '), idx: s.indexOf('World'), sl: s.slice(2, 7), pad: '7'.padStart(3, '0'),
        tpl: `${1 + 1}-${'a'}-${[1, 2]}-${{}}-${null}-${undefined}`, rep: 'a-b-c'.replaceAll('-', '+'), inc: s.includes('lo'), at: 'abc'.charAt(1),
        cmp: ['b', 'a', 'C'].sort(), cmp2: ['b', 'a', 'C'].sort((x, y) => x.localeCompare(y)), num: [10, 9, 1].sort(), num2: [10, 9, 1].sort((a, b) => a - b),
        re: 'k1=v1;k2=v2'.match(/(\w+)=(\w+)/g), re2: /(\d+)-(\d+)/.exec('10-20')?.slice(1), emp: ''.split(','),
    };
}

function operators() {
    return {
        a: '5' + 3, b: '5' - 3, c: 5 / 0, d: -5 % 3, e: 2 ** 10, f: 1 / 3, g: 0.1 + 0.2, h: 7 >> 1, i: -7 >>> 28, j: 5 & 3, k: 5 | 3, l: 5 ^ 3, m: ~5,
        eq1: null == undefined, eq2: null === undefined, eq3: '1' == 1, eq4: NaN == NaN, eq5: [] + [], eq6: typeof null, eq7: typeof undefined, eq8: typeof (() => 1),
        t1: !!'', t2: !!'0', t3: !![], t4: !!0, t5: 0 || 'x', t6: 0 ?? 'x', t7: '' && 'y', t8: 1 && 2,
        inc: (() => { let i = 1; const a = i++; const b = ++i; return [a, b, i]; })(),
        cond: 1 > 0 ? 'y' : 'n', cmp: '10' < '9', cmp2: 10 < 9, cmp3: '10' < 9,
        num: [Number('12px'), Number(''), Number(' 7 '), Number(true), Number(null), Number(undefined), parseInt('12px'), parseFloat('3.5e2x'), (12.345).toFixed(1), (0.000001234).toString(), (1e21).toString()],
    };
}

function arrays() {
    const a = [5, 3, 8, 1];
    return {
        map: a.map((x, i) => x * i), filter: a.filter(x => x > 2), reduce: a.reduce((s, x) => s + x, 0), find: a.find(x => x > 5), fi: a.findIndex(x => x === 8),
        some: a.some(x => x > 7), every: a.every(x => x > 0), flat: [[1], [2, [3]]].flat(), fm: a.flatMap(x => [x, x]), sl: a.slice(1, -1), sp: (() => { const b = [...a]; b.splice(1, 2, 9, 9, 9); return b; })(),
        rev: [...a].reverse(), join: a.join('|'), inc: a.includes(3), idx: a.indexOf(8), len: a.length, from: Array.from({ length: 3 }, (_, i) => i * i), isA: Array.isArray(a), of: Array.of(1, 2),
        sort: [...a].sort((x, y) => y - x), spread: [...a, ...'ab'], hole: [1, , 3].length, set: [...new Set([1, 1, 2])], map2: [...new Map([[1, 'a'], [2, 'b']])],
    };
}

function misc() {
    const d = new Date(Date.UTC(2024, 0, 31, 12, 30, 45));
    d.setUTCMonth(1);
    return {
        date: d.toISOString(), json: JSON.stringify({ u: undefined, f() { }, n: null, d: new Date(0), nan: NaN, nested: [undefined, () => 1] }),
        json2: JSON.stringify({ a: [1, { b: 2 }] }, null, 2), parse: JSON.parse('{"a":[1,2,{"b":null}],"c":"\\u00e9"}'), math: [Math.max(1, 5, 3), Math.min(), Math.floor(-1.5), Math.round(2.5), Math.round(-2.5), Math.abs(-3), Math.sqrt(16)],
        uri: encodeURIComponent('a b&c/é'), obj: Object.assign({}, { a: 1 }, { b: 2 }), fe: Object.fromEntries([['k', 1]]), frozen: Object.isFrozen(Object.freeze({})),
    };
}

enum Kind { A, B = 5, C, D = 'd' }

class Box {
    items: number[] = [];
    constructor(public name: string, readonly size = 2) {}
    fill() { [1, 2, 3].forEach(x => this.items.push(x * this.size)); return this; }
    get total() { return this.items.reduce((s, x) => s + x, 0); }
}

function extra() {
    const log: any[] = [];
    log.push(Kind.A, Kind.B, Kind.C, Kind.D, Kind[0], Kind[6]);
    found: { if (log.length) break found; log.push('unreachable'); }
    const fact = function f(n: number): number { return n <= 1 ? 1 : n * f(n - 1); };
    log.push(fact(5));
    let hidden = 1;
    const o = { get v() { return hidden; }, set v(x: number) { hidden = x * 2; } };
    o.v = 5; o.v += 1;
    log.push(o.v, hidden);
    const b = new Box('b').fill();
    log.push(b.name, b.size, b.total);
    const m: any = { k: 1 };
    m['k'] += 2; m['k']++; --m.k; m.z ||= 'z'; m.k &&= m.k * 10;
    log.push(m.k, m.z);
    log.push('a1b22'.replace(/\d+/g, d => `[${d.length}]`), 'x$y'.replace('$', '$$'), '2024-05-06'.replace(/(\d+)-(\d+)-(\d+)/, '$3/$2/$1'));
    function early() { try { return 'try'; } finally { log.push('finally'); } }
    log.push(early());
    for (let i = 0; i < 4; i++) { switch (i) { case 1: continue; case 3: break; default: log.push('i' + i); } }
    try { (null as any).go(); } catch ({ name }: any) { log.push(name); }
    return log;
}

async function extraAsync() {
    const yes = async (v: any) => v;
    const r: any[] = [true && await yes('and'), null ?? await yes('nullish'), 0 || await yes('or')];
    let n = 0;
    while (n < 3) { n += await yes(1); }
    for (const x of [1, 2]) r.push(await yes(x * n));
    const box = { base: 10, async add(v: number) { const inner = async () => this.base + await yes(v); return inner(); } };
    r.push(await box.add(5));
    try { await yes(1); throw new RangeError('deep'); } catch (e: any) { r.push(e instanceof RangeError, e.message, e instanceof Error); }
    return r;
}

function webData() {
    const params = new URLSearchParams('?q=a+b&q=2&x=%C4%91');
    params.append('s', 'hai từ & dấu');
    params.set('q', 'một');
    params.delete('x');
    const form = new FormData();
    form.append('a', '1');
    form.append('a', '2');
    form.set('b', '3');
    const seen: any[] = [];
    form.forEach((v, k) => seen.push(k + '=' + v));
    return [
        params.toString(), params.get('q'), params.getAll('q'), params.has('x'), params.get('none'),
        new URLSearchParams([['k', 'v w'], ['k', '*-._~!']]).toString(), new URLSearchParams({ n: 'x/y' }).toString(),
        form.get('a'), form.has('b'), seen, form instanceof FormData,
    ];
}

function builtins() {
    const d = /(?<y>\d{4})-(?<m>\d\d)/;
    const a = [1, 2, 3, 4, 5];
    const cut = a.splice(-2, 1, 9, 8);
    const seen: any[] = [];
    new Map([['a', 1], ['b', 2]]).forEach((v, k) => seen.push(k + v));
    new Set([3, 3, 4]).forEach(v => seen.push(v));
    return {
        groups: '2024-05'.match(d)?.groups, named: '2024-05'.replace(d, '$<m>/$<y>'), split: 'a,b;c'.split(/([,;])/), cls: /[[a]+/.exec('x[a[')?.[0],
        a, cut, seen, num: [(255).toString(2), (255).toString(16), (123.456).toPrecision(4), (0.00001234).toPrecision(2), (-1.5).toFixed(0), 1e-7 + '', 100 / 3],
        intl: [(1234567.5).toLocaleString('vi-VN'), (0.25).toLocaleString('en-US', { style: 'percent' }), (5).toLocaleString('en-US', { minimumFractionDigits: 2 })],
        order: Object.keys({ b: 1, 10: 2, 2: 3, a: 4 }), json: JSON.stringify({ a: 1, b: 2, c: { a: 3, d: 4 } }, ['a', 'c']),
        str: ['  x  '.trimStart(), '  x  '.trimEnd(), 'ab'.padEnd(5, '12'), 'abc'.at(-1), 'abcabc'.lastIndexOf('b'), 'héllo'.substring(3, 1), 'AB'.charCodeAt(1), String.fromCharCode(72, 105), 'ab'.repeat(3), 'Đà Nẵng'.normalize('NFD').length],
        arr: [a.findLast(x => x > 2), a.findLastIndex(x => x > 100), a.indexOf(9), a.lastIndexOf(100), a.at(-1), [3, 1, 2].toSorted(), Array.from(new Set('aab')), [1, [2, [3, [4]]]].flat(2), Array(3).fill(0), a.reduceRight((s, x) => s + ',' + x, '')],
        time: [new Date('2024-03-05T10:20:30.400Z').getTime(), new Date(Date.UTC(2024, 11, 31, 23, 0)).getUTCDay(), new Date(2024, 0, 31).getMonth()],
        web: webData(),
        codec: [btoa('saola'), atob('c2FvbGE='), decodeURIComponent('a%20b%2Fc'), encodeURI('a b/c?d=é'), Math.hypot(3, 4), Math.sign(-2), Math.cbrt(27), 2 ** -1, -7 % -3, ~~'3.9'],
    };
}

async function timers() {
    const out: any[] = [];
    const t = setTimeout(() => out.push('cancelled'), 1);
    clearTimeout(t);
    const slow = new Promise(res => setTimeout(() => res('slow'), 15));
    const fast = new Promise(res => setTimeout(() => res('fast'), 2));
    out.push(await Promise.race([slow, fast]), await Promise.any([Promise.reject(1), slow]));
    let n = 0;
    await new Promise<void>(res => { const id = setInterval(() => { if (++n === 3) { clearInterval(id); res(); } }, 1); });
    queueMicrotask(() => out.push('micro'));
    out.push(n);
    await null;
    return out;
}

export function run() {
    const out: Record<string, any> = {};
    out.pure = { twice: twice(4), bump: [bump(), bump()], classify: [classify(-1), classify(0), classify(3)], sw: [sw(1), sw(2), sw('a'), sw(9)], fmt: fmt(1234567.891), money: money('1234567'), m2: money('x') };
    out.tries = [tryit(() => 1), tryit(() => { throw new Error('boom'); }), tryit(() => (null as any).x), tryit(() => { throw new TypeError('tt'); }), tryit(() => JSON.parse('{bad')), counter];
    out.loops = loops();
    out.destruct = destruct();
    out.closures = closures();
    out.objects = objects();
    out.classes = classes();
    out.strings = strings();
    out.operators = operators();
    out.arrays = arrays();
    out.misc = misc();
    out.relay = [relayed(5), version, hit(), hit(), count];
    out.prefix = PREFIX;
    out.extra = extra();
    out.builtins = builtins();
    return out;
}

export async function runAsync() {
    const log: any[] = [];
    const sleep = (ms: number, v: any) => new Promise(res => setTimeout(() => res(v), ms));
    log.push(await sleep(5, 'a'));
    const [x, y] = await Promise.all([sleep(10, 1), sleep(1, 2)]);
    log.push(x, y);
    try { await Promise.reject(new Error('rej')); } catch (e: any) { log.push('caught ' + e.message); }
    const r = await Promise.allSettled([Promise.resolve(1), Promise.reject('no')]);
    log.push(r.map(s => s.status));
    const order: string[] = [];
    const p = (async () => { order.push('start'); await null; order.push('after-await'); return 'done'; })();
    order.push('sync');
    log.push(await p, order);
    const chain = await Promise.resolve(1).then(v => v + 1).then(v => { throw new Error('x' + v); }).catch(e => e.message).finally(() => order.push('fin'));
    log.push(chain);
    log.push(await extraAsync());
    log.push(await timers());
    class Svc { n = 0; async load() { this.n++; await sleep(1, 0); this.n++; return this.n; } }
    const s = new Svc();
    const pr = s.load();
    log.push(s.n);
    log.push(await pr);
    return log;
}

export async function asyncFinally(): Promise<string> {
    const log: string[] = [];
    const tick = async (s: string) => { await Promise.resolve(); log.push(s); };
    try { await tick('a'); throw new Error('x'); } catch (e) { log.push('c'); } finally { await tick('f'); log.push('g'); }
    try { await tick('b'); } finally { await tick('h'); }
    let caught = '';
    try { try { throw new Error('inner'); } finally { await tick('i'); } } catch (e) { caught = (e as Error).message; }
    return log.join(',') + '|' + caught;
}

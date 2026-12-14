export const VERSION = '1.2.3';
export function twice(n: number): number { return n * 2; }
export default function greet(name: string) { return `hi ${name}`; }
export class Counter {
    #n = 0;
    static created = 0;
    label: string;
    constructor(label = 'c') { this.label = label; Counter.created++; }
    inc(by = 1) { this.#n += by; return this; }
    get value() { return this.#n; }
    set value(v: number) { this.#n = v; }
    static make(label?: string) { return new Counter(label); }
}
export class Loud extends Counter {
    shout = 'HEY';
    constructor(label: string) { super(label.toUpperCase()); }
    inc(by = 1) { super.inc(by * 10); return this; }
    describe() { return `${this.label}:${this.value}:${this.shout}`; }
}

export function total(items: number[]): string {
    return `Tổng: ${items.reduce((s, x) => s + x, 0)}`;
}

export class Counter {
    value = 0;
    next(): number {
        return ++this.value;
    }
}

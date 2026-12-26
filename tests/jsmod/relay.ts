// Xuất lại tên nhập từ module khác và tên đổi (`g_<tên>` phải có ở module này); `count` vẫn theo `hits`.
import { twice, VERSION } from './lib.ts';
let hits = 0;
export function hit() { return ++hits; }
export { twice, VERSION as version, hits as count };

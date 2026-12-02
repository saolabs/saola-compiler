# Khác biệt CÓ CHỦ ĐÍCH với compiler PHP

Mỗi tệp `.sao` ở đây có `<tên>.sed`: phép biến đổi áp lên đầu ra của PHP để nó bằng đầu ra Rust.
Cổng khẳng định đầu ra Rust == PHP sau `sed` (khác biệt chỉ đúng như đã khai báo, không hơn) và báo nếu không còn khác PHP.

- `local-function-call`: hàm khai báo bằng `@const(f = (x) => …)` là biến cục bộ của view. PHP phát `App.Helper.f(3)` (gọi một helper không tồn tại); Rust gọi `f(3)`.
- `usestate-custom-setter-name`: trong `[v, changeV] = useState(0)` phần tử thứ hai LUÔN là setter, tên tuỳ ý (không bắt buộc `setX`). PHP chỉ nhận `^set[A-Z]`,
  coi `changeV` là state và viết lại lời gọi thành `setChangeV(…)` (hàm không tồn tại); Rust giữ `changeV(…)`.

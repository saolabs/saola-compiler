# Khác biệt CÓ CHỦ ĐÍCH với compiler PHP

Mỗi tệp `.sao` ở đây có `<tên>.sed`: phép biến đổi áp lên đầu ra của PHP để nó bằng đầu ra Rust.
Cổng khẳng định đầu ra Rust == PHP sau `sed` (khác biệt chỉ đúng như đã khai báo, không hơn) và báo nếu không còn khác PHP.

- `local-function-call`: hàm khai báo bằng `@const(f = (x) => …)` là biến cục bộ của view. PHP phát `App.Helper.f(3)` (gọi một helper không tồn tại); Rust gọi `f(3)`.
- `usestate-custom-setter-name`: trong `[v, changeV] = useState(0)` phần tử thứ hai LUÔN là setter, tên tuỳ ý (không bắt buộc `setX`). PHP chỉ nhận `^set[A-Z]`,
  coi `changeV` là state và viết lại lời gọi thành `setChangeV(…)` (hàm không tồn tại); Rust giữ `changeV(…)`.
- `setter-args-plain-calls`: lời gọi hàm/method trong đối số của setter là biểu thức bình thường (tính lúc bấm). PHP biến chúng thành descriptor làm GIÁ TRỊ
  (`setN({"handler":"Number","params":[… "@EVENT".target.value]})`) và còn đổi `items.slice(1)` thành `array_slice` (ánh xạ method JS → hàm PHP) — JS hỏng/sai nghĩa. Rust phát `setN(Number(event.target.value))`, `setList(items.slice(1))`.
- `vars-have-no-setter`: `@vars/@props` là biến dữ liệu, không có setter (typed hay không). PHP coi `setCount` là setter ngầm của biến và bọc hai lần
  (`setCount(setCount(count + 1))`); Rust coi đó là lời gọi method `setCount` của view (descriptor), tức không làm gì nếu view không định nghĩa nó.
- `access-params-lazy`: tham số descriptor dạng truy cập thuần (`a.b`, `row.id`, `field['k']`, `items[0]`) được tính LÚC BẤM (`() => …`), theo quyết định của tác giả 02/12.
  PHP đưa chúng vào dưới dạng GIÁ TRỊ lúc gắn (lỗi thời nếu dữ liệu đổi mà phần tử không vẽ lại). Hằng và `$event` không đổi.
- `foreach-statekeys-strings`: khoá phản ứng (stateKeys) của `@foreach(shareDlg['rows'] …)` chỉ gồm biến thật đọc (`shareDlg`). PHP quét bằng regex nên đếm cả tên thuộc tính/chữ
  trong chuỗi trùng tên state (`rows`) — thừa khoá làm vẽ lại không cần; Rust duyệt cây biểu thức.
- `include-php-isms`: trong dữ liệu của `@include` PHP đổi `.length` thành `App.Helper.count(…)`, nối chuỗi `'n' + a` thành `'n' . a` (toán tử PHP, JS sai nghĩa) và `{}` rỗng thành `({[]})` (JS hỏng).
  Rust giữ biểu thức JS nguyên bản: `b.length`, `'n' + a`, `({})`.
- `if-attr-trailing-content`: nội dung đứng NGAY SAU thẻ có `#if` trên cùng dòng (`<u #if="on">a</u>after`). PHP đặt `@endif` dính liền chữ phía sau và không tách dòng nên
  `@endifafter` trở thành VĂN BẢN trong nhánh (SSR ≠ CSR, lặng lẽ). Rust đóng nhánh trước rồi để `after` ở ngoài.
- `computed-in-handler`: `@computed(double = …)` đọc qua `get$double()`. Trong tham số descriptor PHP phát `() => double` (định danh không tồn tại lúc chạy: ReferenceError khi bấm); trong handler biểu thức nó bọc nhầm `(event) => setDouble(console.log(double))` (không có setter của computed). Rust phát `() => get$double()` và `() => console.log(get$double())`.

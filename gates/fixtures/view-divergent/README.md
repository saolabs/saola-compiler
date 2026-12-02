# Khác biệt CÓ CHỦ ĐÍCH với compiler PHP

Mỗi tệp `.sao` ở đây có `<tên>.sed`: phép biến đổi áp lên đầu ra của PHP để nó bằng đầu ra Rust.
Cổng khẳng định đầu ra Rust == PHP sau `sed`, tức khác biệt chỉ đúng như đã khai báo, không hơn.

- `typed-var-setter`: với `@vars/@props` có kiểu, PHP bọc setter hai lần (`setCount(setCount(count + 1))`). Rust phát một lần (đúng).

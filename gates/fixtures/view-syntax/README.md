# Cú pháp MỚI so với cú pháp cũ của PHP

Mỗi `<tên>.sao` dùng cú pháp mới; `<tên>.old` là cùng nội dung viết bằng cú pháp cũ mà compiler PHP hiểu.
Cổng khẳng định đầu ra Rust của `.sao` == đầu ra PHP của `.old` (cùng nghĩa, chỉ khác mặt chữ).

- `foreach-in-of`: `@foreach(item in nguồn)` / `item of nguồn` (phần tử đứng trước, như Jinja/JS) thay cho `@foreach(nguồn as item)`; cả dạng thuộc tính `#foreach="item in nguồn"`.

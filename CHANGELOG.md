# Changelog

## 0.0.31 - 2027-01-02

- Sửa (Android): màn `.sao` dài không còn làm hỏng bản build với lỗi `Method too large` (JVM giới hạn 64 KB bytecode mỗi hàm). Compiler tự tách các khối lớn thành hàm `@Composable` cục bộ ngay tại chỗ, giữ nguyên biến cục bộ, biến vòng lặp và scope của `Row`/`Column`; không cần tách tay component. Khối không tách được (một đoạn chữ quá dài…) là lỗi biên dịch nêu rõ view và chỗ bắt đầu. Màn có quá nhiều khối cho một tệp Kotlin được cảnh báo trước.
- Sửa (Android): `@foreach` chỉ gồm thẻ cùng dòng (`<strong>`, `<code>`, `<a>`…) là một đoạn chữ liền như trên web và iOS; trước đây mỗi cụm xuống một dòng riêng.
- Sửa (iOS/macOS): ô bảng và thẻ chữ có con `display: block` xếp con theo chiều dọc; trước đây xếp ngang nên chữ bị ép vỡ.
- Sửa (iOS/macOS, Android): bảng có `min-width` trong hộp `overflow-x: auto` giữ bề rộng đó và cuộn ngang thay vì ép cột. `width: N%` tính theo hộp cha. Hàng flex có con `flex: 1` không còn chèn thêm khoảng trống của `justify-content`. Cần saola-native 0.4.20.
- Sửa (Android): cột tự cao theo nội dung giữ được con `flex: 1`, trước đây con biến mất; chữ đơn trong hộp flex căn giữa nằm đúng giữa.

## 0.0.30 - 2027-01-01

- Sửa (web): `<input @bind(x)>` nay có sẵn chữ của `x` trong HTML từ máy chủ, như `<textarea @bind(x)>`. Trước đây ô trống cho tới khi client chạy, kể cả `<TextField :value>` của saola-ui 0.4.2. Ô mật khẩu không bao giờ in ra HTML. Biên dịch lại view (`saola compile`) sau khi nâng.
- Sửa (iOS/macOS): component có `@children` mà thẻ gọi không còn nội dung trên nền tảng đó (phần bên trong nằm trong `@only('web')`) làm Xcode báo «missing argument for parameter 'children'». Nay dựng được, phần nội dung để trống.
- Thêm (iOS/macOS): state, prop hay `@computed` tên `body` trùng với `View.body` của SwiftUI nên Xcode không dịch được; compiler nay báo ngay tên cần đổi.
- Sửa (iOS/macOS, Android): thẻ HTML thường (`h1`, `p`, `div`…) dùng đúng phông mà CSS nêu khi thư viện UI đóng gói phông đó (`fonts` trong manifest, như Be Vietnam Pro của saola-ui). Trước đây chúng rơi về phông hệ thống trong khi component saola-ui đã đúng, nên một màn có hai phông. Bản native sinh thêm `SaolaFonts.swift`/`SaolaFonts.kt` để nạp phông.
- Sửa (iOS/macOS): dãn dòng tính theo chiều cao thật của phông đang dùng thay vì 1,2 × cỡ chữ của phông hệ thống. `<small>`, `<code>` và thẻ có `font-size`/`font-family` riêng nằm giữa đoạn chữ giữ đúng cỡ và phông CSS đặt.
- Sửa (Android): `line-height` dạng hệ số thừa kế từ thẻ cha được tính lại theo cỡ chữ của thẻ con, như CSS; trước đây thẻ con giữ nguyên chiều cao dòng của cha. `font-family: system-ui` bên trong vùng dùng phông khác nay về đúng phông hệ thống. Chữ không khai `letter-spacing` không còn bị giãn 0,5sp theo kiểu chữ của Material, nên xuống dòng đúng chỗ như web.
- Sửa (iOS/macOS, Android): `<code>`, `<kbd>`, `<samp>`, `<pre>` là phông đơn cách kể cả khi dự án có CSS, như trình duyệt.
- Thêm (iOS/macOS, Android): báo khi họ phông đứng đầu `font-family` không có trong app và cho biết phông nào được dùng thay. Trước đây compiler bỏ qua họ đó mà không nói gì.
- Sửa (Android): khối `data-native-markdown` giữ CSS và `aria-label` của chính thẻ đó (cỡ chữ, dãn dòng, màu, đệm, nền), như bản SwiftUI; trước đây chỉ phần Markdown được dựng. Khối có nội dung khác một `{!! … !!}` duy nhất nay được báo trên Android.

## 0.0.29 - 2027-01-01

- Sửa (web): phần template gọi hàm của `<script setup>` nay vẽ lại khi state mà hàm đọc thay đổi, kể cả khi hàm đọc qua một hàm khác: `{{ total() }}`, `#if="visible().length"`, `@foreach(visible() as p)`, prop của component, `@computed x = first()`. Trước đây phần đó đứng ở giá trị của lần vẽ đầu. App native vốn đã đúng.
- Sửa (web): prop số và prop đúng/sai viết tĩnh trên component thư viện được truyền đúng kiểu. Trước đây giá trị là chữ: `<Avatar size="42">` làm server không vẽ được trang (chỉ còn khung trống, mất `title` và `description`), `maxLines="1"` không có tác dụng trong HTML của server, còn `snap="false"` thì lại bật.
- Biên dịch lại view (`saola compile`) sau khi nâng. Mã SwiftUI và Compose sinh ra không đổi.

## 0.0.28 - 2026-12-31

- Thêm: phần dành riêng cho một nền tảng ngay trong tệp `.sao`. `<script ios android setup>` hoặc `<script setup="ios,android">`, `<style macos>`, `@only('ios', 'macos') … @endonly`, `@androidonly … @endandroidonly`, `<ios> … </ios>`; sáu tên `web`, `ios`, `android`, `macos`, `linux`, `windows`, không phân biệt hoa thường, không ghi thì dùng cho mọi nền tảng. Các khối dùng được cả quanh khai báo đầu tệp. App đóng gói tính theo hệ điều hành của nó, kể cả Tauri/Electron. Bản SwiftUI sinh ra phân nhánh iOS và macOS, bản desktop phân nhánh Linux, Windows và macOS. Cần `@saolabs/builder` 2.2. Luật đầy đủ: `.agents/saola/native.md` của `saola-kit`, mục «Platform blocks».
- Thêm: `rust-saoc compile --platform=<tên>` (mặc định `web`). `saola check` kiểm mọi bản của view; phần chỉ dành cho web được dùng DOM.
- Đổi: component không còn được đặt tên `Web`, `Ios`, `Android`, `Macos`, `Linux`, `Windows` (thẻ nền tảng); đổi tên bằng `as`.
- Sửa (native): view có nhiều thẻ `<style>` nay áp đủ mọi thẻ; trước đây chỉ thẻ đầu tiên có tác dụng.

## 0.0.27 - 2026-12-31

- Đổi: mã dùng chung cho mọi context nằm ở `resources/saola/_common`, nhập bằng `@common/…` (`@saolabs/builder` 2.1); `@app/…` là context `app`. `saola check` kiểm cả `_common`; dự án còn `_app` vẫn chạy như cũ. Bản native hiểu sẵn `@sao`, `@common`, `@app` và tên các context, không cần khai `paths` trong `tsconfig.json`.
- Thêm (native): `App.Http.listen(url, hàm)` trên iOS/macOS và Android, và toàn bộ `App.Http` trên Linux/Windows, cùng nghĩa với `App.API.getHttpService()`. Trước đây desktop không biên dịch view dùng `App.Http`.

## 0.0.26 - 2026-12-31

- Thêm: `saola check` báo thuộc tính viết sai của component thư viện (`@use saolaui::…`) kèm dòng và cột: tên prop, giá trị ngoài danh sách, sự kiện không có. Trước đây chỉ biết lúc `saola compile`.
- Thêm: gõ sai khoá trong prop nhận object, như `<Theme :colors="{ sidebr: '…' }">`, nay là lỗi khi `saola check` và khi biên dịch, kể cả khoá trong object lồng (`dark`). Thư viện khai các khoá bằng `keys` trong spec (saola-ui 0.3.17). Object đi qua biến thì chưa xét được.

## 0.0.25 - 2026-12-31

- Sửa (web, iOS/macOS, Android): component chỉ dùng `@children` bên trong một thẻ component khác (`<Theme>@children</Theme>`) nay nhận được nội dung con. Trước đây web báo lỗi biến chưa khai báo lúc chạy, còn mã Swift/Kotlin sinh ra không nhận nội dung.

## 0.0.24 - 2026-12-31

- Sửa: trang có `@extends` dùng `<style scoped>` nay nhận đúng kiểu khi mở thẳng hay tải lại. HTML của server thiếu class của khối scoped nên CSS không khớp phần tử nào; chỉ khi chuyển trang trong SPA mới đúng. Biên dịch lại view (`saola compile`) sau khi nâng.
- Sửa: `<style>` của layout và trang nằm sẵn trong `<head>` của HTML server trả về, sau các `<link>`, nên trang không còn nháy bản chưa có kiểu lúc vừa mở. Client nhận lại thẻ đó, không chèn thêm. Cần có `{% block head_assets %}{% endblock %}` trong `<head>` của `resources/views/_system/app.html`, đặt sau CSS chung; thiếu dòng này thì `<style>` vẫn do client chèn như trước, còn `<link rel="stylesheet">` của view không có trong HTML đầu tiên. `<style>` của component vẫn do client chèn.

## 0.0.23 - 2026-12-30

- Thêm: lệnh `saola` nay là chương trình riêng, cài cùng `rust-saoc` bằng `cargo install saola-compiler`, thay cho bản nằm trong gói npm `@saolabs/builder`. Các lệnh giữ nguyên và vẫn dùng đúng builder mà dự án khoá; máy đã cài bản npm toàn cục thì gỡ bằng `npm uninstall -g @saolabs/builder`.
- Thêm: `saola new <tên>` tạo app Laravel for Rust, thêm `saola-kit`, đăng ký provider và chạy `saola install`.
- Thêm: chạy được ở thư mục con của dự án; đường dẫn của `saola check` tính từ thư mục đang đứng.
- Đổi: trong app Rust, `saola config init` và `saola config show` là `config:init` và `config:show` của `saola-kit`. Trước đây dạng dấu cách bỏ sót `serverViews` và `.env.production`.

## 0.0.22 - 2026-12-29

- Thêm: `<script setup>` gọi thẳng `href()`, `go()`, `text()`, `trans()`, cùng nghĩa với `App.Router.href/go` và `App.Helper.text/trans`, trên web, iOS/macOS, Android và desktop; trong `@click(...)` cũng vậy. Trước đây trên web script gọi `text(…)` thì lúc chạy báo «text is not defined» dù `saola check` không bắt. Hàm, state, prop hay import trùng tên của view được ưu tiên; dùng như giá trị (`list.map(text)`) là lỗi biên dịch, viết `(x) => text(x)`.
- Sửa (native): liên kết nằm trong đoạn chữ hiện đúng như web. iOS/macOS: `<a href><u>…</u></a>` (thẻ inline bên trong liên kết) theo màu, gạch chân của CSS và bấm được; trước đây chỉ là chữ tô màu xanh của hệ thống. Android: đoạn chữ có `<a>` hoặc `#if` là một đoạn chảy dòng, canh theo `text-align`; trước đây từng mảnh bị xếp dọc và canh trái. Liên kết có nền, viền hay đệm riêng vẫn là một khối.
- Sửa (Android): `<u>`, `<ins>` gạch chân và `<s>`, `<del>` gạch ngang trong đoạn chữ.
- Sửa (Android): nút và liên kết là cột flex có `align-items: center`/`flex-end` canh nội dung theo đó khi có bề ngang cố định; trước đây nội dung sát lề trái.
- Sửa (native): ô soạn `contenteditable` có `data-native-model` nhận CSS theo thẻ viết trong view, không còn dính quy tắc của `textarea`. Màu chữ gợi ý lấy từ `:empty::before` như web.

## 0.0.21 - 2026-12-29

- Thêm (native): `transform: translate/translateX/translateY` tính bằng px dời phần tử như web. Trước đây bị bỏ mà không báo; các `transform` khác (`rotate`, `scale`, `%`, đổi theo trạng thái) nay có cảnh báo.
- Sửa (Android): margin âm không còn làm văng app (`Padding must be non-negative`): phần tử được dời đi bằng `offset`.
- Sửa (native): phần tử `display: inline-flex` căn giữa nằm trong hàng, và nội dung slot `leading`/`trailing` của component thư viện, ôm nội dung như web. Trước đây chúng nở hết bề ngang còn lại; trên máy tính bảng Android phần tử đứng sau không còn chỗ và biến mất.

## 0.0.20 - 2026-12-28

- Sửa (iOS/macOS): hộp chỉ khai `overflow-y: auto` không còn cuộn ngang. Trước đây `overflow-x` và `overflow-y` bị gộp làm một, nên hộp thoại cuộn dọc có nút bề ngang cố định hay chữ `nowrap` bên trong thì mọi dòng duỗi hết cỡ và bị cắt ở mép phải. Muốn cuộn ngang thì khai `overflow-x: auto` hoặc `overflow: auto`. `overflow: hidden auto` và cặp `overflow-x`/`overflow-y` viết theo thứ tự nào cũng đúng nghĩa CSS.
- Sửa (iOS/macOS): chữ và thẻ inline trong hộp `display: flex`/`grid` (kể cả `inline-flex`, `inline-grid`) xếp riêng từng phần tử theo CSS, đủ `gap`, cỡ chữ, màu và cắt «…» của từng thẻ; trước đây bị nối thành một dòng chữ («ghi-chu.txtSẵn sàng»). Hộp không phải flex/grid vẫn gộp thành một đoạn chữ. Android vốn đã đúng.
- `<a download>` tới route `api.*` không còn bị cảnh báo «không tải tệp về» trên native: saola-native 0.4.12 tải được. Liên kết khác vẫn cảnh báo.
- Sửa (iOS, Android): hộp `overflow-y: auto` có `height: 100%` (thanh bên của `Scaffold`) cuộn được. Trước đây chỉ hộp `flex: 1` trong cột mới cuộn, nên danh sách dài bị cắt đuôi trên Android và cao quá màn hình trên iOS.
- Native: thẻ thường viết tay class của thư viện UI (`<a class="sui-menu__item">`) nay bị cảnh báo. CSS của thư viện chỉ có trên web nên thẻ đó ra app mất kiểu mà trước đây không báo gì; dùng component của thư viện (`<MenuItem href>`). CSS dự án tự khai class đó (`.sui-icon-btn.send-button`) thì không cảnh báo.

## 0.0.19 - 2026-12-27

- Thêm (native): `position: absolute` neo theo mép hộp cha như web (nút đóng ở góc hộp thoại). Cần cha trực tiếp là khối có `position` và ít nhất một mép `top`/`right`/`bottom`/`left` tính bằng px; trường hợp khác phần tử ở lại trong luồng kèm cảnh báo nói rõ lý do.
- Sửa (iOS/macOS): `<label>`, `<td>`, `<h2>`… chứa thẻ con xếp theo `display: flex`/`grid`, `gap` và `align-items` của CSS như Android; trước đây nhãn luôn xếp dọc, nên ô tích nằm trên chữ. Selector theo cha (`.modal label small`) cũng khớp cả bên trong các thẻ này.
- Sửa (native): chạm vào chữ của `<label>` bọc ô tích thì ô đổi trạng thái như web, và trình đọc màn hình đọc chữ của nhãn làm tên ô (trước đây iOS đọc «Hình Vuông»). `aria-label` của ô vẫn thắng. Nhãn có `@click`, hoặc ô nằm trong `@if`/`@foreach` thì chưa nối và có cảnh báo. Mã Android sinh ra cần saola-native 0.4.11.
- Sửa (Android): `disabled` và `disabled="{{ … }}"` khoá nút và ô nhập như `@disabled(…)`; trước đây bị bỏ qua nên nút vẫn bấm được.

## 0.0.18 - 2026-12-27

- Sửa (native): `<input>`/`<textarea>` không có `@bind` nhận và giữ chữ người dùng gõ; trước đây gõ xong chữ mất. Ô có cả `value` lẫn
  `@input`/`@change` vẫn do view điều khiển như cũ. Mã sinh ra cần saola-native 0.4.8.
- Sửa (native): `<form @submit(f(event))>` gửi đủ các ô có `name` qua `new FormData(event.currentTarget)`, kể cả ô ẩn, ô tích và `<select>`.
- Sửa (native): nội dung `<textarea>{{ … }}</textarea>` hiện trong ô; trước đây ô luôn trống.
- Sửa (native): `<input type="hidden">` không còn vẽ thành một ô chữ.
- Cảnh báo (native): `<select>` không có `@bind` hay `@change` (chọn không đổi), và `<select name>` không có `value` (form gửi giá trị rỗng).
- Sửa (iOS/macOS): Return trên bàn phím rời trong `<textarea>` xuống dòng thay vì gửi form, như web và Android. Cần saola-native 0.4.8.
- Sửa (iOS/macOS): hộp có `max-height` theo `vh`/`dvh` (hộp thoại, menu) không cao quá khoảng còn thấy; bàn phím mở thì thân `overflow: auto` cuộn bên trong thay vì đẩy đầu hộp và nút ra khỏi màn. Cần saola-native 0.4.8.
- Thêm (iOS/macOS/Android): `data-native-enter="submit"` trên `<textarea>` hoặc `contenteditable` có `data-native-model`, trong `<form @submit>`: Enter của bàn phím rời gửi form, Shift+Enter xuống dòng. Web bỏ qua. Cần saola-native 0.4.8.

## 0.0.17 - 2026-12-27

- Sửa (iOS/macOS): `max-width` của phần tử ôm nội dung (con của hàng flex, cột không kéo giãn) chỉ còn là trần như CSS; trước đây hộp giãn ra hết trần nên mất căn phải. Cần `saola-native` 0.4.7.
- Sửa (iOS/macOS): `aria-label` trên khối chứa không còn đè lên nhãn của từng phần tử con; VoiceOver đọc được nội dung bên trong.
- Sửa (Android): `position: fixed` nay phủ lên màn như web. Trước đây bị bỏ qua, nên hộp thoại nằm trong luồng trang và không thấy được. Không khai `top`/`right`/`bottom`/`left` thì phần tử ở lại trong luồng kèm cảnh báo. Cần `saola-native` 0.4.7.
- Sửa (native): `position: fixed` nằm trong class có điều kiện (`class="{{ inline ? 'a' : 'modal-backdrop' }}"`) giữ đúng điều kiện đó; trước đây bị bỏ trên cả iOS lẫn Android.
- Sửa (Android): `<textarea>` nhận nhiều dòng, phím Enter xuống dòng thay vì gửi form.
- Sửa (Android): `<button>` không ghi `type` nằm trong form là nút gửi, như HTML và bản iOS; trước đây bấm không có tác dụng.
- Sửa (Android): `<input type="checkbox">` của dự án có CSS là ô vuông theo cỡ CSS; trước đây là công tắc 52dp đè lên chữ.
- Sửa (Android): `flex: 1` trong hộp chỉ có `max-height` cao theo nội dung; trước đây kéo hộp tới hết trần.

## 0.0.16 - 2026-12-27

- Sửa (native): `import { x } from '…'; export { x };` và `export { a as b }` sinh thiếu `g_<tên>`, nên module khác nhập tên đó thì Swift/Kotlin không biên dịch được mà không có cảnh báo nào. Tên export trùng một khai báo khác trong tệp nay được báo.

## 0.0.15 - 2026-12-26

- Sửa (iOS): `<input>`, `<textarea>` và `contenteditable` có `data-native-model` không còn mất ký tự khi gõ nhanh; ô chữ đi qua `SaolaTextInput`. Cần `saola-native` 0.4.5.

## 0.0.14 - 2026-12-25

- Template và khai báo (`@computed`, `@state`…) gọi thẳng hàm lấy từ `import` nay là lỗi biên dịch kèm tên hàm. Trước đây `{{ f(x) }}` thành `App.Helper.f` không tồn tại, view dừng giữa chừng lúc chạy; `@click(f())` thì bấm không có tác dụng. Cách sửa: bọc trong một hàm của `<script setup>`.

## 0.0.13 - 2026-12-24

- Thư viện UI (`@use <thư viện>::…`) của bên thứ ba: gốc truyền qua `--ui-lib` / `SAOLA_UI_LIBS` là thư mục chứa manifest, kể cả gốc crate (`saola-ui` 0.3 bỏ `resources/`).
- Thư viện chỉ có bản web dùng được trên web; view dùng nó báo lỗi rõ khi build SwiftUI/Compose thay vì không nạp được manifest.
- Dự án đặt tên khác cho thư viện (`sao.config.json` `ui`): view trong thư viện vẫn `@use` tên gốc, và tên view theo tên trong dự án.

## 0.0.12 - 2026-12-22

- Sửa (iOS): `<a>` trong một đoạn chữ lấy màu và gạch chân từ CSS (`.legal a { color: inherit; text-decoration: none }`) và nhận CSS theo thẻ cha (`.legal a`); trước đây luôn xanh hệ thống có gạch chân. Cần `saola-native` mới (`saolaLinkText(color:underline:)`).
- Sửa (native): danh sách selector `a, .x a` chỉ áp thành viên có độ ưu tiên cao nhất, nên `a` thường mất hiệu lực khi `.x` (class động) chưa bật: padding của ô soạn chat trong cuộc trò chuyện rộng hơn tin nhắn. Mỗi selector khớp nay là một lớp riêng.
- `@media (hover: none)`, `(pointer: coarse)`, `(any-hover: none)` được áp dụng trên native (thiết bị cảm ứng) thay vì bị bỏ kèm cảnh báo; `(hover: hover)` vẫn bỏ.
- Cảnh báo khi `align-items`/`justify-content`/`flex-direction`/`flex-wrap` phụ thuộc điều kiện (class động, selector theo cha) vì native chỉ dùng giá trị nền.
- Android: Compose nhận thêm markup web: `<select>`/`<option>`, `<input>`/`<textarea>` không `@bind`, `<svg><use>` (sprite của dự án), `@click` trên `div`; `<dialog>`, `audio`, `datalist`, `iframe` và sự kiện chỉ có trên web bị bỏ kèm cảnh báo (cần `saola-native` mới).
- Sửa (Android): ghi chú lúc dựng view (thẻ/sự kiện bị bỏ) trước đây không ra cảnh báo; hàng `flex-wrap` căn giữa không còn bị đẩy lệch.
- `rust-saoc ts-kotlin`: dịch module TS/JS của app sang Kotlin (cần `saola-native` mới).
- Android: view Compose gọi được module `import`; `<script setup>` ngoài tập con portable được dịch thành module Kotlin (cần `saola-native` mới).
- Sửa (cả iOS): `const id = setInterval(() => clearInterval(id))` tự tham chiếu bị dịch thành biến toàn cục; `obj['k']++` sinh Swift không biên dịch được; một hàm có hàm lồng làm biến cùng tên ở hàm sau mất khai báo.
- Sửa: `<a href @click>` trên SwiftUI/Compose chạy handler rồi vẫn theo liên kết như web (trước đây bỏ mất việc chuyển trang). SwiftUI cần `saola-native` mới (`JSBridge.link`).
- `App.Http.upload` biên dịch được trên SwiftUI và Compose (cần `saola-native` mới).
- `rust-saoc lint`: cú pháp, API chỉ có trên web, kiểu ngoài chuẩn (`Date`, `Map`, `Set`…), kèm `tệp:dòng:cột`.
- Android: `Math.*`, `join`/`split`/`replaceAll`/`startsWith`/`endsWith`, `for`, `while`, `break`, `continue`.
- Kiểu native: bộ đếm thành `Int`/`Long`; biến cục bộ số và giá trị động được khai kiểu rõ.
- Sửa: so sánh hai chuỗi không còn bị đổi sang số; `a + b` hai giá trị động dùng `saolaAdd` (cần `saola-native` mới).
- Sửa: `box-shadow: none` theo điều kiện (nút bị khóa) trên SwiftUI/Compose.

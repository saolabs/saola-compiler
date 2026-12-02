#!/usr/bin/env php
<?php
/**
 * Oracle: biên dịch một tệp .sao bằng compiler PHP và in thân `render()` (từ `let parentElement…` tới `]);`).
 * Dùng: php tools/php_render_body.php <thư mục gốc repo> <tệp.sao>
 */
declare(strict_types=1);
require rtrim($argv[1], '/') . '/compiler/vendor/autoload.php';

use Saola\Compiler\CompileOptions;
use Saola\Compiler\Lang;
use Saola\Compiler\SaolaCompiler;
use Saola\Compiler\Target;

$result = (new SaolaCompiler())->compile((string) file_get_contents($argv[2]), new CompileOptions(
    viewPath: 'parity.view', functionName: 'View', factoryName: 'ViewFactory',
    emit: Target::Both, lang: Lang::Js, assetPrefix: 'static/saola/web/assets/',
));
$lines = explode("\n", $result->js ?? '');
$start = null;
foreach ($lines as $i => $l) {
    if (trim($l) === 'render: function () {') { $start = $i + 1; break; }
}
if ($start === null) { fwrite(STDERR, "không thấy render()\n"); exit(2); }
$body = [];
for ($i = $start; $i < count($lines); $i++) {
    if ($lines[$i] === '            }' && ($lines[$i + 1] ?? '') === '        });') break;
    $body[] = $lines[$i];
}
echo implode("\n", $body), "\n";

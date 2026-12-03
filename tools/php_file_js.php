#!/usr/bin/env php
<?php
/**
 * Oracle: in toàn bộ JS (`result->js`) của compiler PHP cho một tệp .sao, cùng tuỳ chọn với php_render_body.php
 * (viewPath `parity.view`, hàm `View`/`ViewFactory`, lang js). Dùng: php tools/php_file_js.php <thư mục gốc repo> <tệp.sao> [class|descriptor]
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
    viewFormat: $argv[3] ?? 'class',
));
echo $result->js ?? '';

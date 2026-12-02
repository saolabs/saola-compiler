#!/usr/bin/env php
<?php
/**
 * Oracle: cờ cấu hình (hasAwaitData, hasPrerender) và hàm prerender() của compiler PHP, bỏ thụt lề và dòng trống.
 * Dùng: php tools/php_view_meta.php <thư mục gốc repo> <tệp.sao>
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
$js = $result->js ?? '';
preg_match('/hasAwaitData: (\w+)/', $js, $a); preg_match('/hasPrerender: (\w+)/', $js, $p);
echo "hasAwaitData: {$a[1]}\nhasPrerender: {$p[1]}\n---PRERENDER---\n";
$k = strpos($js, 'prerender: function');
$e = strpos($js, "render: function () {", $k);
$fn = 'function' . substr($js, $k + strlen('prerender: function'), $e - $k - strlen('prerender: function'));
$fn = rtrim(trim($fn), ',');
foreach (explode("\n", $fn) as $l) if (trim($l) !== '') echo trim($l), "\n";

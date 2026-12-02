#!/usr/bin/env php
<?php
/**
 * Oracle: cấu hình `__VIEW_CONFIG__`, `superView` và hàm prerender() của compiler PHP, bỏ thụt lề và dòng trống.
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
$c = strpos($js, 'const __VIEW_CONFIG__ = {'); $ce = strpos($js, "\n};", $c);
echo "---CONFIG---\n";
foreach (explode("\n", substr($js, $c + strlen('const __VIEW_CONFIG__ = {'), $ce - $c - strlen('const __VIEW_CONFIG__ = {'))) as $l) if (trim($l) !== '') echo trim($l), "\n";
preg_match('/this\.__ctrl__\.setup\(\{\s*superView: ([^\n]*?),?\n/', $js, $sv);
echo "superView: {$sv[1]}\n---PRERENDER---\n";
$k = strpos($js, 'prerender: function');
$e = strpos($js, "render: function () {", $k);
$fn = 'function' . substr($js, $k + strlen('prerender: function'), $e - $k - strlen('prerender: function'));
$fn = rtrim(trim($fn), ',');
foreach (explode("\n", $fn) as $l) if (trim($l) !== '') echo trim($l), "\n";

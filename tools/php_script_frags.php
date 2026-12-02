#!/usr/bin/env php
<?php
/**
 * Oracle: biên dịch một tệp .sao bằng compiler PHP và in ba mảnh sinh từ <script setup>, bỏ dòng chỉ có khoảng trắng:
 *   ---IMPORTS---  phần giữa dòng import của client và `const __VIEW_PATH__`
 *   ---BODY---     thân script chép vào constructor (sau __VARIABLE_LIST__, trước setUserDefinedConfig)
 *   ---USER---     ruột của setUserDefinedConfig({ … })
 * Dùng: php tools/php_script_frags.php <thư mục gốc repo> <tệp.sao>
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
$keep = static fn(string $s): string => implode("\n", array_values(array_filter(explode("\n", $s), static fn($l) => trim($l) !== '')));
$cut = static function (string $js, string $from, string $to) use ($keep): string {
    $a = strpos($js, $from); $b = $a === false ? false : strpos($js, $to, $a + strlen($from));
    return ($a === false || $b === false) ? "\0" : $keep(substr($js, $a + strlen($from), $b - $a - strlen($from)));
};
$imports = $cut($js, "from '@saolabs/client';\n", 'const __VIEW_PATH__');
$imports = preg_replace("/^import type \{ ViewConfigThis \} from '@saolabs\/client';\n?/", '', $imports);
echo "---IMPORTS---\n", $imports, "\n---BODY---\n";
$bodyStart = preg_match('/const __VARIABLE_LIST__[^\n]*\n/', $js, $m, PREG_OFFSET_CAPTURE) ? $m[0][1] + strlen($m[0][0]) : null;
$ud = strpos($js, 'this.__ctrl__.setUserDefinedConfig({');
echo $bodyStart !== null && $ud !== false ? $keep(substr($js, $bodyStart, $ud - $bodyStart)) : "\0", "\n---USER---\n";
echo $cut($js, "this.__ctrl__.setUserDefinedConfig({\n", "        });\n\n        this.__ctrl__.setup({"), "\n";

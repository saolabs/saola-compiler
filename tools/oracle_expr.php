#!/usr/bin/env php
<?php
/**
 * Oracle PHP cho parser IR: với mỗi biểu thức trong corpus (tools/extract_expressions.py) chạy ĐÚNG pipeline
 * hiện tại (SymbolCollector → ExpressionTransformer → ExpressionCompiler) và in JS cuối cùng.
 *
 * Dùng: php tools/oracle_expr.php <thư mục gốc repo> < corpus.tsv > oracle.tsv
 * Ra: kind<TAB>tệp<TAB>JSON(nguồn)<TAB>JSON(js) hoặc JSON("<<ERROR Lớp>>")
 * Chỉ xử lý echo/cond/handler (foreach/class có cú pháp riêng).
 */
declare(strict_types=1);

$root = rtrim($argv[1] ?? '.', '/');
require $root . '/compiler/vendor/autoload.php';

use Saola\Compiler\Expr\ExpressionCompiler;
use Saola\Compiler\Preprocessor\ExpressionTransformer;
use Saola\Compiler\Preprocessor\SymbolCollector;
use Saola\Compiler\Source\SetupFunctions;
use Saola\Compiler\Source\SourceSplitter;

$cache = [];
$ctx = static function (string $path) use ($root, &$cache): array {
    if (isset($cache[$path])) return $cache[$path];
    $parts = (new SourceSplitter())->split((string) file_get_contents("$root/$path"));
    $full = implode("\n", [...$parts->declarations, $parts->blade, $parts->bladeWithSSR]);
    $table = (new SymbolCollector())->collect($full);
    $transformer = new ExpressionTransformer($table, 'static/saola/web/assets/');
    $transformer->collectImportAliases($full);
    $compiler = new ExpressionCompiler();
    $compiler->setUserMethods((new SetupFunctions())->names($parts->script), basename($path));
    return $cache[$path] = [$transformer, $compiler];
};

while (($line = fgets(STDIN)) !== false) {
    $line = rtrim($line, "\n");
    $f = explode("\t", $line, 3);
    if (count($f) < 3 || !in_array($f[0], ['echo', 'cond', 'handler'], true)) continue;
    [$kind, $path, $raw] = $f;
    $expr = json_decode($raw, true);
    try {
        [$transformer, $compiler] = $ctx($path);
        $js = $compiler->compile($transformer->transformExpression($expr));
    } catch (Throwable $e) {
        $js = '<<ERROR ' . $e::class . '>>';
    }
    printf("%s\t%s\t%s\t%s\n", $kind, $path, $raw, json_encode($js, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES));
}

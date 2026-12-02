#!/usr/bin/env php
<?php
/**
 * Oracle cho handler: với mỗi handler thật trong corpus dựng view nhỏ
 *   <khai báo state/vars của chính tệp đó> + <template><button @click(HANDLER)>x</button></template>
 * rồi biên dịch bằng PHP và in thân render().
 * Dùng: php tools/oracle_handler.php <gốc repo> < corpus.tsv > handler-oracle.tsv
 * Ra: path<TAB>JSON(handler)<TAB>JSON(nguồn mini)<TAB>JSON(thân render PHP | "<<ERROR>>")
 */
declare(strict_types=1);
$root = rtrim($argv[1] ?? '.', '/');
require $root . '/compiler/vendor/autoload.php';
use Saola\Compiler\CompileOptions; use Saola\Compiler\Lang; use Saola\Compiler\SaolaCompiler; use Saola\Compiler\Source\SourceSplitter; use Saola\Compiler\Target;

$decls = [];
$seen = [];
while (($line = fgets(STDIN)) !== false) {
    $f = explode("\t", rtrim($line, "\n"), 3);
    if (count($f) < 3 || $f[0] !== 'handler') continue;
    [, $path, $raw] = $f;
    $key = $path . "\0" . $raw;
    if (isset($seen[$key])) continue; $seen[$key] = true;
    $handler = json_decode($raw, true);
    if (!isset($decls[$path])) {
        $parts = (new SourceSplitter())->split((string) file_get_contents("$root/$path"));
        $keep = [];
        foreach ($parts->declarations as $d) {
            $name = strtok(ltrim($d, '@'), "( \t\n");
            if (in_array($name, ['state', 'states', 'useState', 'vars', 'props', 'let', 'const'], true)) $keep[] = $d;
        }
        $decls[$path] = implode("\n", $keep);
    }
    $src = $decls[$path] . "\n<template>\n<button @click(" . $handler . ")>x</button>\n</template>\n";
    try {
        $r = (new SaolaCompiler())->compile($src, new CompileOptions(viewPath: 'p.v', functionName: 'V', factoryName: 'VF', emit: Target::Both, lang: Lang::Js, assetPrefix: 'static/saola/web/assets/'));
        $lines = explode("\n", $r->js ?? ''); $start = null;
        foreach ($lines as $i => $l) if (trim($l) === 'render: function () {') { $start = $i + 1; break; }
        $body = [];
        for ($i = $start; $start !== null && $i < count($lines); $i++) { if ($lines[$i] === '            }' && ($lines[$i + 1] ?? '') === '        });') break; $body[] = $lines[$i]; }
        $out = implode("\n", $body);
    } catch (Throwable $e) { $out = '<<ERROR>>'; }
    printf("%s\t%s\t%s\t%s\n", $path, $raw, json_encode($src, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), json_encode($out, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES));
}

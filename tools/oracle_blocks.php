#!/usr/bin/env php
<?php
/**
 * Oracle cho khối: với mỗi khối `@<directive>(…) … @end<directive>` ngoài cùng trong các tệp .sao thật, dựng view nhỏ
 *   <khai báo state/vars/let/const của chính tệp đó> + <template> KHỐI </template>
 * rồi biên dịch bằng PHP và in thân render().
 * Dùng: php tools/oracle_blocks.php <gốc repo> <directive: foreach|if|...> > blocks-oracle.tsv
 * Ra (cùng định dạng oracle_handler): path<TAB>JSON(khối)<TAB>JSON(nguồn mini)<TAB>JSON(thân render PHP | "<<ERROR>>")
 */
declare(strict_types=1);
$root = rtrim($argv[1] ?? '.', '/'); $dir = $argv[2] ?? 'foreach';
require $root . '/compiler/vendor/autoload.php';
use Saola\Compiler\CompileOptions; use Saola\Compiler\Lang; use Saola\Compiler\SaolaCompiler; use Saola\Compiler\Source\SourceSplitter; use Saola\Compiler\Target;

$files = [];
foreach (['vn360plus', 'lamson.ai', 'saola'] as $p) {
    if (!is_dir("$root/$p/resources")) continue;
    $it = new RecursiveIteratorIterator(new RecursiveDirectoryIterator("$root/$p/resources"));
    foreach ($it as $f) { $s = (string) $f; if (substr($s, -4) === '.sao' && !str_contains($s, 'node_modules')) $files[] = $s; }
}
sort($files);
foreach ($files as $abs) {
    $path = ltrim(substr($abs, strlen($root)), '/');
    $text = (string) file_get_contents($abs);
    $parts = (new SourceSplitter())->split($text);
    $keep = [];
    foreach ($parts->declarations as $d) {
        $name = strtok(ltrim($d, '@'), "( \t\n");
        if (in_array($name, ['state', 'states', 'useState', 'vars', 'props', 'let', 'const'], true)) $keep[] = $d;
    }
    $decl = implode("\n", $keep);
    // khối nằm trong phần template đã tách (blade), theo dòng; nhận diện bằng đếm lồng
    $lines = explode("\n", $parts->blade);
    $seen = [];
    for ($i = 0; $i < count($lines); $i++) {
        if ($dir === '#foreach') {
            // phần tử mang `#foreach="…"` ở dòng $i: lấy đến dòng cân bằng thẻ cùng tên
            if (!preg_match('/^\s*<([a-zA-Z][\w-]*)\b[^>]*\s#foreach\s*=/', $lines[$i], $tm)) continue;
            $tag = $tm[1]; $depth = 0; $j = $i;
            for (; $j < count($lines); $j++) {
                $depth += preg_match_all('/<' . $tag . '\b/', $lines[$j]) - preg_match_all('/<\/' . $tag . '\s*>/', $lines[$j]);
                $depth += 0;
                if (preg_match('/\/>\s*$/', $lines[$j]) && $j === $i) { $depth--; }
                if ($depth <= 0) break;
            }
            if ($j >= count($lines) || $depth !== 0) continue;
        } elseif ($dir === '#if') {
            // chuỗi `#if` + các thẻ `#elseif`/`#else` liền sau (chỉ cách nhau dòng trống): cả chuỗi là một khối
            if (!preg_match('/^\s*<([a-zA-Z][\w-]*)\b[^>]*\s#if\s*=/', $lines[$i], $tm)) continue;
            $span = function (int $from, string $tag) use ($lines): ?int {
                $depth = 0;
                for ($j = $from; $j < count($lines); $j++) {
                    $depth += preg_match_all('/<' . $tag . '\b/', $lines[$j]) - preg_match_all('/<\/' . $tag . '\s*>/', $lines[$j]);
                    if (preg_match('/\/>\s*$/', $lines[$j]) && $j === $from) { $depth--; }
                    if ($depth <= 0) return $depth === 0 ? $j : null;
                }
                return null;
            };
            $j = $span($i, $tm[1]);
            if ($j === null) continue;
            // nhánh cùng dòng với thẻ đóng: `</b><b #else>` — tính theo thẻ kế tiếp trên dòng cuối
            while (true) {
                $line = $lines[$j];
                $k = $j;
                if (!preg_match('/<([a-zA-Z][\w-]*)\b[^>]*\s#(?:elseif\s*=|else\b)[^>]*>[^<]*(?:<[^>]*>[^<]*)*$/', $line, $nm) && true) {
                    $k = $j + 1;
                    while ($k < count($lines) && trim($lines[$k]) === '') $k++;
                    if ($k >= count($lines) || !preg_match('/^\s*<([a-zA-Z][\w-]*)\b[^>]*\s#(?:elseif\s*=|else\b)/', $lines[$k], $nm)) break;
                    $e = $span($k, $nm[1]);
                    if ($e === null) continue 2;
                    $j = $e;
                    continue;
                }
                break;
            }
        } elseif ($dir === 'include') {
            // directive một dòng (hoặc nhiều dòng tới khi cân ngoặc), không có @end
            if (!preg_match('/^\s*@include\s*\(/', $lines[$i])) continue;
            $j = $i; $bal = substr_count($lines[$j], '(') - substr_count($lines[$j], ')');
            while ($bal > 0 && $j + 1 < count($lines)) { $j++; $bal += substr_count($lines[$j], '(') - substr_count($lines[$j], ')'); }
            if ($bal !== 0) continue;
        } else {
        if (!preg_match('/^\s*@' . $dir . '\s*\(/', $lines[$i])) continue;
        $depth = 0; $j = $i;
        for (; $j < count($lines); $j++) {
            if (preg_match('/^\s*@' . $dir . '\s*\(/', $lines[$j])) $depth++;
            if (preg_match('/^\s*@end' . $dir . '\b/', $lines[$j])) { $depth--; if ($depth === 0) break; }
        }
        if ($j >= count($lines)) continue;
        }
        $block = implode("\n", array_slice($lines, $i, $j - $i + 1));
        $i = $j;
        if (isset($seen[$block])) continue; $seen[$block] = true;
        $src = $decl . "\n<template>\n" . $block . "\n</template>\n";
        try {
            $r = (new SaolaCompiler())->compile($src, new CompileOptions(viewPath: 'p.v', functionName: 'V', factoryName: 'VF', emit: Target::Both, lang: Lang::Js, assetPrefix: 'static/saola/web/assets/'));
            $ls = explode("\n", $r->js ?? ''); $start = null;
            foreach ($ls as $k => $l) if (trim($l) === 'render: function () {') { $start = $k + 1; break; }
            $body = [];
            for ($k = $start; $start !== null && $k < count($ls); $k++) { if ($ls[$k] === '            }' && ($ls[$k + 1] ?? '') === '        });') break; $body[] = $ls[$k]; }
            $out = implode("\n", $body);
        } catch (Throwable $e) { $out = '<<ERROR>>'; }
        printf("%s\t%s\t%s\t%s\n", $path, json_encode($block, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), json_encode($src, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES), json_encode($out, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES));
    }
}

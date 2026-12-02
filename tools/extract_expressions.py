#!/usr/bin/env python3
"""Trích biểu thức thật từ các tệp .sao làm corpus cho parser IR.

Dùng: tools/extract_expressions.py <thư mục gốc repo> > corpus.tsv
Mỗi dòng: kind<TAB>tệp tương đối<TAB>JSON của chuỗi biểu thức.

kind: echo (`{{ }}`/`{!! !!}`), cond (@if/@elseif/@switch/@case/@key và #if/#elseif/#switch/#case),
      foreach (đầu `@foreach(... as ...)`), handler (@click(...) và các sự kiện), class (@class/@attr/@style).
Quét có nhận biết nháy và ngoặc; bỏ qua thân <script>. Không phải parser: chỉ để lấy mẫu.
"""
import glob, json, os, re, sys

ROOT = sys.argv[1] if len(sys.argv) > 1 else '.'
PROJECTS = ['vn360plus', 'lamson.ai', 'saola']
EVENTS = r'click|dblclick|change|input|submit|keyup|keydown|keypress|focus|blur|mouseenter|mouseleave|mouseover|mouseout|dragover|dragleave|drop|dragstart|dragend|scroll|load|error'


def balanced(s, open_idx):
    """Trả (nội dung, chỉ số sau ngoặc đóng) cho '(' tại open_idx; None nếu không cân."""
    depth, i, quote = 0, open_idx, ''
    while i < len(s):
        c = s[i]
        if quote:
            if c == '\\':
                i += 1
            elif c == quote:
                quote = ''
        elif c in '"\'`':
            quote = c
        elif c == '(':
            depth += 1
        elif c == ')':
            depth -= 1
            if depth == 0:
                return s[open_idx + 1:i], i + 1
        i += 1
    return None


def scan(text):
    out = []
    # {{ ... }} và {!! ... !!}
    for m in re.finditer(r'\{\{(?!--)(.*?)\}\}|\{!!(.*?)!!\}', text, flags=re.S):
        e = (m.group(1) if m.group(1) is not None else m.group(2)).strip()
        if e:
            out.append(('echo', e))
    # directive có ngoặc
    for m in re.finditer(r'(?<![\w@])@(if|elseif|switch|case|key|foreach|class|attr|style|' + EVENTS + r')((?:\.\w+)*)\s*\(', text):
        name = m.group(1)
        got = balanced(text, m.end() - 1)
        if not got:
            continue
        e = got[0].strip()
        if not e:
            continue
        kind = 'cond' if name in ('if', 'elseif', 'switch', 'case', 'key') else \
               'foreach' if name == 'foreach' else \
               'class' if name in ('class', 'attr', 'style') else 'handler'
        out.append((kind, e))
    # #if="..." #elseif="..."
    for m in re.finditer(r'\s#(if|elseif|switch|case)\s*=\s*"([^"]*)"', text):
        out.append(('cond', m.group(2).strip()))
    return out


def main():
    seen = set()
    for proj in PROJECTS:
        for f in sorted(glob.glob(os.path.join(ROOT, proj, 'resources', '**', '*.sao'), recursive=True)):
            if '/node_modules/' in f:
                continue
            s = open(f, encoding='utf8', errors='ignore').read()
            s = re.sub(r'<script\b.*?</script>', lambda m: ' ' * len(m.group(0)), s, flags=re.S | re.I)
            s = re.sub(r'\{\{--.*?--\}\}', lambda m: ' ' * len(m.group(0)), s, flags=re.S)
            rel = os.path.relpath(f, ROOT)
            for kind, e in scan(s):
                print(f'{kind}\t{rel}\t{json.dumps(e, ensure_ascii=False)}')

main()

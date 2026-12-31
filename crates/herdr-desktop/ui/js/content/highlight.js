// 代码高亮。库没加载好时先显示原文，加载后只补颜色，不改变高度。
import { esc } from '../lib/dom.js';
import { load, ready } from '../lib/vendor.js';

const LIMIT = 200000;
const ALIAS = { rs: 'rust', py: 'python', js: 'javascript', mjs: 'javascript', cjs: 'javascript', jsx: 'javascript', ts: 'typescript', tsx: 'typescript', sh: 'bash', zsh: 'bash', yml: 'yaml', md: 'markdown', htm: 'xml', html: 'xml', svg: 'xml', vue: 'xml', h: 'c', hpp: 'cpp', cc: 'cpp', kt: 'kotlin', rb: 'ruby', toml: 'ini', conf: 'ini', jsonl: 'json', cs: 'csharp', patch: 'diff', mk: 'makefile', dockerfile: 'bash' };

export function language(name) {
  const id = String(name || '').toLowerCase();
  return ALIAS[id] || id;
}

/** 返回高亮后的 HTML；不认识的语言或太长时返回转义后的原文。 */
export function paint(text, name) {
  const hljs = ready('highlight');
  const lang = language(name);
  if (!hljs || text.length > LIMIT || !lang || !hljs.getLanguage(lang)) return esc(text);
  return hljs.highlight(text, { language: lang, ignoreIllegals: true }).value;
}

export const canPaint = () => Boolean(ready('highlight'));
export const prepare = () => load('highlight');

/** 把整段高亮结果按行切开；跨行的标签在行尾收口、下一行重开。 */
export function splitLines(html) {
  const lines = [];
  let open = [];
  for (const raw of html.split('\n')) {
    let line = open.join('') + raw;
    for (const tag of raw.match(/<span[^>]*>|<\/span>/g) || []) tag === '</span>' ? open.pop() : open.push(tag);
    lines.push(line + '</span>'.repeat(open.length));
  }
  return lines;
}

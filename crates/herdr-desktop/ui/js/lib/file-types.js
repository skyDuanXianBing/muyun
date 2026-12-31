// 文件类型 → 图标、预览方式和高亮语言。
import { extension } from './format.js';

const IMAGE = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'svg', 'heic', 'avif']);
const CODE = new Set(['js', 'mjs', 'cjs', 'ts', 'tsx', 'jsx', 'py', 'rs', 'go', 'java', 'kt', 'swift', 'c', 'h', 'cc', 'cpp', 'hpp', 'cs', 'rb', 'php', 'lua', 'r', 'jl', 'sh', 'bash', 'zsh', 'sql', 'css', 'scss', 'less', 'vue', 'svelte', 'json', 'yaml', 'yml', 'toml', 'xml']);

export function iconFor(path, kind = 'file') {
  if (kind === 'dir') return 'folder';
  const ext = extension(path);
  if (IMAGE.has(ext)) return 'image';
  if (ext === 'csv' || ext === 'tsv') return 'table';
  if (ext === 'html' || ext === 'htm') return 'web';
  return CODE.has(ext) ? 'code' : 'read';
}

/** 文字类文件有哪几种看法，第一个是默认。 */
export function viewsOf(path, format) {
  if (format !== 'text') return [format];
  const ext = extension(path);
  if (ext === 'md' || ext === 'markdown') return ['markdown', 'code'];
  if (ext === 'csv' || ext === 'tsv') return ['table', 'code'];
  if (ext === 'html' || ext === 'htm') return ['html', 'code'];
  return ['code'];
}

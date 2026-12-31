// 生成 demo.html：双击就能打开的演示页。
// 浏览器不允许 file:// 加载 ES 模块，所以把模块放进 import map 的 data: 地址里。
// 用法：node tools/build-demo.mjs          生成
//      node tools/build-demo.mjs --check  只检查是否过期
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const ui = join(dirname(fileURLToPath(import.meta.url)), '..');
const modules = ['js', 'mock'].flatMap((dir) => readdirSync(join(ui, dir), { recursive: true }).filter((f) => f.endsWith('.js')).map((f) => join(dir, f))).sort();
const bare = (from, spec) => `app/${relative(ui, join(ui, dirname(from), spec))}`;
const imports = Object.fromEntries(modules.map((file) => {
  const code = readFileSync(join(ui, file), 'utf8').replace(/(\bfrom\s+|\bimport\s+|\bimport\()'(\.{1,2}\/[^']+)'/g, (_, head, spec) => `${head}'${bare(file, spec)}'`);
  return [`app/${file}`, `data:text/javascript;base64,${Buffer.from(code).toString('base64')}`];
}));

const page = readFileSync(join(ui, 'index.html'), 'utf8')
  .replace('<!DOCTYPE html>', '<!DOCTYPE html>\n<!-- 由 tools/build-demo.mjs 生成，不要手改，也不打包进应用 -->')
  .replace("script-src 'self'", "script-src 'self' file: data: 'unsafe-inline'")
  .replace("style-src 'self'", "style-src 'self' file:")
  .replace("font-src 'self'", "font-src 'self' file:")
  .replace('frame-src app-file:', 'frame-src blob:')
  .replace('<script type="module" src="js/main.js"></script>', `<script type="importmap">${JSON.stringify({ imports })}</script>\n<script type="module">import 'app/js/main.js';</script>`);

const out = join(ui, 'demo.html');
if (process.argv.includes('--check')) {
  if (readFileSync(out, 'utf8') !== page) { console.error('demo.html 过期了，请运行 node tools/build-demo.mjs'); process.exit(1); }
} else writeFileSync(out, page);

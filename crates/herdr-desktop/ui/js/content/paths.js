// 从文字里认出“可能是文件”的片段。这里只提名，是否真的存在由宿主确认。
const EXTENSIONS = new Set(('md markdown txt log csv tsv json jsonl yaml yml toml ini conf env lock xml html htm css scss less svg png jpg jpeg gif webp bmp ico heic pdf '
  + 'js mjs cjs ts tsx jsx vue svelte py ipynb rs go java kt kts swift m mm c h cc cpp hpp cs rb php pl lua r jl sh bash zsh fish ps1 bat sql graphql proto '
  + 'tex bib docx xlsx pptx zip gz tar diff patch gradle cmake make mk dockerfile gitignore').split(' '));
const BARE_NAMES = /^(README|LICENSE|Makefile|Dockerfile|Justfile|CHANGELOG|AGENTS|Gemfile|Procfile)$/i;
// 空白、引号、括号和中文标点都算边界；冒号留着，行号要用。
const TOKEN = /[^\s"'`“”‘’「」『』（）()[\]{}<>《》【】，。；！？、：,;!?|*=…]+/g;
const DOMAIN = /^[\w-]+(\.[\w-]+)*\.(com|cn|org|net|io|dev|ai|app|edu|gov|co|me|info|xyz)$/i;
const LINE = /(?::(\d{1,7})(?::\d{1,5})?(?:-(\d{1,7}))?|#L(\d{1,7})(?:-L?(\d{1,7}))?)$/;
const CJK_HEAD = /^[\u3400-\u9fff\u3000-\u303f]+(?=[\x21-\x7e])/;

/** 拆出行号：a/b.rs:12、a/b.rs:12:5、a/b.rs:12-20、a/b.rs#L12。 */
export function splitLine(text) {
  const m = LINE.exec(text);
  if (!m || m.index === 0) return { path: text, line: 0, end: 0 };
  const line = Number(m[1] || m[3]);
  return { path: text.slice(0, m.index), line, end: Number(m[2] || m[4]) || 0 };
}

/** 这段文字单独看像不像一个文件路径。 */
export function looksLikePath(path) {
  if (!path || path.length > 512 || /^\/\/|:\/\/|[\x00-\x1f]/.test(path)) return false;
  const rooted = /^(~\/|\.{1,2}\/|\/)/.test(path);
  const parts = path.split('/').filter(Boolean);
  if (!parts.length || !/[A-Za-z\u3400-\u9fff]/.test(path)) return false;
  const last = parts[parts.length - 1];
  const ext = /[^.]\.([A-Za-z0-9]{1,12})$/.exec(last)?.[1]?.toLowerCase();
  const known = Boolean(ext && EXTENSIONS.has(ext)) || BARE_NAMES.test(last);
  if (parts.length === 1 && !rooted) return known;
  if (!rooted && DOMAIN.test(parts[0])) return false;
  // “and/or”“读/写”“3/4”这类只有一个斜杠又没有扩展名的，不当作路径。
  return known || path.endsWith('/') || (rooted ? parts.length >= 2 : parts.length >= 3) || (parts.length >= 2 && /^\.[\w-]+/.test(last));
}

/** 在一段普通文字里找候选。返回 [{start, end, path, line, lineEnd}]。 */
export function findPaths(text) {
  const found = [];
  for (const m of text.matchAll(TOKEN)) {
    let raw = m[0].replace(/[.:]+$/, '');
    let start = m.index;
    if (raw.includes('://') || raw.includes('@') && !raw.includes('/')) continue;
    // “请看docs/a.md”：中文紧挨着路径时，把开头的中文去掉再试一次。
    const head = CJK_HEAD.exec(raw)?.[0].length || 0;
    const options = head ? [0, head] : [0];
    // 文件名本身可能含冒号，所以带行号时先按完整名字确认，再按去掉行号的确认。
    const hits = options.flatMap((cut) => {
      const text = raw.slice(cut);
      const { path, line, end } = splitLine(text);
      if (!looksLikePath(path)) return [];
      const span = { start: start + cut, end: start + raw.length };
      return [...(line ? [{ ...span, path: text, line: 0, lineEnd: 0 }] : []), { ...span, path, line, lineEnd: end }];
    });
    if (hits.length) found.push(hits);
  }
  return found;
}

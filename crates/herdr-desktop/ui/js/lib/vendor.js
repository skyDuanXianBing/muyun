// 第三方库按需加载。库的来源、版本和许可证见 vendor/README.md。
const BASE = 'vendor/';
const LIBS = {
  markdown: { src: 'markdown-it/markdown-it.umd.min.js', global: 'markdownit' },
  purify: { src: 'dompurify/purify.min.js', global: 'DOMPurify' },
  highlight: { src: 'highlight/highlight.min.js', global: 'hljs' },
  katex: { src: 'katex/katex.min.js', css: 'katex/katex.min.css', global: 'katex' },
  mermaid: { src: 'mermaid/mermaid.min.js', global: 'mermaid' },
};
const loading = new Map();

/** 已经加载好就同步返回，否则返回 undefined。 */
export const ready = (name) => globalThis[LIBS[name].global];

export function load(name) {
  if (!loading.has(name)) {
    const lib = LIBS[name];
    loading.set(name, new Promise((done, fail) => {
      if (lib.css) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: BASE + lib.css }));
      const script = Object.assign(document.createElement('script'), { src: BASE + lib.src });
      script.onload = () => done(globalThis[lib.global]);
      script.onerror = () => { loading.delete(name); fail(new Error(`无法加载 ${lib.src}`)); };
      document.head.append(script);
    }));
  }
  return loading.get(name);
}

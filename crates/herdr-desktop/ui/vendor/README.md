# 第三方库

从 npm 官方包里取出的原文件，没有改动。页面按需加载（`js/lib/vendor.js`），运行时不访问网络。
升级时整目录替换，更新下表，再跑一遍 `tests/`。

| 目录 | 版本 | 用途 | 许可 | 体积 | npm 包 tgz 的 sha256 |
|---|---|---|---|---:|---|
| `markdown-it/` | markdown-it 15.3.0 | 解析 Markdown | MIT | 103 KB | `f3991d2a0d1032410565d3340fbce5ea4529490f230a94dc5554ec9e6faa2710` |
| `dompurify/` | dompurify 3.5.2 | 清洗 HTML | Apache-2.0（双许可取其一） | 32 KB | `a246b080ef20370b5700c0c6aa49290c31b16ac71fe4a5d4eac84db691d363a0` |
| `highlight/` | @highlightjs/cdn-assets 11.13.0 | 代码高亮，含常用语言 | BSD-3-Clause | 134 KB | `8e4c711599f5dc4fb4000ab3c3d4fe5ae6d5057405c7e8f99eea7850fa8c3f8c` |
| `katex/` | katex 0.19.5 | 公式 | MIT | 约 596 KB，含字体 | `2b4dc3db41fe2f88e150c94dd1d75452c76c223cdecb285f494b74ee4f4272b2` |
| `mermaid/` | mermaid 13.0.0 | 图和图表 | MIT | 2.5 MB | `b53f1c4cf2da9c6c17fc1f09c47e5468a53df95b946bf971de53fcd675e0400f` |

Mermaid 的打包文件里还包含 d3 等依赖，其中有 ISC 许可的，声明见 `mermaid/THIRD_PARTY_NOTICES`。
发布应用时，各目录的许可文件要一起带上。

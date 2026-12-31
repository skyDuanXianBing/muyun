# 参与牧云

谢谢你愿意帮忙。这里是牧云的仓库，不是 herdr 官方仓库。只在牧云里出现的问题，请不要报到 herdr 那边。

## 报告问题

请写清：

1. 牧云的版本、macOS 版本、芯片（Apple 或 Intel）
2. 用的是哪种 agent、什么版本
3. 怎么操作会出现，你看到了什么，原本应该怎样

**截图和日志里可能有会话内容、文件路径或密钥，贴出来之前请先遮掉。**

## 提交改动

- 较大的改动请先开 issue 说一下想法，免得白做。
- 一次提交只做一件事。提交说明用小写英文的 conventional commit 格式，如 `fix: keep the draft when the window closes`。
- 改了界面，请先重新生成演示页，再跑界面检查：

  ```bash
  cd crates/herdr-desktop/ui
  node tools/build-demo.mjs
  node tests/run.mjs
  swift tests/webkit.swift "$PWD"
  ```

- 改了 Rust，请运行：

  ```bash
  cargo fmt --check
  cargo clippy --locked -p herdr -p herdr-desktop -- -D warnings
  cargo test --locked -p herdr-desktop
  ```

- 测试和截图只用编出来的数据，不要用真实会话。

代码约定见 [AGENTS.md](AGENTS.md)。提交的内容按 [Apache-2.0](LICENSE) 许可证发布。

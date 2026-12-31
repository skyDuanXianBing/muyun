<div align="center">

<img src="docs/muyun/images/icon.png" width="112" alt="牧云图标">

# 牧云 Muyun

在一个 Mac 窗口里，看住你所有的编程 agent。

[**下载**](https://github.com/skyDuanXianBing/muyun/releases/latest) · [安装](#安装) · [常见问题](#常见问题) · [从源码构建](#从源码构建) · [English](README.en.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/muyun/images/main-dark.webp">
  <img src="docs/muyun/images/main-light.webp" alt="牧云主界面：左边是分组、项目和运行中的会话，右边是聊天和一张等待确认的卡片">
</picture>

> 牧云基于 [herdr](https://github.com/herdrdev/herdr)（Apache-2.0）修改而来，**不是 herdr 的官方版本**。
> 本页图片里的项目和对话都是编出来的演示数据。

## 它解决什么问题

编程 agent 大多跑在终端里。同时开几个以后，很难一眼看出哪个跑完了、哪个停下来等你点头，以前聊过的也不好找。

牧云把它们放进同一个窗口：按项目列出会话，标出每个会话的状态，用聊天的样子显示内容。agent 仍然跑在它自己的终端里，随时可以切过去看原样。

## 功能

### 一眼看清谁在跑、谁在等你

<img src="docs/muyun/images/sidebar.webp" width="230" align="right" alt="左栏：项目分组在上，运行中的会话在下，其中一个文件夹收成了一行">

- **按颜色分组**：项目可以归组、拖动排序，也可以改名和收起。
- **运行中的单独列出**：按文件夹排好，位置不会跳来跳去；一个文件夹里有好几个会话时可以收成一行，只显示最要紧的状态。这一块和上面的项目之间有条线，上下拖就能调高矮。
- **历史会话还在**：以前的会话按项目列出，点开就能看，接着打字就能恢复。
- **归档和移除只改牧云的显示**，不会删除 agent 自己的会话记录。

### 确认之前，先看清楚要做什么

agent 想运行命令或改文件时，聊天里会出现确认卡片，写明命令、位置和改动。放宽权限的选项要再确认一次；内容读不完整时，牧云不让你点允许，请你去终端看。

<br clear="right">

### 看改动，直接写意见

<img src="docs/muyun/images/changes.webp" alt="右侧面板显示一个文件的增删对比">

还没提交的改动按文件列出，可以逐个暂存或还原。在某一行写下意见，再一起放进输入框发给 agent。

### 文件、图表就在旁边打开

<img src="docs/muyun/images/preview.webp" alt="聊天里的柱状图，旁边是带时序图和表格的 Markdown 文档">

聊天里提到的文件点一下就在右边打开。支持 Markdown、代码、表格、图片、PDF 和网页，也能画出 Mermaid 图和数学公式。文件变了会提示并更新。

<img src="docs/muyun/images/charts.webp" alt="CSV 文件显示成表格">

### 换模型、排队、下一句

<img src="docs/muyun/images/model.webp" alt="输入框上方的模型菜单">

- 在输入框旁边换模型、推理强度和确认方式。能换哪些由各个 agent 决定，换不了的不显示。
- agent 还在忙时可以接着写，消息会排队，到时候再发。
- 没发出去的文字会保存成草稿，关掉窗口也不丢。

### 键盘够用

<img src="docs/muyun/images/palette.webp" alt="命令面板">

<kbd>⇧⌘P</kbd> 打开命令面板，<kbd>⌘K</kbd> 搜索会话和项目，<kbd>⌘P</kbd> 找文件，<kbd>⇧⌘G</kbd> 看改动，<kbd>⌘/</kbd> 查看全部快捷键。

另外还有：深色和浅色外观、把会话放进单独的窗口、预览本机网页，以及默认关闭的完成提醒。

## 支持谁

| agent | 说明 |
|---|---|
| Codex | 命令行版，需要自己安装并登录 |
| Pi | 命令行版，需要自己安装并登录 |
| 容器版 ccN | 用 `ccenv` 装在 Docker 里的 Claude Code，如 cc60、cc101。编号自动识别，几个就显示几个 |

本机直接安装的 Claude Code **暂不支持**聊天显示。其他命令行 agent 可以在 herdr 的终端界面里使用，但不会显示成聊天。

## 安装

### 1. 准备

- macOS 14 或更新的版本
- 至少装好并登录上面的一种 agent
- 看改动和克隆项目要用 Git。没装过的话，在终端运行 `xcode-select --install`
- 只有用容器版 ccN 才需要 Docker

已经在用官方 herdr 的，请先看[这一条](#我已经装了官方-herdr能一起用吗)。

### 2. 下载

到[发布页](https://github.com/skyDuanXianBing/muyun/releases/latest)下载对应的文件。不确定是哪种芯片，点屏幕左上角的苹果菜单 →“关于本机”查看。

| “关于本机”里写的 | 下载 |
|---|---|
| 芯片：Apple M1、M2、M3…… | `Muyun-1.0.2-macos-arm64.zip` |
| 处理器：Intel | `Muyun-1.0.2-macos-x86_64.zip` |

Intel 版没有在真正的 Intel Mac 上试过，遇到问题请告诉我们。

想核对下载是否完整，把 `SHA256SUMS` 下载到同一个文件夹，在那里运行：

```bash
shasum -a 256 --check --ignore-missing SHA256SUMS
```

### 3. 放行

解压后，把 `Muyun.app` 拖进“应用程序”。

牧云没有经过 Apple 公证，第一次打开会被 Mac 拦住。确认是从上面的发布页下载的，再用下面任一种方法放行。

**用终端**（一次放行整个应用）：

```bash
xattr -dr com.apple.quarantine /Applications/Muyun.app
```

**用系统设置**：先双击打开一次，被拦后点“完成”；再到“系统设置 → 隐私与安全性”，在页面下方找到牧云，点“仍要打开”。

### 4. 打开牧云

双击打开，再按 <kbd>⌘O</kbd> 添加一个项目文件夹，就可以开始了。

agent 都跑在牧云自带的后台里。后台没在运行时，牧云打开后会自动启动它，重启电脑后也一样。退出牧云不会停掉后台，正在运行的 agent 会继续。

## 常见问题

### 打开后显示“没能连接后台服务”

先看页面上写的原因，处理后点“重试”：

- **已有后台是官方 herdr，或版本不兼容**：照[下一条](#我已经装了官方-herdr能一起用吗)处理。
- **后台没有响应或启动超时**：稍等一会儿再重试。
- **启动失败或找不到后台程序**：确认 `Muyun.app` 已经拖进“应用程序”，再重新打开。
- **后台地址无法访问**：检查 `~/.config/herdr` 文件夹的权限。

### 我已经装了官方 herdr，能一起用吗

不能同时运行。两者用同一个配置文件夹和同一个后台地址，而官方后台没有牧云需要的一些接口。

如果官方后台或不兼容的旧后台正在运行，牧云不会接管，也不会停止或替换它。想改用牧云：

1. 保存好里面正在做的事。
2. 在终端运行 `herdr server stop`，退出原来的后台。**里面正在运行的程序会一起结束。**
3. 回到牧云，点“重试”。牧云会启动自带的后台。

### 怎么更新

到[发布页](https://github.com/skyDuanXianBing/muyun/releases/latest)下载新版本，退出牧云，再替换“应用程序”里的旧版本。

已经在运行的后台不会跟着换。要用上新版后台，先保存好正在做的事，运行下面的命令，再打开牧云。**后台里正在运行的程序会一起结束。**

```bash
/Applications/Muyun.app/Contents/MacOS/herdr server stop
```

牧云不会自动更新。运行自带的 `herdr update` 也不会替换程序，只会提示你去牧云发布页。

### 能自动装到 SSH 远程电脑上吗

不能。牧云自带的 herdr 不支持通过 SSH 自动安装到远程电脑。

### 看不到 Codex 或 Pi

先在终端里确认能直接运行 `codex` 或 `pi`，并且已经登录。

### 看不到容器版 ccN

先确认 Docker 已经启动，并且在终端里能打开对应的编号，如 `cc101`。

### 怎么卸载

先保存好正在做的事并退出牧云，再运行 `/Applications/Muyun.app/Contents/MacOS/herdr server stop` 停掉后台，然后删除应用。牧云自己的设置和草稿在 `~/Library/Application Support/local.muyun.desktop`，附件缓存在 `~/Library/Caches/local.muyun.desktop`，可以一起删除。agent 的会话记录不在这里，不受影响。

## 隐私

下面几条都是照代码核对过的：

- **牧云没有账号，也没有统计和上报**。
- **界面本身不能访问网络**。聊天里的外部图片不会加载，链接要你点了才用浏览器打开。网页预览只能打开本机地址。
- **会话记录留在原处**。牧云读取各个 agent 存在本机的记录，不会上传。读取容器版 ccN 的历史时，如果需要另开容器，用的是断网、只读、用完即删的临时容器。
- **草稿只存文字**，放在本机，只有你的账号能读，30 天后过期。

- **默认不检查更新**。自带的后台不会检查新版本，也不会下载 agent 识别规则。

会访问网络的有这些：

- **agent 自己**：它们照常连接各自的服务，发什么由它们决定。
- **克隆项目**：Git 会连接你填的地址。
- **你自己打开的更新检查**：在 `~/.config/herdr/config.toml` 里把下面的开关设为 `true` 并重启后台后，后台会定期访问 `herdr.dev`。`version_check` 检查 herdr 新版本，`manifest_check` 下载 agent 识别规则，两个都不会替换程序。以前用过官方 herdr、已经打开过的，会沿用原来的设置。

  ```toml
  [update]
  version_check = true
  manifest_check = true
  ```

## 从源码构建

需要 macOS 14 或更新版本、Xcode 命令行工具、[Rust](https://rustup.rs)（版本由 `rust-toolchain.toml` 指定）和 [Zig 0.16.0](https://ziglang.org/download/)。

```bash
git clone https://github.com/skyDuanXianBing/muyun.git
cd muyun
HERDR_BUILD_CHANNEL=preview HERDR_BUILD_ID=local sh crates/herdr-desktop/packaging/build-app.sh
```

完成后应用在 `target/Muyun.app`。

只想看看界面，不用编译：双击 `crates/herdr-desktop/ui/demo.html`，里面全是演示数据。界面代码的说明见 [ui/README.md](crates/herdr-desktop/ui/README.md)，参与方式见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 致谢与许可证

牧云建立在 [herdr](https://github.com/herdrdev/herdr) 之上，后台、终端和 agent 识别都来自它。感谢 herdr 的作者和贡献者。终端显示用的是 [Ghostty](https://github.com/ghostty-org/ghostty) 的 libghostty-vt。界面用到的其他开源库见[清单](crates/herdr-desktop/ui/vendor/README.md)。

本项目按 [Apache-2.0](LICENSE) 许可证发布，herdr 的版权归原作者所有。来源说明见 [NOTICE](NOTICE)，改过和新增的文件见 [MODIFICATIONS.md](MODIFICATIONS.md)。

牧云是独立项目，与 herdr、OpenAI、Anthropic、Pi、Docker 和 Apple 都没有关联，也没有得到它们的认可。文中的产品名称只用来说明支持什么，商标归各自所有者。

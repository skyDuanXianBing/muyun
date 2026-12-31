<div align="center">

<img src="docs/muyun/images/icon.png" width="112" alt="Muyun icon">

# Muyun 牧云

Keep an eye on all your coding agents in one Mac window.

[**Download**](https://github.com/skyDuanXianBing/muyun/releases/latest) · [Install](#install) · [FAQ](#faq) · [Build from source](#build-from-source) · [简体中文](README.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/muyun/images/main-dark.webp">
  <img src="docs/muyun/images/main-light.webp" alt="Muyun main window: groups, projects and running sessions on the left, a chat with a card waiting for approval on the right">
</picture>

> Muyun is a modified version of [herdr](https://github.com/herdrdev/herdr) (Apache-2.0). It is **not an official herdr release**.
> The app's interface is in Chinese only for now. All projects and chats in these pictures are made-up demo data.

## What it is for

Most coding agents live in a terminal. Once you have several open, it is hard to tell which one has finished and which one is waiting for your approval, and old conversations are hard to find.

Muyun puts them in one window. It lists sessions by project, shows the state of each one, and displays the conversation as a chat. Each agent still runs in its own terminal, and you can switch to that terminal at any time.

## Features

### See who is working and who is waiting

<img src="docs/muyun/images/sidebar.webp" width="230" align="right" alt="Sidebar with project groups on top and running sessions below, one folder collapsed to a single row">

- **Color groups**: group projects, drag to reorder, rename and collapse.
- **Running sessions have their own list**: sorted by folder, in a fixed order. A folder with several sessions collapses to a single row that shows the most urgent state. Drag the line above this list to change its height.
- **Past sessions stay available**: they are listed by project. Open one to read it, and send a message to resume it.
- **Archiving and removing only change what Muyun shows.** The agent's own session records are not deleted.

### Read before you approve

When an agent wants to run a command or edit a file, a card in the chat shows the command, the folder and the change. Options that loosen permissions ask again. If Muyun cannot read the full request, it does not let you approve it and sends you to the terminal.

<br clear="right">

### Review changes and leave comments

<img src="docs/muyun/images/changes.webp" alt="Side panel showing the diff of one file">

Uncommitted changes are listed by file, and you can stage or revert them one at a time. Write comments on a line, then put them all into the message box for the agent.

### Open files and charts next to the chat

<img src="docs/muyun/images/preview.webp" alt="A bar chart in the chat next to a Markdown document with a sequence diagram and a table">

Click a file mentioned in the chat to open it on the right. Muyun shows Markdown, code, tables, images, PDF and web pages, and draws Mermaid diagrams and math. When a file changes, the view tells you and updates.

<img src="docs/muyun/images/charts.webp" alt="A CSV file shown as a table">

### Switch models and queue messages

<img src="docs/muyun/images/model.webp" alt="Model menu above the message box">

- Change the model, reasoning effort and approval mode next to the message box. Each agent decides what can be changed; anything it does not offer is not shown.
- Keep writing while the agent is busy. Messages wait in a queue.
- Unsent text is saved as a draft, even if you close the window.

### Use the keyboard

<img src="docs/muyun/images/palette.webp" alt="Command palette">

<kbd>⇧⌘P</kbd> opens the command palette, <kbd>⌘K</kbd> searches sessions and projects, <kbd>⌘P</kbd> finds files, <kbd>⇧⌘G</kbd> shows changes, and <kbd>⌘/</kbd> lists every shortcut.

There are also light and dark themes, separate windows for single sessions, a preview for local web pages, and notifications, which are off by default.

## Supported agents

| Agent | Notes |
|---|---|
| Codex | Command-line version. Install it and sign in yourself |
| Pi | Command-line version. Install it and sign in yourself |
| Containerized ccN | Claude Code installed in Docker with `ccenv`, such as cc60 or cc101. Numbers are detected automatically |

Claude Code installed directly on your Mac is **not supported** in the chat view yet. Other command-line agents still work in herdr's terminal interface, but do not appear as chats.

## Install

### 1. Before you start

- macOS 14 or later
- At least one agent from the table above, installed and signed in
- Git, for reviewing changes and cloning projects. If you do not have it, run `xcode-select --install` in Terminal
- Docker, only if you use containerized ccN

If you already use the official herdr, read [this answer](#i-already-have-the-official-herdr-can-i-use-both) first.

### 2. Download

Get the file for your Mac from the [releases page](https://github.com/skyDuanXianBing/muyun/releases/latest). To check your chip, open the Apple menu and choose About This Mac.

| About This Mac says | Download |
|---|---|
| Chip: Apple M1, M2, M3… | `Muyun-1.0.1-macos-arm64.zip` |
| Processor: Intel | `Muyun-1.0.1-macos-x86_64.zip` |

The Intel build has not been tried on a real Intel Mac. Please tell us if something goes wrong.

To verify the download, put `SHA256SUMS` in the same folder and run this there:

```bash
shasum -a 256 --check --ignore-missing SHA256SUMS
```

### 3. Allow it to open

Unzip the file and drag `Muyun.app` into Applications.

Muyun is not notarized by Apple, so macOS blocks it the first time. Make sure you downloaded it from the releases page above, then use one of these methods.

**In Terminal** (allows the whole app at once):

```bash
xattr -dr com.apple.quarantine /Applications/Muyun.app
```

**In System Settings**: double-click the app once and choose Done when it is blocked. Then open System Settings → Privacy & Security, find Muyun near the bottom, and choose Open Anyway.

### 4. Open Muyun

Double-click the app, then press <kbd>⌘O</kbd> to add a project folder.

Agents run in the background service that comes with Muyun. If the service is not running, Muyun starts it when you open the app, including after you restart your Mac. Quitting Muyun does not stop the service, so your agents keep going.

## FAQ

### Muyun says “没能连接后台服务” (could not connect to the background service)

Check the reason shown on the page, fix it, then choose 重试 (Retry):

- **The running service is the official herdr or an incompatible version** (官方 Herdr 或版本不兼容): follow [the next answer](#i-already-have-the-official-herdr-can-i-use-both).
- **The service did not respond or took too long to start** (没有响应 or 超时): wait a moment and retry.
- **The service failed to start or was not found** (启动失败 or 没有找到): make sure `Muyun.app` is in Applications, then open it again.
- **The service address cannot be accessed** (地址被占用或无法访问): check the permissions of the `~/.config/herdr` folder.

### I already have the official herdr. Can I use both?

Not at the same time. They share one configuration folder and one service address, and the official service lacks some of the interfaces Muyun needs.

If the official service or an incompatible older one is running, Muyun does not take it over, stop it or replace it. To switch to Muyun:

1. Save your work.
2. Run `herdr server stop` in Terminal to quit the existing service. **This also ends the programs running inside it.**
3. Go back to Muyun and choose 重试 (Retry). Muyun starts its own service.

### How do I update?

Download the new version from the [releases page](https://github.com/skyDuanXianBing/muyun/releases/latest), quit Muyun, and replace the old copy in Applications.

A service that is already running stays on the old version. To use the new one, save your work, run this command, then open Muyun. **This also ends the programs running inside the service.**

```bash
/Applications/Muyun.app/Contents/MacOS/herdr server stop
```

Muyun does not update itself. The bundled `herdr update` command does not replace the app either; it only points you to the Muyun releases page.

### Can it install itself on a remote machine over SSH?

No. The herdr bundled with Muyun does not support automatic installation over SSH.

### Codex or Pi does not show up

Check that `codex` or `pi` runs in Terminal and that you are signed in.

### Containerized ccN does not show up

Check that Docker is running and that the command, such as `cc101`, opens in Terminal.

### How do I uninstall?

Save your work and quit Muyun. Run `/Applications/Muyun.app/Contents/MacOS/herdr server stop`, then delete the app. Muyun keeps its settings and drafts in `~/Library/Application Support/local.muyun.desktop` and cached attachments in `~/Library/Caches/local.muyun.desktop`. You can delete both. Your agents' session records are stored elsewhere and are not affected.

## Privacy

We checked each of these against the code:

- **Muyun has no accounts, analytics or reporting.**
- **The interface itself cannot access the network.** Remote images in chats are not loaded, and links open in your browser only when you click them. The web preview only opens addresses on your own Mac.
- **Session records stay where they are.** Muyun reads the records each agent keeps on your Mac and does not upload them. If it needs a container of its own to read ccN history, that container is temporary, read-only and has no network.
- **Drafts contain text only.** They are stored on your Mac, readable only by your user account, and expire after 30 days.

- **Update checks are off by default.** The bundled service does not check for new versions or download agent detection rules.

These parts do use the network:

- **The agents themselves** connect to their own services as usual and decide what to send.
- **Cloning a project** makes Git connect to the address you enter.
- **Update checks, if you turn them on.** Set the options below to `true` in `~/.config/herdr/config.toml` and restart the service. It then contacts `herdr.dev` regularly. `version_check` looks for new herdr versions and `manifest_check` downloads agent detection rules. Neither replaces the app. If you turned these on earlier for the official herdr, that setting still applies.

  ```toml
  [update]
  version_check = true
  manifest_check = true
  ```

## Build from source

You need macOS 14 or later, the Xcode command line tools, [Rust](https://rustup.rs) (the version is set in `rust-toolchain.toml`) and [Zig 0.16.0](https://ziglang.org/download/).

```bash
git clone https://github.com/skyDuanXianBing/muyun.git
cd muyun
HERDR_BUILD_CHANNEL=preview HERDR_BUILD_ID=local sh crates/herdr-desktop/packaging/build-app.sh
```

The app is written to `target/Muyun.app`.

To look at the interface without building, open `crates/herdr-desktop/ui/demo.html`. It contains only demo data. See [ui/README.md](crates/herdr-desktop/ui/README.md) (in Chinese) for the interface code and [CONTRIBUTING.md](CONTRIBUTING.md) for how to take part.

## Credits and license

Muyun is built on [herdr](https://github.com/herdrdev/herdr), which provides the background service, the terminals and agent detection. Thank you to its author and contributors. Terminal display uses libghostty-vt from [Ghostty](https://github.com/ghostty-org/ghostty). Other libraries used by the interface are [listed here](crates/herdr-desktop/ui/vendor/README.md).

This project is released under [Apache-2.0](LICENSE). Copyright in herdr remains with its authors. See [NOTICE](NOTICE) for the origin of the code and [MODIFICATIONS.md](MODIFICATIONS.md) for the files that were changed or added.

Muyun is an independent project. It is not affiliated with or endorsed by herdr, OpenAI, Anthropic, Pi, Docker or Apple. Product names are used only to say what is supported, and trademarks belong to their owners.

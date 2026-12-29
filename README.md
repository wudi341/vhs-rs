# VHS-RS

用 Rust 运行 [Charmbracelet VHS](https://github.com/charmbracelet/vhs) 的 Tape 脚本。可执行文件名为 `vhs`。每次录制都在真实伪终端里启动一个 Shell，解析 ANSI/VT 输出，用 CPU 绘制字体和窗口，支持无图形界面的 CI 环境。

![由 examples/showcase.tape 录制的终端示例](assets/showcase.gif)

[录制脚本](examples/showcase.tape) · [兼容性与验证](docs/compatibility.md) · [命令手册](assets/manual.txt) · [许可说明](THIRD_PARTY.md)

0.1.1 对照 [VHS v2.0.1](https://github.com/charmbracelet/vhs/tree/v2.0.1) 实测了全部 109 份上游 Tape。106 份正常脚本均产出媒体，3 份错误脚本按预期失败。见[逐例结果](docs/upstream-v2.0.1.csv)、[字形对照图](docs/glyph-comparison.png)和[测试条件与已知差异](docs/compatibility.md)。

## 开始使用

项目使用 Rust Stable 和 Edition 2024。安装 [rustup](https://rustup.rs/) 和本机的 C 工具链后，在项目根目录运行以下命令。

```sh
cargo build --release --locked
cargo run --release --locked -- new hello.tape
cargo run --release --locked -- validate hello.tape
cargo run --release --locked -- hello.tape
```

打开当前目录的 `hello.gif` 即可查看结果。也可以用 `cargo install --path . --locked` 安装到 Cargo 的可执行文件目录。如果系统上已有同名的 Go 版 VHS，可以先直接运行 `target/release/vhs` 或 `target\release\vhs.exe`。

本地录制不需要 Chromium、浏览器、ttyd、Go、Node.js 或显示服务器。默认构建包含 SSH 客户端和服务端。只需要本地功能时用 `cargo build --release --no-default-features --locked`。

| 功能 | 运行时需要 |
| --- | --- |
| 校验、创建模板、查看主题和手册 | `vhs` |
| GIF、PNG 截图、PNG 序列、文本快照 | 可用的 Shell 和脚本自身调用的程序 |
| MP4、WebM | 另需 PATH 中的 FFmpeg，分别支持 libx264 和 libvpx-vp9 |
| 图片边距 | PNG 直接解码，其他格式调用 FFmpeg |
| 中文、日文、韩文和表情 | 系统中覆盖相应字符的字体，如 Noto Sans CJK、Noto Color Emoji |
| `record` | 支持交互的终端 |
| `serve`、`publish` | 包含 `ssh` 特性的构建及可用网络 |

**只运行自己信任的脚本。** `Type`、`Enter` 等命令可以在本机执行任意 Shell 操作。检查 `Source` 引用的内容。`Hide` 控制录制范围，无法阻止命令执行，也不会清屏或隐藏日志里的输入。

**在 CI 中建议加上 `Require bash` 等依赖声明。** 与原版一样，如果选中的 Shell 受支持但可执行文件不在 PATH 中，录制会继续并生成空终端。`Require` 可以让这类任务直接失败。Windows 下使用默认 Shell 时可以写 `Require cmd.exe`。

## 第一份 Tape

把下面的内容保存为 `demo.tape`，执行 `vhs demo`。

```text
Output out/demo.gif
Output out/demo.txt
Set FontSize 24
Set Width 800
Set Height 360
Set Padding 30
Set Theme "Catppuccin Mocha"

Type "echo Hello" Sleep 200ms Enter
Wait
Screenshot out/result.png
Sleep 1s
```

- 用 `vhs -` 或省略文件名从标准输入读取。`vhs -q demo.tape` 可关闭进度日志。
- 用 `vhs -o result.gif -o result.mp4 demo.tape` 覆盖脚本中的视频和帧目录。文本输出与显式截图仍会保留。相同视频格式以最后一个路径为准。
- 用 `Output frames/` 保存 `frame-text-00001.png` 和 `frame-cursor-00001.png` 两层序列。设置 `LoopOffset` 后，首帧编号随偏移变化。用 `Screenshot image.png` 保存带背景、窗口栏和光标的合成图。
- `Set Framerate` 设置终端采样频率，默认每秒 50 次。GIF、MP4 与 WebM 按对照环境中的原版节拍，每 40 毫秒展示一帧。脚本必须至少经历一次可见采样，否则会报 `no frames`。详见[时序说明](docs/compatibility.md)。
- `Type` 和 `Copy` 会用一个空格连接相邻的字符串，包括跨行书写的字符串。使用引号可保留空格和关键字。组合键示例有 `Ctrl+Alt+Left`、`Alt+.` 和 `Shift+Tab`。数字和时间单位应加引号，如 `Shift+"1"`、`Ctrl+"s"`。
- `vhs validate "examples/*.tape"` 只做语法检查与引用解析。程序可用性、字体、几何冲突等在录制时检查。
- `vhs themes` 按原版习惯将主题名写入标准错误流。`vhs manual` 和 `vhs man` 在终端显示手册，重定向时输出 roff。
- `vhs record -s bash > session.tape` 记录输入，退出 Shell 后生成脚本。回放前添加 `Output` 或传 `-o`。输入记录会包含未回显的密码等敏感数据。
- `vhs completion bash` 生成补全脚本。还支持 fish、zsh 和 powershell。

## 示例

从仓库根目录执行 `vhs examples/脚本名.tape`。输出路径以工作目录为准。

| 脚本 | 验证内容 |
| --- | --- |
| [demo.tape](examples/demo.tape) | 适合改写的最小示例 |
| [showcase.tape](examples/showcase.tape) | 隐藏初始化、主题、彩色字符、截图和多格式编码。需要 Bash 和 FFmpeg |
| [golden.tape](examples/golden.tape) | 引用 [config.tape](examples/config.tape)，检查行列数、中文环境变量和正则等待。需要 Bash 和 stty |
| [editor.tape](examples/editor.tape) | 在 GNU nano 中编辑两行文字，退出时放弃保存。需要 Bash 和 nano |
| [benchmark.tape](examples/benchmark.tape) | 固定尺寸、字体和输入节拍的 GIF 性能样例 |

## SSH 与发布

`vhs publish demo.gif` 将文件发送到上游服务并打印分享链接。`vhs -p demo.tape` 或进程环境中的 `VHS_PUBLISH=true` 会在成功录制 GIF 后发布。只有明确希望公开文件时才使用这些选项。

`vhs serve` 在主机上执行客户端提供的 Tape。**任何获准连接的用户都能以服务进程的权限运行命令。** 使用专用低权限账户或隔离容器，限制可访问的数据和网络，并设置公钥列表。下例要求已有 SSH 公钥。

```sh
VHS_AUTHORIZED_KEYS_PATH="$HOME/.ssh/id_ed25519.pub" vhs serve
# 另一个终端
ssh -T -p 1976 localhost < demo.tape > remote.gif
```

默认绑定 `localhost:1976`。未设置密钥列表时仅允许绑定回环地址，此时同一台机器上的其他用户也能连接。可设置 `VHS_HOST`、`VHS_PORT`、`VHS_KEY_PATH`（默认 `.ssh/vhs_ed25519`）和 `VHS_AUTHORIZED_KEYS_PATH`。密钥列表每行放一把普通的 OpenSSH 公钥，建议用 Ed25519。Unix 上可成对设置非零 `VHS_UID` 和 `VHS_GID` 以切换用户。服务器拒绝 PTY 请求，使用标准输入接收 Tape，按 MP4、WebM、GIF 的顺序只返回一份视频。

## 开发

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo test --locked --no-default-features
```

- `src/tape` 解析命令并保留源位置，`src/config.rs` 解析全局设置与输出目的地。
- `src/pty.rs` 管理 Shell，`src/terminal.rs` 维护终端状态，`src/recorder.rs` 在同一时间线上处理键盘、等待和采样。
- `src/timeline.rs` 合并静态帧并复用未改变的行。网格缓存达到预算后使用临时文件，循环偏移只调整索引。
- `src/render` 选取字体并绘制文字、光标、线框和窗口。`src/output` 写入 PNG、局部调色板 GIF 和 FFmpeg 视频。
- `src/interactive.rs` 生成 Tape。`src/ssh` 负责 SSH 传输。

独立 Rust 实现，基于 MIT 许可证发布。上游项目、主题、字体和第三方组件的许可与来源见 [THIRD_PARTY.md](THIRD_PARTY.md)。

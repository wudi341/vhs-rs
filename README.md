# VHS-RS

Run VHS tapes with a native Rust terminal renderer. The `vhs` CLI records GIFs, PNGs and text without a browser or display server. MP4 and WebM use FFmpeg. See the [English manual](assets/manual.txt) and [security notes](SECURITY.md).

用 Rust 运行 [Charmbracelet VHS](https://github.com/charmbracelet/vhs) 的 Tape 脚本。可执行文件名为 `vhs`。每次录制都在真实伪终端里启动一个 Shell，解析 ANSI/VT 输出，用 CPU 绘制字体和窗口，支持无图形界面的 CI 环境。

![由 examples/showcase.tape 录制的终端示例](assets/showcase.gif)

[录制脚本](examples/showcase.tape) · [兼容性与验证](docs/compatibility.md) · [性能测试](docs/benchmark.md) · [长时间录制](docs/stability.md) · [变更记录](CHANGELOG.md) · [许可说明](THIRD_PARTY.md)

兼容性参照 [VHS v2.0.1](https://github.com/charmbracelet/vhs/tree/v2.0.1)。0.1.2 Linux 完整版实录了[全部 109 份上游示例](docs/recordings-0.1.2.csv)。106 份产出媒体，3 份错误脚本按预期失败。实时调度、应用的随机输出和字体会影响结果。另用固定的候选程序对 20 个末屏案例与 6 个时长案例做了[多轮对照](docs/repeated-recordings.md)，保留了[逐例数据](docs/repeated-v2.0.1.csv)和[已知差异](docs/compatibility.md)。

在[同机对照](docs/benchmark.md)中，按相同节拍输入并生成 GIF 的耗时中位数为 Go 6.45 秒、Rust 2.61 秒。进程树采样峰值 PSS 中位数分别为 221.55 和 16.98 MiB。这个脚本的 Rust GIF 体积大了约 25%。这些数字来自同一台 Linux 主机上的 5 对实录。

## 开始使用

### 使用预编译程序

选择适合平台的压缩包，对照同批 `SHA256SUMS-0.1.2` 核对文件摘要。解压后可直接运行 `vhs`。如果已有同名的 Go 版 VHS，请先使用解压后的完整路径。

| 0.1.2 发行包 | 用途 |
| --- | --- |
| `vhs-rs-0.1.2-linux-x86_64.tar.gz` | Linux x86-64，静态链接 musl，含 SSH |
| `vhs-rs-0.1.2-linux-x86_64-local.tar.gz` | Linux x86-64 本地录制，省去 SSH 服务与发布支持 |
| `vhs-rs-0.1.2-windows-x86_64.zip` | Windows x64 交叉构建，录制需要系统支持 ConPTY，见[验证范围](docs/compatibility.md) |
| `vhs-rs-0.1.2-source.zip` | 源码、测试、示例和发布工具 |

在解压目录中运行下列命令。Windows PowerShell 请把 `./vhs` 换成 `.\vhs.exe`。使用新的文件名，避免覆盖已有脚本或输出。

```sh
./vhs --version
./vhs new hello
./vhs validate hello.tape
./vhs hello
```

### 从源码构建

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
- `Set TypingSpeed` 接受毫秒或秒。`40ms`、`0.04s` 和 `0.04` 等价。不要把毫秒简写成 `m`。分钟可用于 `Sleep`、`Set WaitTimeout` 和按键的 `@time`。
- `Type` 和 `Copy` 会用一个空格连接相邻的字符串，包括跨行书写的字符串。使用引号可保留空格和关键字。组合键示例有 `Ctrl+Alt+Left`、`Alt+.` 和 `Shift+Tab`。数字和时间单位应加引号，如 `Shift+"1"`、`Ctrl+"s"`。
- `Type Home` 会输入文字。文本后要按下 Home 键，请用 `Home 1`。`Home 1` 和 `End` 是本版扩展，生成的脚本在原版 v2.0.1 上无法直接执行。`Env` 值和 `Require` 的程序名建议加引号，尤其是数字开头、保留字及绝对路径。
- 启动交互式程序后，建议用 `Wait+Screen@8s /Tell me a story[.]/` 这样的条件等待应用就绪。把正则换成目标程序的提示文字。若逐键输入会触发编辑器快捷键，保留非零的键入间隔。`Type@0ms` 逐键写入，但应用可能一次读走多个字符。
- `vhs validate "examples/*.tape"` 只做语法检查与引用解析。程序可用性、字体、几何冲突等在录制时检查。
- `vhs themes` 按原版习惯将主题名写入标准错误流。`vhs manual` 和 `vhs man` 在终端显示手册，重定向时输出 roff。
- 录制日志按标准输出的终端能力着色，独立于 Tape 的 `Set Theme`。Unix 上的交互式终端若不响应背景色和光标查询，最多等待约 5 秒。用 `NO_COLOR=1` 可禁用颜色和查询，`CLICOLOR_FORCE=1` 可为管道输出启用 ANSI 颜色，`-q` 可关闭录制进度。
- `vhs record -s bash > session.tape` 记录输入，退出 Shell 后生成脚本。回放前添加 `Output` 或传 `-o`。输入记录会包含未回显的密码等敏感数据。
- `vhs completion bash` 生成补全脚本。还支持 fish、zsh 和 powershell。

## 示例

从仓库根目录执行 `vhs examples/脚本名.tape`。输出路径以工作目录为准。

| 脚本 | 验证内容 |
| --- | --- |
| [demo.tape](examples/demo.tape) | 适合改写的最小示例 |
| [wait.tape](examples/wait.tape) | 等待一整行输出，用 `\Q…\E` 匹配字面量，再截取终端画面 |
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

原生录制测试、上游对照和发版步骤见[兼容性说明](docs/compatibility.md)、[发布指南](docs/release.md)及[安全说明](SECURITY.md)。

## 作者与许可

由 [wzx](https://github.com/wudi341) 和 VHS-RS 贡献者维护，采用 [MIT 许可证](LICENSE)。这是独立的 Rust 实现，与 Charmbracelet 没有隶属关系。感谢原版 VHS、主题、字体与终端生态的作者。许可文本及出处见 [THIRD_PARTY.md](THIRD_PARTY.md)。

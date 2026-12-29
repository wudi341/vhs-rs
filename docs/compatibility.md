# 兼容性与验证

对照版本为 [Charmbracelet VHS v2.0.1](https://github.com/charmbracelet/vhs/releases/tag/v2.0.1)，提交 `7952ba1889d6a4349a1e70f4d5c2d00d731dad7a`。使用该版本的 Linux x86-64 发布程序进行对照，已用发布页的 SHA-256 校验表核验。测试环境为 Debian 13、Rust Stable 1.101.0 和 FFmpeg 7.1.5。

## 覆盖范围

| 领域 | 已实现的行为 |
| --- | --- |
| CLI | 文件、自动追加 `.tape`、标准输入、`-q`、`-o`、`-p`、`new`、`validate`、`themes`、`manual`/`man`、`record`、`publish`、`serve` 和补全脚本 |
| 解析 | 单行多条命令、行尾注释、单双引号、反引号、JSON、带转义分隔符的正则、毫秒/秒/分钟、`@time`、重复次数、源文件位置 |
| 交互 | `Type`、普通按键、方向键、组合键、粘贴、历史滚动、`Wait+Line`、`Wait+Screen`、隐藏/显示和显式截图 |
| 会话 | 通过 PTY 启动 Shell，子进程独立环境，`TERM=xterm-256color`，真彩色、256 色、备用屏幕、光标形状、光标闪烁和尺寸查询 |
| 布局 | 以像素或字符格设定尺寸，按字体度量计算网格，内外边距、图片背景、四种窗口栏、圆角、字距与行距 |
| 输出 | 原生 GIF 与 PNG，文本快照，PNG 文字层与光标层，FFmpeg H.264 MP4 与 VP9 WebM，帧率、播放倍率与循环偏移 |
| 资源 | 348 个上游主题、局部 JSON 主题、系统字体与嵌入式等宽字体回退、字形缓存、相邻帧共享行、超出缓存预算时使用临时文件 |

## 复现对照

`tests/upstream.rs` 的两个测试使用本地上游目录和独立的参考程序。第一项只调用 `validate` 与 `themes`，不会运行上游示例中的 Shell 命令。第二项在 Unix 上运行测试内置的 Bash 脚本，要求两版程序都能找到 FFmpeg、Bash 和 stty。

```sh
export VHS_UPSTREAM_ROOT=/path/to/vhs-v2.0.1
export VHS_REFERENCE_BIN=/path/to/reference/vhs
cargo test --locked --test upstream -- --ignored --nocapture
cargo test --locked --test cli installed_shells -- --ignored --nocapture
```

最后一条命令按 PATH 探测 Shell 并逐个启动。为了让回归测试不依赖开发机的配置，测试使用临时 HOME。可选工具缺失时对应的检查会跳过，特别是 FFmpeg、ffprobe、OpenSSH、ssh-keygen 和附加 Shell。

- **脚本和主题**。对比全部 109 份上游示例，双方都接受 108 份，只拒绝故意写错的 `examples/errors/parser.tape`。主题清单按名称与顺序逐项对照通过。语法通过并不保证运行示例所需的命令已经安装。
- **终端行为**。30 列 × 8 行样例的 `stty size`、标准输出、标准错误、文本快照和截图尺寸对照通过。GNU nano 的编辑、光标移动、退出和恢复主屏幕也做了实际录制。相同字体和配置下，使用 ImageMagick `compare -metric RMSE` 得到的归一化截图差异在这两组样例中分别约为 0.26% 和 0.34%。
- **录制范围**。实录并完整解码 44 份上游示例，覆盖 `examples/commands`、`decorations`、`env`、`settings`（跳过 Windows 专属的 `set-shell-cmd.tape`）、`demo.tape` 和 `screenshot.tape`。其余示例不计入运行验证。多 Shell 集成测试在 Linux 的 Bash、Zsh、Fish、Nushell、PowerShell Core、Xonsh、OSH、sh、dash 和 ksh 上检查键入、执行、等待结果和返回提示符。
- **媒体验证**。用 ffprobe 检查视频编码、分辨率和时长。原生 GIF 解码测试覆盖调色板切换、透明差分区域、长停顿和累积时间舍入。对 MP4 和 WebM，奇数宽高在右侧或下侧补一个像素。PNG 和 GIF 保留原尺寸。
- **发布与服务**。使用本机模拟接收端核对上传字节、认证、链接返回和主机密钥变化。使用 OpenSSH 客户端验证授权与拒绝连接、脚本错误和视频回传。没有向公共发布服务上传文件。
- **平台**。在 Linux x86-64 运行了录制、编码与集成测试。Windows x64 构建了 PE 可执行文件。macOS arm64 做了交叉编译检查。Windows 与 macOS 的原生运行结果需要在对应系统上验证。仓库内的 CI 为三个平台设置了独立测试任务。

## 行为细节与边界

1. 每次 Tape 都在当前工作目录的真实 Shell 中运行。`Env` 只传给该次 Shell，`Require` 在启动前检查。输出和输入路径采用当前工作目录。`Source` 在当前目录找不到时还会查找引用方所在目录。被引用文件的 `Output` 会被忽略，嵌套引用会报错。
2. `Set Shell` 与 `Env` 在启动前生效。将其他全局设置和 `Require` 放在第一条动作或 `Env` 之前。运行中只允许更改 `TypingSpeed`。`Width` 与 `Columns`、`Height` 与 `Rows` 分别互斥。默认画布 1200 × 600，字号 22，内边距 60，50 FPS，每键 50 ms。
3. `Wait` 默认在光标行查找 `/>$/`，超时 15 秒。`Wait+Screen` 查找可见屏幕，包含滚动后的历史行。使用 Rust regex，部分 Go 正则转义与 Unicode 规则存在差异。正则可能匹配刚刚键入的命令，匹配输出时可以用换行或 `(?m)` 限定整行。
4. `Hide` 停止定时取帧和文本快照，但显式 `Screenshot` 仍生效。隐藏操作的结果会保留在终端屏幕中，必要时在 `Show` 之前执行 `Ctrl+L` 或 `clear`。文本输出每个动作写入所有可见行，去除行末空格，以 80 个 `─` 分隔。
5. `LoopOffset` 参照 v2.0.1 实现，带不带百分号都表示百分比。偏移以采样帧数向上取整后循环移动，截图保留原始时间点。GIF 合并相同帧，编码帧数可能小于采样帧数。GIF 时间精度为百分之一秒，各查看器可能限制最短帧延时。
6. 纯色边距使用 `"#RRGGBB"`。图片边距支持本地 PNG，其他格式通过外部 FFmpeg 解码。字形边缘、彩色表情、复杂文字排版、字体回退、调色板和实时采样受实现与系统影响。没有承诺逐像素、逐帧或二进制相同。
7. 增加了 `Home`、`End`、`sh`、`dash`、`ksh` 和无图形环境中配对使用 `Copy`/`Paste` 的回退。单独使用 `Paste` 需要可读取的系统剪贴板。Nushell 和 Xonsh 会关闭欢迎信息并设置可预测的提示符。建议安装含 prompt-toolkit 的 Xonsh。缺少指定 Shell、无法读取脚本、错误的数值以及不支持的输出类型会明确报错。
8. `serve` 信任每一个获准提交脚本的人。服务不提供命令沙箱。为避免无认证的远程 Shell，非回环地址要求配置公钥列表。每份输入最多 8 MiB，最多并发录制四份。只回传一份视频，不按远端指定路径保存其他输出。SSH 支持以 Ed25519 密钥验证，未启用所有 OpenSSH 可选算法和带选项的公钥行。
9. 为避免异常分配，最大画布为 64 × 1024² 像素，网格最多 200 万格。网格缓存预算为 16 MiB，字形缓存预算为 32 MiB。进程还需要显示网格、像素缓冲和索引空间。超出网格预算的画面需要有足够临时磁盘空间。文件按各自的目标路径暂存后替换，多个输出不构成统一事务。

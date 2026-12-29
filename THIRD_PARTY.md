# 来源与许可

项目作者为 [wzx](https://github.com/wudi341) 与 VHS-RS 贡献者。项目源代码采用 [MIT 许可证](LICENSE)。随附的第三方材料保留其原有权利与署名。

VHS-RS 是独立实现的 Rust 项目。命令名、Tape 语法和终端行为参考 [Charmbracelet VHS v2.0.1](https://github.com/charmbracelet/vhs/tree/7952ba1889d6a4349a1e70f4d5c2d00d731dad7a)。本项目与 Charmbracelet 没有隶属关系。

## 随项目提供的内容

| 内容 | 来源 | 许可与署名 |
| --- | --- | --- |
| CLI 和 Tape 兼容性、默认配色、Shell 提示符、尺寸与终端行为 | [VHS v2.0.1](https://github.com/charmbracelet/vhs/tree/v2.0.1) | [上游 MIT 文本](licenses/VHS-MIT.txt) |
| 线框、块元素、阴影纹理和 Powerline 分隔符的绘制规则 | 对照 [VHS 自定义字形](https://github.com/charmbracelet/vhs/blob/v2.0.1/glyphs.go) 和 [xterm.js 5.5.0](https://github.com/xtermjs/xterm.js/tree/5.5.0) 实现 | [VHS MIT 文本](licenses/VHS-MIT.txt) 和 [xterm.js MIT 文本](licenses/xterm.js-MIT.txt) |
| `assets/themes.json` | [上游主题文件](https://github.com/charmbracelet/vhs/blob/v2.0.1/themes.json)，上游通过 [Windows Terminal Themes](https://github.com/atomcorp/themes) 汇集 | [主题仓库附带说明](licenses/windows-terminal-themes.txt)。各主题归原作者所有，原始 `meta.credits` 姓名和链接保留在数据文件中 |
| `assets/DejaVuSansMono.ttf` | [DejaVu Fonts 2.37](https://github.com/dejavu-fonts/dejavu-fonts/tree/version_2_37)，未经修改的 DejaVu Sans Mono 常规字形 | [Bitstream Vera 和 Arev 许可](licenses/DejaVu.txt) |
| `assets/showcase.gif` | 在 Linux 上用本项目运行 [showcase.tape](examples/showcase.tape) 生成 | [本项目 MIT 文本](LICENSE) |
| `docs/glyph-comparison.png` | 用相同测试输入分别运行 VHS v2.0.1 和两版 VHS-RS，截取各自生成的 PNG 并标注测量值 | [上游 MIT 文本](licenses/VHS-MIT.txt) 与 [本项目 MIT 文本](LICENSE) |
| `tests/fixtures/realtime.json` | 运行 [VHS 的 realtime.tape](https://github.com/charmbracelet/vhs/blob/v2.0.1/examples/bubbletea/realtime.tape) 时捕获的终端输出和参考结果，使用 [Bubble Tea v1.3.4 的 realtime 示例](https://github.com/charmbracelet/bubbletea/tree/v1.3.4/examples/realtime) | [VHS MIT 文本](licenses/VHS-MIT.txt) 和 [Bubble Tea MIT 文本](licenses/Bubble-Tea-MIT.txt) |
| `tests/fixtures/composable-views.json` | [VHS 的 composable-views.tape](https://github.com/charmbracelet/vhs/blob/v2.0.1/examples/bubbletea/composable-views.tape) 启动 [Bubble Tea 示例](https://github.com/charmbracelet/bubbletea/tree/v1.3.4/examples/composable-views) 时捕获的前 240 字节及参考屏幕和应答 | [VHS MIT 文本](licenses/VHS-MIT.txt) 和 [Bubble Tea MIT 文本](licenses/Bubble-Tea-MIT.txt) |
| `tests/fixtures/spinners.sh`、`spinners.tape` | 根据 [spinners.tape](https://github.com/charmbracelet/vhs/blob/v2.0.1/examples/bubbletea/spinners.tape) 实录中 [Bubble Tea 多动画示例](https://github.com/charmbracelet/bubbletea/tree/v1.3.4/examples/spinners) 的两次重绘编写，增加按键同步和截图 | [VHS MIT 文本](licenses/VHS-MIT.txt) 和 [Bubble Tea MIT 文本](licenses/Bubble-Tea-MIT.txt) |
| `docs/nested-0.1.1.png`、`docs/nested-0.1.2.png` | 用同一外层录制器分别记录两个版本的本地录制进度，配色对照 [VHS 的命令高亮](https://github.com/charmbracelet/vhs/blob/v2.0.1/syntax.go) | [VHS MIT 文本](licenses/VHS-MIT.txt) 与 [本项目 MIT 文本](LICENSE) |

主题文件 SHA-256 为 `a876676821391669c3074c1c6b2513e43f85d8e353366c1fb52e42e1fbdf20d0`。字体文件 SHA-256 为 `54bf827eb99404e8f430c330ad30f063334f637eba0109b6a18d4f566a8e9dd8`。

## 终端协议对照

设备属性、颜色、光标与模式查询的兼容性测试使用了 VHS v2.0.1 的实际回复，并参考了其终端实现 [cvt v1.0.1](https://pkg.go.dev/charm.land/cvt@v1.0.1) 和 [x/ansi v0.12.1](https://pkg.go.dev/github.com/charmbracelet/x/ansi@v0.12.1)。两者均未链接到 Rust 可执行程序。仓库附有 cvt 的 [Apache 2.0 许可](licenses/CVT-Apache-2.0.txt) 和 [NOTICE](licenses/CVT-NOTICE.txt)，以及 x/ansi 的 [MIT 许可](licenses/ANSI-MIT.txt)。

## Rust 依赖

[依赖许可文本](licenses/DEPENDENCIES.txt) 列出锁定依赖图中的包、版本和选用的许可，涵盖所有目标平台和构建特性。实际链接的组件因平台与特性而异。主要组件包括 Alacritty Terminal、portable-pty、fontdb、Swash、gif、png、Clap、arboard 和 russh。

更新 `Cargo.lock` 时，可以使用以下命令复核。`cargo-about` 只用于发布前检查。

```sh
cargo tree --locked --target all --all-features --edges normal,build
cargo about generate --locked --all-features --fail --format json -o target/licenses.json
```

发布时保留 `LICENSE`、本文件和 `licenses/`。对于包里没有附带完整许可的条目，核对各自的上游版本，特别是 [objc2](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md)、[windows-rs](https://github.com/microsoft/windows-rs/blob/db06b51c2ebb743efb544d40e3064efa49f28d38/license-mit)、[winapi-rs](https://github.com/retep998/winapi-rs/blob/0.3/LICENSE-MIT)、[rust-delegate](https://github.com/Kobzol/rust-delegate/blob/b129d4cbf4cc499eff7743365dcb0fe5d8d2e820/LICENSE-MIT) 和 r-efi 的 `AUTHORS`。

## 发行包中的运行库

平台包还在 `licenses/runtime/` 中提供编译工具链自带的 Rust 标准库版权说明和许可文本。Linux 静态构建附带 musl 的 `COPYRIGHT`，Windows x64 构建附带 LLVM 和 MinGW-w64 的许可及运行库声明。用于制作各包的版本与目录布局见[发布说明](docs/release.md)。

## 外部程序

FFmpeg 是可选的外部进程。项目没有捆绑 FFmpeg、Shell、原版 VHS 可执行文件、浏览器或用户机器上的其他字体。单独分发这些程序或字体时，请查看其各自的许可。

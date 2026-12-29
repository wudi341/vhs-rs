# 构建与发布

普通安装只需要 [README](../README.md) 中的 Rust 构建步骤。本页面向准备跨平台发行包的维护者。发布工具使用 Linux、Git、Python 3.11 以上、binutils 和与编译程序相同的 Rust 工具链。

## 检查代码

从干净的 Git 提交开始。核对 `Cargo.toml`、`Cargo.lock`、[变更记录](../CHANGELOG.md)和目标标签的版本。更新依赖后，按[第三方许可说明](../THIRD_PARTY.md)核对所有平台与特性使用的许可、字体和主题来源。

```sh
git diff --check
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo clippy --locked --all-targets --no-default-features -- -D warnings
cargo test --locked --all-features
cargo test --locked --no-default-features
cargo run --locked -- validate "examples/*.tape"
cargo test --locked --test stability -- --ignored --nocapture
cargo audit
gitleaks git --redact=100 --log-opts=--all .
actionlint
```

最后三项分别使用 cargo-audit、Gitleaks 和 actionlint，仅供开发检查。还要运行[兼容性对照](compatibility.md#复现自动测试)，用[同机基准](benchmark.md)核对候选程序，并人工检查文档、截图、录屏和样例中可能出现的敏感信息。上游脚本可能联网或上传文件，在隔离环境中检查命令和替身程序后再实录。

Unix 稳定性测试需要 Bash 和 Python 3，同时启动两个终端，每秒各重绘 12 次，检查会话隔离、末屏标记与每一个 GIF 帧的间隔。默认持续 120 秒，另加渲染和解码时间。长测前请为两份帧缓存及成片留足临时磁盘空间。可参考[本版实测](stability.md)，用下列命令运行一小时。

```sh
VHS_STABILITY_SECONDS=3600 cargo test --release --locked --test stability -- --ignored --nocapture
```

## 编译分发程序

本版在 Linux x86-64 上构建。Rust 使用 Stable、Edition 2024 和仓库内的锁文件。Linux 包使用 musl，Windows 包使用 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw)。本次 Linux C 编译使用 Zig 0.15.2 的 `x86_64-linux-musl` 目标，Windows 交叉工具链为 LLVM-MinGW 20261215。根据本机安装位置设置工具路径。

```sh
rustup target add x86_64-unknown-linux-musl x86_64-pc-windows-gnullvm
export CC_x86_64_unknown_linux_musl=/path/to/musl-cc
export AR_x86_64_unknown_linux_musl=/path/to/musl-ar
export MINGW=/path/to/llvm-mingw
export PATH="$MINGW/bin:$PATH"
export CC_x86_64_pc_windows_gnullvm="$MINGW/bin/x86_64-w64-mingw32-clang"
export AR_x86_64_pc_windows_gnullvm="$MINGW/bin/llvm-ar"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$CC_x86_64_pc_windows_gnullvm"
export RUSTFLAGS="--remap-path-prefix=$PWD=/source --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/toolchain"
export SOURCE_DATE_EPOCH="$(git log -1 --format=%ct HEAD)"

mkdir -p dist
mkdir dist/build-components
cargo build --locked --release --target x86_64-unknown-linux-musl
cp target/x86_64-unknown-linux-musl/release/vhs dist/build-components/vhs
cargo build --locked --release --target x86_64-unknown-linux-musl --no-default-features
cp target/x86_64-unknown-linux-musl/release/vhs dist/build-components/vhs-local
cargo build --locked --release --target x86_64-pc-windows-gnullvm
cp target/x86_64-pc-windows-gnullvm/release/vhs.exe dist/build-components/vhs.exe
```

两次 Linux 构建共享输出路径，要在切换特性前保存完整程序。`musl-cc` 和 `musl-ar` 指能为该目标编译和归档的工具。参考 [rustc 源路径重映射](https://doc.rust-lang.org/rustc/command-line-arguments.html#--remap-path-prefix-remap-source-paths-in-output)，复查编译产物中是否含有个人路径。成功交叉编译仅表明程序能构建。原生运行、模拟环境和静态检查应分别记录。

`SOURCE_DATE_EPOCH` 使用编译提交的 Unix 时间。0.1.2 的程序使用 `4286031`，对应 `1798567111`。LLVM-MinGW 生成的 PE 文件头包含链接时间。在前一个候选提交 `38592bd` 的对照中，未设置这个变量的同源码测试构建仅有时间戳不同，已经足以改变整个文件的 SHA-256。复核程序时，按 `BUILD.json` 的 `build_commit` 选择编译提交，使用干净的构建目录，避免复用早先的链接结果。

## 打包与验收

使用与目标运行库对应的 [musl 许可](https://musl.libc.org/cgit/musl/tree/COPYRIGHT?h=v1.2.5)。本版使用 musl 1.2.5 的 `COPYRIGHT`，SHA-256 为 `f9bc4423732350eb0b3f7ed7e91d530298476f8fec0c6c427a1c04ade22655af`。打包需要 Rust 工具链的 `share/doc/rust/COPYRIGHT-library.html` 及 `licenses/`，还需保留 LLVM-MinGW 发行目录中的版权说明。

```sh
VHS_BIN_DIR=dist/build-components python3 -m unittest discover -s tests -p test_package.py -v
python3 scripts/package.py --bin-dir dist/build-components \
  --musl-license /path/to/musl-1.2.5/COPYRIGHT \
  --llvm-mingw "$MINGW" --output dist
(cd dist && sha256sum --check SHA256SUMS-0.1.2)
```

[打包脚本](../scripts/package.py)从 `HEAD` 导出源码 ZIP，并为 Linux 生成两个压缩包，为 Windows 生成一个 ZIP。若编译后只修改了文档、测试或发布脚本，用 `--built-from` 明确指定编译提交。脚本检查列出的编译输入，记录两个提交、目标、编译器和二进制摘要到 `BUILD.json`。新增嵌入资源时应同步维护输入清单。脚本会执行所选 Linux 程序来导出补全和手册，只接受可信构建。

打包时会对两个 Linux 程序分别执行版本检查和一次带无效端口的 `serve`。完整版应在监听端口、打开主机密钥前拒绝端口值，精简版应报告缺少 SSH 支持。上面的单元测试同时检查两者放反时能否拒绝打包。Windows 交叉构建还需在对应平台单独检查版本与功能。

1. 在新目录再次打包，比较两个校验文件，并分别校验所有包。相同的文件、工具版本和 Git 提交应产生相同的归档。更换工具链后的二进制可能有差异。
2. 解包后重新扫描，核对源码与 Git 树，检查许可、文件权限、实际架构和运行时依赖。禁止把测试用密钥、环境配置、临时目录或原始诊断材料混入分发包。
3. 从解包目录执行 `vhs --version`、`new`、`validate` 与录制。检查 GIF 逐帧解码、PNG、文本、MP4 和 WebM。另在仅有 Bash 的 PATH 下用 Linux 程序录制 GIF，验证未强制依赖 FFmpeg。
4. 验收通过后，确认远端仓库归属和目标标签未被占用。推送审核过的提交，核实 CI 和远端提交，创建同一提交的标签。发布四个归档及校验文件，核对公开链接、远端摘要和下载结果。若权限不足或检查失败，暂停发布并记录原因。

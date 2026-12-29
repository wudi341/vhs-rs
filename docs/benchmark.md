# 在同一台主机上对比两个录制器

[测量脚本](../scripts/benchmark.py)只用 Python 标准库，要求 Linux 支持 `pidfd_open`，并能读取测试进程的 `/proc/<pid>/smaps_rollup`。还需 Python 3.9 以上、Bash、DejaVu Sans Mono、FFmpeg 和 ffprobe。两个程序都要能从 `/usr/bin:/bin` 找到运行工具。使用可信的可执行文件，在空闲主机上从项目根目录运行。

```sh
taskset -c 0,1,4 python3 scripts/benchmark.py \
  /path/to/vhs-v2.0.1 /path/to/vhs-rs/vhs measurements --monitor-cpu 4
```

将示例中的 CPU 编号换成本机允许的编号，并选择一个不存在的结果目录。两个录制器及其子进程都继承 CPU 0、1，进程树内存采样使用 CPU 4。省略 `--monitor-cpu` 会让采样器与被测程序共用 CPU。脚本会记录实际 CPU 集合、内核版本、架构以及两个程序和所有输入文件的 SHA-256。

每项先分别预热一次，随后交替执行顺序。每次都使用独立空目录、临时 HOME、固定语言环境及相同的输入字节。脚本关闭自动发布。`--short` 默认做 21 对启动测试，`--media` 默认做 5 对 GIF 测试。任一录制器失败、未完成受控重绘、视频尺寸或总帧时序错误时，脚本会失败并保留已经完成的测量行。

| 项目 | 测量方式 |
| --- | --- |
| `version` | 从启动到 `-v` 成功退出。包含进程创建和退出开销 |
| `validate` | 只校验[固定脚本](../examples/benchmark.tape) |
| `first_command` | 零延迟输入 Shell 命令，每毫秒检查一次标记文件。`first_ms` 是启动到发现文件的用时，`wall_ms` 还包含后续等待及文本保存 |
| `paced` | 完整运行固定脚本。1200×600、30 Hz、24 像素字体，每字符 25 毫秒 |
| `redraw` | Bash 收到一个字符就重绘 12 行。每次等终端报告对应编号才进入下一轮，共 48 次。用每秒完成的重绘次数对比等量任务 |

`samples.csv` 保存每轮实测。`wall_ms` 包含启动、脚本等待、采样、编码及进程退出，计时结束后用 ffprobe 解码并核对 GIF。`frames_per_s` 为输出帧数除以整个进程用时，包括相同画面的重复帧。录制器丢失采样会使成片变短，因此需要同时看 `frames`、`duration_ms` 和等量重绘的吞吐量。

`cpu_ms` 来自 `wait4` 返回的用户与系统 CPU 时间之和，包括被测进程已等待的子进程。短命令没有内存指标。该方法不能直接给出纯编码器性能或冷缓存启动时间。

对 GIF 录制，脚本根据父进程编号寻找仍在运行的子孙进程，读取每个进程的 `smaps_rollup`。`main_peak_kib` 是主进程 RSS 峰值，`tree_peak_kib` 是同时存活的进程 RSS 合计峰值，共享页会重复计算。`tree_peak_pss_kib` 按共享进程数分摊内存，计算每次 PSS 合计的峰值。三个峰值可能出现在不同时刻。采样之间等待 20 毫秒，另有枚举与读页表的开销。`memory_samples` 记录主进程有数据的次数。各进程依次读取，可能漏掉短时峰值。方法依据 [Linux 内核的内存统计说明](https://www.kernel.org/doc/html/latest/filesystems/proc.html)和 [proc_pid_statm(5) 对快速计数精度的说明](https://man7.org/linux/man-pages/man5/proc_pid_statm.5.html)。

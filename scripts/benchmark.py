#!/usr/bin/env python3
"""Paired Linux measurements. Run on an idle host with taskset and two trusted binaries."""
import argparse
import csv
import hashlib
import json
import os
import platform
import select
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
STEPS = 48
START = """Output trace.txt
Set Shell bash
Set TypingSpeed 0ms
Type "echo ok > ready"
Enter
Sleep 300ms
"""
PAINT = r"""set -eu
printf '\033[2J\033[HREADY\r\n'
for ((i=1; i<=$1; ++i)); do
    IFS= read -r -s -n 1
    printf '\033[2J\033[2;1H'
    for ((y=1; y<=12; ++y)); do
        printf '\033[3%dm%02d %*s############\033[0m\r\n' "$((1+(i+y)%6))" "$y" "$(((i+y)%36))" ''
    done
    printf '\033[HSTEP %d DONE\r\n' "$i"
done
"""
REDRAW = f"""Output out/benchmark.gif
Set Shell bash
Set Width 1200
Set Height 600
Set FontSize 24
Set FontFamily "DejaVu Sans Mono"
Set Framerate 30
Set CursorBlink false
Set TypingSpeed 0ms
Hide
Type "exec bash paint.sh {STEPS}"
Enter
Wait+Screen@5s /(?m)^READY$/
Show
""" + "".join(f'Type@35ms "x" Wait+Screen@5s /(?m)^STEP {i} DONE$/\n'
              for i in range(1, STEPS + 1)) + "Sleep 500ms\n"
FILES = {"benchmark.tape": (ROOT / "examples/benchmark.tape").read_bytes(),
         "startup.tape": START.encode(), "redraw.tape": REDRAW.encode(), "paint.sh": PAINT.encode()}
CASES = {"version": ["-v"], "validate": ["-q", "validate", "benchmark.tape"],
         "first_command": ["-q", "startup.tape"], "paced": ["-q", "benchmark.tape"],
         "redraw": ["-q", "redraw.tape"]}


def tree_memory(pid, existing):
    """Main RSS, tree RSS and proportional memory in KiB, for live processes only."""
    parents = {}
    for name in set(os.listdir("/proc")) - existing:
        if name.isdecimal():
            try:
                fields = Path("/proc", name, "stat").read_bytes().rsplit(b") ", 1)[1].split()
                parents[int(name)] = int(fields[1])
            except (OSError, IndexError):
                continue  # The process may have exited between enumeration and read.
    tree = {pid}
    while children := {p for p, ppid in parents.items() if ppid in tree} - tree:
        tree.update(children)
    main = rss = pss = 0
    for member in tree:
        try:
            lines = Path("/proc", str(member), "smaps_rollup").read_bytes().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            continue  # This process exited after we collected the parent IDs.
        if not lines:
            continue
        values = {k: int(v) for k, v, *_ in map(bytes.split, lines) if k in (b"Rss:", b"Pss:")}
        rss += values[b"Rss:"]
        pss += values[b"Pss:"]
        if member == pid:
            main = values[b"Rss:"]
    return main, rss, pss


def verify_gif(path):
    data = subprocess.check_output([
        "ffprobe", "-v", "error", "-count_frames", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,nb_read_frames,duration", "-of", "json", path,
    ], timeout=60)
    info = json.loads(data)["streams"][0]
    frames = int(info["nb_read_frames"])
    length = round(float(info["duration"]) * 1000)
    if (info["width"], info["height"]) != (1200, 600) or frames < 1 or length != 40 * frames:
        raise ValueError(f"unexpected GIF output {info}")
    return frames, length, path.stat().st_size


def run(exe, case, monitor):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, content in FILES.items():
            (root / name).write_bytes(content)
        (root / "out").mkdir()
        affinity = os.sched_getaffinity(0)
        env = dict(HOME=tmp, TMPDIR=tmp, PATH="/usr/bin:/bin", LANG="C.UTF-8",
                   LC_ALL="C.UTF-8", TZ="UTC", VHS_PUBLISH="false",
                   GOMAXPROCS=str(len(affinity)))
        media = case in ("paced", "redraw")
        existing = set(os.listdir("/proc")) if media else set()
        main_peak = tree_peak = pss_peak = marker = None
        samples = 0
        with (root / "log").open("wb") as log:
            start = time.monotonic_ns()
            child = subprocess.Popen([exe, *CASES[case]], env=env, cwd=root, stdin=subprocess.DEVNULL,
                                     stdout=log, stderr=log, start_new_session=True)
            try:
                # The child inherited the benchmark CPUs. Move just the
                # sampler away from them for the duration of this recording.
                if media and monitor is not None:
                    os.sched_setaffinity(0, {monitor})
                with os.fdopen(os.pidfd_open(child.pid), "rb", buffering=0) as fd:
                    poll = select.poll()
                    poll.register(fd, select.POLLIN)
                    while True:
                        if media:
                            main_rss, total_rss, total_pss = tree_memory(child.pid, existing)
                            samples += bool(main_rss)
                            main_peak = max(main_peak or 0, main_rss)
                            tree_peak = max(tree_peak or 0, total_rss)
                            pss_peak = max(pss_peak or 0, total_pss)
                        looking = case == "first_command" and marker is None
                        if looking and (root / "ready").exists():
                            marker = (time.monotonic_ns() - start) / 1e6
                        if poll.poll(1 if looking else 20 if media else 1000):
                            break
                        if time.monotonic_ns() - start > 120_000_000_000:
                            raise TimeoutError(f"{exe.name} {case}")
                    _, status, usage = os.wait4(child.pid, 0)
                    child.returncode = os.waitstatus_to_exitcode(status)
                    wall = (time.monotonic_ns() - start) / 1e6
            finally:
                if child.returncode is None:
                    child.kill()
                    child.wait()
                if media and monitor is not None:
                    os.sched_setaffinity(0, affinity)
        if child.returncode:
            raise RuntimeError((root / "log").read_text(errors="replace")[-500:])
        if case == "first_command" and (marker is None or (root / "ready").read_text().strip() != "ok"):
            raise ValueError("first shell command did not produce a marker")
        if media and not samples:
            raise RuntimeError("no memory samples, check access to /proc/<pid>/smaps_rollup")
        frames, duration, size = verify_gif(root / "out/benchmark.gif") if media else (None,) * 3
        return dict(wall_ms=round(wall, 3), cpu_ms=round(1000 * (usage.ru_utime + usage.ru_stime), 3),
                    first_ms=round(marker, 3) if marker else None, main_peak_kib=main_peak,
                    tree_peak_kib=tree_peak, tree_peak_pss_kib=pss_peak, memory_samples=samples or None,
                    frames=frames, duration_ms=duration, bytes=size,
                    frames_per_s=round(frames * 1000 / wall, 3) if media else None,
                    redraws_per_s=round(STEPS * 1000 / wall, 3) if case == "redraw" else None)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("reference", type=Path)
    p.add_argument("native", type=Path)
    p.add_argument("destination", type=Path, help="new directory for metadata and raw measurements")
    p.add_argument("--short", type=int, default=21, help="pairs per non-media case")
    p.add_argument("--media", type=int, default=5, help="pairs per GIF case")
    p.add_argument("--monitor-cpu", type=int, help="reserve this CPU in the current affinity mask for RSS polling")
    args = p.parse_args()
    if min(args.short, args.media) < 1 or not hasattr(os, "pidfd_open"):
        p.error("requires positive counts and Linux with pidfd_open")
    if args.monitor_cpu is not None:
        cpus = os.sched_getaffinity(0)
        if args.monitor_cpu not in cpus or len(cpus) < 2:
            p.error("the affinity mask must contain the monitor CPU and at least one other CPU")
        os.sched_setaffinity(0, cpus - {args.monitor_cpu})
    binaries = {"go": args.reference.resolve(strict=True), "rust": args.native.resolve(strict=True)}
    args.destination.mkdir(parents=True)
    hashes = {name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in binaries.items()}
    hashes.update({name: hashlib.sha256(data).hexdigest() for name, data in FILES.items()})
    metadata = dict(kernel=platform.release(), machine=platform.machine(), monitor_cpu=args.monitor_cpu,
                    cpus=sorted(os.sched_getaffinity(0)), sha256=hashes)
    (args.destination / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n")
    with (args.destination / "samples.csv").open("w", newline="") as stream:
        writer = None
        for case in CASES:
            pairs = args.media if case in ("paced", "redraw") else args.short
            rows = []
            for pair in range(pairs + 1):
                order = list(binaries) if pair % 2 else list(reversed(binaries))
                for side in order:
                    sample = run(binaries[side], case, args.monitor_cpu)
                    if pair == 0:  # Warm both programs and verify output before timing.
                        continue
                    row = dict(case=case, pair=pair, side=side, **sample)
                    if writer is None:
                        writer = csv.DictWriter(stream, fieldnames=row, lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    stream.flush()
                    rows.append(row)
            for side in binaries:
                medians = {k: statistics.median(r[k] for r in rows if r["side"] == side)
                           for k, v in sample.items() if v is not None}
                print(case, side, medians, flush=True)


if __name__ == "__main__":
    main()

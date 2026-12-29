#!/usr/bin/env python3
"""Package trusted local builds from a clean Git checkout. Requires Python 3.11+."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import time
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[1]
BUILD_INPUTS = [
    "src", "Cargo.toml", "Cargo.lock", "build.rs", "rust-toolchain.toml", ".cargo",
    "assets/manual.txt", "assets/themes.json", "assets/DejaVuSansMono.ttf", "examples/demo.tape",
]
TARGETS = {
    "linux-x86_64": ("vhs", "x86_64-unknown-linux-musl"),
    "linux-x86_64-local": ("vhs-local", "x86_64-unknown-linux-musl"),
    "windows-x86_64": ("vhs.exe", "x86_64-pc-windows-gnullvm"),
}
DOCUMENTS = {
    "LICENSE", "README.md", "SECURITY.md", "CHANGELOG.md", "THIRD_PARTY.md",
    "assets/manual.txt", "assets/showcase.gif", "assets/themes.json",
}


def run(*cmd):
    return subprocess.check_output(cmd, cwd=ROOT, env=dict(os.environ, TZ="UTC", VHS_PUBLISH="false"))


def digest(data):
    return hashlib.sha256(data).hexdigest()


def check_linux_program(path, version, *, ssh):
    if run(path, "-v").decode().strip() != f"vhs version v{version}":
        raise SystemExit(f"Wrong version in {path.name}")
    # Cargo writes both variants to the same path. An invalid port stops
    # serve before binding a socket or opening a host key in the SSH build.
    probe = subprocess.run([path, "serve"], cwd=ROOT, env={"VHS_PORT": "invalid"},
                           stdin=subprocess.DEVNULL, capture_output=True, timeout=5)
    expected = b"invalid VHS_PORT" if ssh else b"serving requires a build with --features ssh"
    if probe.returncode != 1 or expected not in probe.stderr:
        raise SystemExit(f"Expected SSH {'enabled' if ssh else 'disabled'} in {path.name}")


def archive(label, files, stamp, windows):
    buf = io.BytesIO()
    if windows:
        with zipfile.ZipFile(buf, "w") as z:
            for name, data in sorted(files.items()):
                info = zipfile.ZipInfo(f"{label}/{name}", time.gmtime(stamp)[:6])
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    else:
        with gzip.GzipFile(fileobj=buf, mode="wb", mtime=stamp) as gz:
            with tarfile.open(fileobj=gz, mode="w|", format=tarfile.USTAR_FORMAT) as tar:
                for name, data in sorted(files.items()):
                    info = tarfile.TarInfo(f"{label}/{name}")
                    info.size = len(data)
                    info.mode = 0o755 if name == "vhs" else 0o644
                    info.mtime = stamp
                    tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def runtime_notices(args, windows):
    rust = Path(run("rustc", "--print", "sysroot").decode().strip()) / "share/doc/rust"
    files = {"Rust-COPYRIGHT-library.html": rust / "COPYRIGHT-library.html"}
    for name in ("MIT.txt", "Apache-2.0.txt", "LLVM-exception.txt"):
        files["Rust-" + name] = rust / "licenses" / name
    if windows:
        files["LLVM-LICENSE.txt"] = args.llvm_mingw / "LICENSE.TXT"
        mingw = args.llvm_mingw / "x86_64-w64-mingw32/share/mingw32"
        for name in ("COPYING", "COPYING.MinGW-w64.txt", "COPYING.MinGW-w64-runtime.txt",
                     "COPYING.winpthreads.txt", "COPYING.winstorecompat.txt"):
            files["MinGW-" + name] = mingw / name
    else:
        files["musl-COPYRIGHT.txt"] = args.musl_license
    if any(not path.stat().st_size for path in files.values()):
        raise SystemExit("Empty runtime notice")
    return {"licenses/runtime/" + name: path.read_bytes() for name, path in files.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", required=True, type=Path, help="vhs, vhs-local and vhs.exe")
    parser.add_argument("--musl-license", required=True, type=Path)
    parser.add_argument("--llvm-mingw", required=True, type=Path)
    parser.add_argument("--built-from", default="HEAD", help="Git revision used to compile the binaries")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    if run("git", "status", "--porcelain", "--untracked-files=no"):
        raise SystemExit("Commit tracked changes before packaging")
    head = run("git", "rev-parse", "HEAD").decode().strip()
    revision = args.built_from + "^{commit}"
    build = run("git", "rev-parse", "--verify", "--end-of-options", revision).decode().strip()
    if run("git", "diff", "--name-only", build, head, "--", *BUILD_INPUTS):
        raise SystemExit("Build inputs changed. Rebuild before packaging")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    stamp = int(run("git", "log", "-1", "--format=%ct", head))
    stem = f"vhs-rs-{version}"
    source = run("git", "archive", "--format=zip", f"--prefix={stem}/", head)
    packages = {f"{stem}-source.zip": source}
    # Read documentation from the same archive as the published sources.
    common = {}
    with zipfile.ZipFile(io.BytesIO(source)) as z:
        for item in z.infolist():
            name = item.filename.removeprefix(stem + "/")
            if item.is_dir():
                continue
            if name in DOCUMENTS or name.startswith(
                ("licenses/", "docs/", "examples/", "tests/fixtures/", "scripts/")
            ):
                common[name] = z.read(item)
    missing = DOCUMENTS - common.keys()
    if missing:
        raise SystemExit(f"Missing release documents: {sorted(missing)}")
    binaries = args.bin_dir.resolve()
    native = binaries / "vhs"
    check_linux_program(native, version, ssh=True)
    check_linux_program(binaries / "vhs-local", version, ssh=False)
    common["vhs.1"] = run(native, "manual")
    for shell, filename in [
        ("bash", "vhs.bash"), ("zsh", "_vhs"), ("fish", "vhs.fish"), ("powershell", "vhs.ps1")
    ]:
        common["completions/" + filename] = run(native, "completion", shell)
    for suffix, (name, target) in TARGETS.items():
        windows = name.endswith(".exe")
        program = "vhs.exe" if windows else "vhs"
        binary = (binaries / name).read_bytes()
        if windows:
            pe = int.from_bytes(binary[60:64], "little")
            if binary[:2] != b"MZ" or binary[pe:pe + 6] != b"PE\0\0\x64\x86":
                raise SystemExit(f"Expected an x86-64 Windows executable in {name}")
        else:
            if binary[:6] != b"\x7fELF\x02\x01" or binary[18:20] != b"\x3e\0":
                raise SystemExit(f"Expected an x86-64 Linux executable in {name}")
            if b"NEEDED" in run("readelf", "-d", binaries / name):
                raise SystemExit(f"Expected a statically linked executable in {name}")
        info = dict(version=version, target=target, ssh=name != "vhs-local", source_commit=head,
                    build_commit=build, rustc=run("rustc", "-V").decode().strip(), sha256=digest(binary))
        files = {**common, **runtime_notices(args, windows), program: binary,
                 "BUILD.json": (json.dumps(info, indent=2) + "\n").encode()}
        label = f"{stem}-{suffix}"
        filename = label + (".zip" if windows else ".tar.gz")
        packages[filename] = archive(label, files, stamp, windows)
    checksums = "".join(f"{digest(data)}  {name}\n" for name, data in sorted(packages.items()))
    packages[f"SHA256SUMS-{version}"] = checksums.encode()
    args.output.mkdir(parents=True, exist_ok=True)
    if any(os.path.lexists(args.output / name) for name in packages):
        raise SystemExit("A destination exists. Use a fresh --output directory")
    for name, data in packages.items():
        with (args.output / name).open("xb") as dest:
            dest.write(data)
    print(checksums, end="")


if __name__ == "__main__":
    main()

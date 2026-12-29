# Security

## Trust boundary

A Tape can run any command available to the recording account. Read the Tape, its `Source` files, the selected shell and any programs it invokes. Treat fonts and margin images as local input files. Use a disposable, unprivileged environment with no personal files or credentials when reviewing unfamiliar examples.

- `vhs validate` parses files and reads included scripts. It cannot certify that a Tape is safe to execute.
- `Hide` affects the timeline. Commands can still appear in logs, files or later frames. `vhs record` can capture passwords and other input even when the shell suppresses echo.
- Output paths are relative to the current directory. An existing destination can be replaced. Use a private working directory and adequate temporary disk space. Bound CPU, memory, disk and running time outside the process for service use.
- `Copy` and `Paste` can access the host clipboard. Check what will be pasted before recording.
- `publish`, `--publish` and `VHS_PUBLISH=true` send GIFs to an external service. Check the whole recording before sharing. The SSH client remembers the first host key it sees and rejects later changes. Verify that first connection independently when the network is untrusted.

## SSH service

Treat access to `vhs serve` as shell access. Every accepted client runs commands with the service account's permissions. Without `VHS_AUTHORIZED_KEYS_PATH` the server only binds to loopback, where other local clients can still submit jobs. Configure a file of trusted public keys and isolate the account, working directory, clipboard and network. Never expose this service to arbitrary clients. Channel limits and cancellation support protect resources but cannot contain an untrusted process. Detached jobs can outlive the recording.

Use a local-only build (`cargo build --locked --release --no-default-features`) for deployments that do not need SSH. Keep the shell, FFmpeg and other external tools up to date.

## Reporting

Report suspected security issues privately to the maintainer [wzx](https://github.com/wudi341). Use the repository's private vulnerability reporting form if available. Include the version or commit, operating system, build features and a minimal example using synthetic data. Remove private recordings, keys, access tokens and machine-specific paths. Avoid sharing sensitive examples in public issues.

# Whole-job Rust / C# copy benchmark

This Windows console probe lets a Rust process submit a complete copy job to a local .NET 10 worker over anonymous pipes. The worker compiles the same three transfer source files as `checks/RustBench`. In the measured checkout those files match tag `v1.3.1`. All enumeration, copying and optional verification run inside the worker.

## Build

Run from this directory using PowerShell 7, Rust for MSVC and the .NET 10 SDK. Cargo uses its configured registry cache.

```powershell
$ErrorActionPreference = 'Stop'
$env:PSNativeCommandUseErrorActionPreference = $true
dotnet build HybridCopyWorker.csproj -c Release
cargo build --locked --release --target-dir obj/cargo
cargo build --manifest-path ResidentRust/Cargo.toml --locked --release --target-dir obj/resident
$out = 'bin/Release/net10.0-windows'
Copy-Item -LiteralPath obj/cargo/release/atlas-hybrid.exe -Destination $out
Copy-Item -LiteralPath obj/resident/release/atlas-warm-rust.exe -Destination $out
$hostExe = (Resolve-Path "$out/atlas-hybrid.exe").Path
```

Keep the Rust executable beside `HybridCopyWorker.exe`, its DLL, runtimeconfig and deps files. The worker uses the installed .NET runtime.

## Run

For a fresh process pair, use an existing empty destination and time the CLI externally from process launch through exit. Both the source and destination may contain spaces.

```powershell
& $hostExe copy 'C:\bench\source tree' 'C:\bench\empty output' --verify
```

For a resident process pair, start `atlas-hybrid.exe serve`, wait for its first stdout line `{"ready":true}`, then write one UTF-8 JSON line to stdin per job. Flush after each line and read a single result. Use an empty destination for each timed sample.

```json
{"source":"C:\\bench\\source tree","destination":"C:\\bench\\empty output","verify":false}
```

Each response reports `ms` around the C# core invocation and `requestMs` from the Rust host starting the write through reading and parsing the worker reply. The outer driver's wall clock also includes its own I/O and scheduling. In resident mode, readiness includes CLR startup and the first job still incurs JIT work. In cold CLI mode, external wall time includes both processes starting and exiting. Neither mode clears filesystem caches.

For a resident Rust control, run `atlas-warm-rust.exe serve` with the same requests. This executable links the checkout's `rust` crate and calls `transfer::run` in the host process with default safe-copy options. Its `ms` brackets the core invocation. Its `requestMs` also includes parsing the job and preparing paths and options. For an application-level comparison, warm each process with the same workload and measure elapsed time in the driver from writing a request through reading its reply.

The probe accepts one source per job, disables overwrite, and uses the core's default worker count. Inspect `files`, `bytes`, `skipped`, `errors` and `canceled` on every result. The cold CLI exits unsuccessfully on any incomplete copy. The resident service returns incomplete-copy counts and can accept another job. EOF shuts it down. The host and worker exchange one bounded request and one bounded response per job with a 1 MiB frame limit. The benchmark driver owns the timeout. The desktop UI, streaming progress, interactive cancellation and crash recovery are outside this probe.

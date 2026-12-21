#!/usr/bin/env python3
"""Offline comparison of the same Atlas MFT parser on Linux x86-64."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess as sp
import sys
import tempfile
import time

sys.dont_write_bytecode = True
import fixtures

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[1] / "rust/src/mft/record.rs"
PASSES = 256
ROUNDS = 8
TOOLS = ("rust", "rattle")
SETS = ("files", "fragmented")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def make_source(work):
    source = SOURCE.read_text(encoding="utf-8").partition("#[cfg(test)]")[0]
    driver = (HERE / "driver.rs").read_text(encoding="utf-8")
    native = driver.replace("for c in &name.text", "for c in name.text.encode_wide()")
    native = native.replace("u64::from(*c)", "u64::from(c)")
    native = "use std::os::windows::ffi::OsStrExt;\n" + native
    (work / "native.rs").write_text("mod record {\n" + source + "\n}\n" + native)
    # Both Linux builds get exactly the same parser, with an owned UTF-16
    # copy instead of constructing Windows OsString from wide code units.
    for before, after in [
        ("use std::{ffi::OsString, os::windows::ffi::OsStringExt};", "type OsString = Vec<u16>;"),
        ("OsString::from_wide(&wide)", "wide.to_vec()"),
    ]:
        if source.count(before) != 1:
            raise RuntimeError("Revisit the Windows adapter for the current record.rs")
        source = source.replace(before, after)
    (work / "main.rs").write_text("mod record {\n" + source + "\n}\n" + driver)


def compile_pair(work):
    root = Path(os.environ["RATTLE_ROOT"]).resolve()
    rustc = os.environ.get("RUSTC", "rustc")
    rattle = str(root / "build/rattle")
    deps = {
        "core": "", "os": ",core", "access": ",core,os", "heap": ",core,access,os",
        "global": ",core", "alloc": ",core,global", "std": ",core,access,alloc,global,heap,os",
    }
    sp.run([rustc, "--edition=2024", "--target", "x86_64-unknown-linux-musl",
            "-C", "linker=rust-lld", "-C", "link-self-contained=yes", "-C", "panic=abort",
            "-C", "opt-level=3", "main.rs", "-o", "rust"], cwd=work, check=True)
    sp.run([rattle, "build", "--unproved", "-O3", "--no-fallback",
            "--crate-name", "atlas_mft", "--output", "rattle", "--library-crates", ",".join(deps),
            *[f"{k}={root}/library/{k}/src/lib.rt{v}" for k, v in deps.items()],
            "atlas_mft=main.rs,core,std"], cwd=work, check=True)
    for tool in TOOLS:
        sp.run(["strip", "--strip-all", tool], cwd=work, check=True)
    return {
        "linux": platform.release(),
        "rustc": sp.check_output([rustc, "-V"], text=True).strip(),
        "rattle_sha256": digest(Path(rattle)),
        "parser_with_driver_sha256": digest(work / "main.rs"),
        "stripped_bytes": {tool: (work / tool).stat().st_size for tool in TOOLS},
    }


def counters(expected):
    # Compute independently from the fixture generator's expected rows.
    total = 0
    for row in expected:
        _, ident, base, _, _, size, _, *parts = row.split()
        h = int(ident) ^ int(base) ^ int(size)
        for part in parts:
            for value in part[1:].split(b","):
                h = ((h << 3 | h >> 61) ^ int(value)) & fixtures.MASK
        total += h
    return [len(expected)*PASSES,
            sum(s.count(b" N") for s in expected)*PASSES,
            sum(s.count(b" R") for s in expected)*PASSES,
            (total*PASSES) & fixtures.MASK]


def check(work, sizes):
    checked = {}
    for name, count in sizes.items():
        expected = (work / f"{name}.txt").read_bytes().splitlines()
        if len(expected) != count:
            raise ValueError("incomplete fixture")
        path = work / f"{name}.bin"
        for tool in TOOLS:
            with path.open("rb") as f:
                rows = sp.check_output([str(work / tool), str(count), "0"], stdin=f).splitlines()
            for i, (got, want) in enumerate(zip(rows, expected, strict=True)):
                if got != want:
                    raise ValueError(f"{name} {tool} row {i} returned {got!r}, expected {want!r}")
        checked[name] = dict(records=count, counters=counters(expected) if name in SETS else None, cases_sha256=digest(path),
                             expected_sha256=digest(work / f"{name}.txt"),
                             errors=sum(s.startswith(b"ERR") for s in expected),
                             skipped=expected.count(b"SKIP"),
                             names=sum(s.count(b" N") for s in expected),
                             extents=sum(s.count(b" R") for s in expected))
    return checked


def run(work, name, tool, case, sample=False):
    command = [str(work / tool), str(case["records"]), str(PASSES)]
    with (work / f"{name}.bin").open("rb") as f:
        if sample:
            # Sample in separate runs so that polling never affects timings.
            samples = []
            with sp.Popen(command, stdin=f, stdout=sp.PIPE) as p:
                while p.poll() is None:
                    try:
                        smaps = Path(f"/proc/{p.pid}/smaps_rollup").read_text()
                    except (ProcessLookupError, FileNotFoundError):
                        break
                    samples.extend(int(line.split()[1]) for line in smaps.splitlines()
                                   if line.startswith("Rss:"))
                    time.sleep(0.005)
                out = p.communicate()[0]
                if p.returncode or len(samples) < 2:
                    raise RuntimeError("Failed to sample RSS")
        else:
            out = sp.check_output(["/usr/bin/time", "-o", str(work / "rss"), "-f", "%M",
                                   *command], stdin=f)
    records, names, extents, fingerprint, nanos = map(int, out.split())
    if [records, names, extents, fingerprint] != case["counters"]:
        raise RuntimeError("Timed result count mismatch")
    if sample:
        return max(samples)
    return dict(ns=nanos, mib_s=records * 1024 * 1e9 / (2**20 * nanos),
                hwm_kib=int((work / "rss").read_text()))


def compare(work, verify_only):
    make_source(work)
    result = compile_pair(work)
    cases = check(work, fixtures.write(work))
    result["checked"] = cases
    if verify_only:
        return result
    trials = {n: {t: [] for t in TOOLS} for n in SETS}
    for i in range(ROUNDS + 1):
        # Round zero is warmup. Invert both test and implementation order.
        for n in (SETS if i % 2 else SETS[::-1]):
            for t in (TOOLS if (i + SETS.index(n)) % 2 else TOOLS[::-1]):
                trials[n][t].append(run(work, n, t, cases[n]))
    summaries = {}
    for n in SETS:
        summaries[n] = {}
        for t in TOOLS:
            measured = trials[n][t][1:]
            speed = [row["mib_s"] for row in measured]
            rss = [run(work, n, t, cases[n], sample=True) for _ in range(3)]
            summaries[n][t] = dict(mib_s=statistics.median(speed), min_mib_s=min(speed),
                                   max_mib_s=max(speed), rss_samples_kib=rss,
                                   hwm_kib=statistics.median(row["hwm_kib"] for row in measured),
                                   rss_kib=statistics.median(rss))
    result.update(passes=PASSES, rounds=ROUNDS, summary=summaries, trials_including_warmup=trials)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="only compare decoded records")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--windows-inputs", type=Path, help="generate source and fixtures only")
    options = parser.parse_args()
    if options.windows_inputs:
        folder = options.windows_inputs
        make_source(folder)
        sizes = fixtures.write(folder)
        for name in SETS:
            output = counters((folder / f"{name}.txt").read_bytes().splitlines())
            (folder / f"{name}.counters").write_text(" ".join(map(str, output)))
        (folder / "params.json").write_text(json.dumps({
            "sizes": sizes, "passes": PASSES, "rounds": ROUNDS,
        }))
        sys.exit(0)
    with tempfile.TemporaryDirectory(prefix="atlas-mft-") as tmp:
        rows = compare(Path(tmp), options.check)
    text = json.dumps(rows, indent=2) + "\n"
    if options.output:
        options.output.write_text(text)
    print(json.dumps(rows.get("summary", rows["checked"]), indent=2) if options.output else text)

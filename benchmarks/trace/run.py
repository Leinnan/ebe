#!/usr/bin/env python3
"""Measure runtime call tracing: what a traced call costs, how large the trace is, and how
long `ebe inspect` and the Perfetto export take to read it.

    python3 benchmarks/trace/run.py                      # fib(30) on 1 and 4 threads
    python3 benchmarks/trace/run.py --depth 37 --threads 2 --repeat 1 --no-perfetto   # ~700M events, 1 GiB
"""

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
TRACE = HERE / ".ebe" / "traces" / "trace_bench.ebetrace"
SUMMARY = re.compile(r"wrote trace .*\(([^,]+), (\d+) events in ([^)]+)\)")
# Runs a command and prints its wall time and the child's peak resident memory in bytes.
MEASURE = """
import resource, subprocess, sys, time
start = time.perf_counter()
subprocess.run(sys.argv[1:], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
wall = time.perf_counter() - start
rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
print(wall, rss if sys.platform == "darwin" else rss * 1024)
"""


def find_ebe(arg):
    if arg:
        return arg
    built = HERE.parent.parent / "target" / "release" / "ebe"
    return str(built) if built.exists() else (shutil.which("ebe") or "ebe")


def best_run(cmd, repeat):
    """The fastest of `repeat` runs after one warm-up, and the last run's output."""
    out = subprocess.run(cmd, cwd=HERE, check=True, capture_output=True, text=True)
    best = float("inf")
    for _ in range(repeat):
        start = time.perf_counter()
        out = subprocess.run(cmd, cwd=HERE, check=True, capture_output=True, text=True)
        best = min(best, time.perf_counter() - start)
    return best, out.stdout + out.stderr


def measure(cmd):
    out = subprocess.run([sys.executable, "-c", MEASURE, *cmd], cwd=HERE, check=True, capture_output=True, text=True)
    wall, rss = out.stdout.split()
    return float(wall), int(rss)


def case(ebe, depth, threads, limit, repeat, scratch, perfetto):
    program = ["--", str(depth), str(threads)]
    plain, _ = best_run([ebe, "run", *program], repeat)
    traced, output = best_run([ebe, "run", "--trace", "--trace-limit", str(limit), *program], repeat)
    match = SUMMARY.search(output)
    if not match:
        raise RuntimeError(f"no trace summary in:\n{output}")
    events = int(match.group(2))
    size = TRACE.stat().st_size
    load, load_rss = measure([ebe, "inspect", "trace", str(TRACE)])
    pftrace = scratch / "trace.pftrace"
    export = export_rss = None
    if perfetto:
        export, export_rss = measure([ebe, "inspect", "trace", str(TRACE), "--format", "perfetto", "-o", str(pftrace)])
    return {
        "depth": depth,
        "threads": threads + 1,
        "events": events,
        "untraced_s": plain,
        "traced_s": traced,
        "ns_per_event": (traced - plain) * 1e9 / max(1, events),
        "trace_bytes": size,
        "bytes_per_event": size / max(1, events),
        "load_s": load,
        "load_rss_bytes": load_rss,
        "perfetto_s": export,
        "perfetto_rss_bytes": export_rss,
        "perfetto_bytes": pftrace.stat().st_size if perfetto else None,
    }


def mib(n):
    return f"{n / (1 << 20):.1f} MiB"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--ebe", help="the ebe binary (default: target/release/ebe, else ebe on PATH)")
    parser.add_argument("--depth", type=int, default=30, help="fib depth each thread computes (default 30)")
    parser.add_argument("--threads", type=int, nargs="+", default=[0, 3], help="worker threads besides main (default: 0 3)")
    parser.add_argument("--limit", default="0", help="--trace-limit for the recording (default 0: none)")
    parser.add_argument("--repeat", type=int, default=3, help="timed runs per program; the fastest counts (default 3)")
    parser.add_argument("--no-perfetto", action="store_true", help="skip the Perfetto export (about 34 bytes per event)")
    parser.add_argument("--json", type=Path, help="also write the results here")
    args = parser.parse_args()
    ebe = find_ebe(args.ebe)
    results = []
    with tempfile.TemporaryDirectory() as scratch:
        for threads in args.threads:
            results.append(case(ebe, args.depth, threads, args.limit, args.repeat, Path(scratch), not args.no_perfetto))
    print(f"{platform.machine()} {platform.system()}, fib({args.depth}), best of {args.repeat}\n")
    print("| Threads | Events | Untraced | Traced | Per event | Trace | Per event | Load | Load RSS | Perfetto export | Perfetto file |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for r in results:
        print(
            f"| {r['threads']} | {r['events']:,} | {r['untraced_s']:.2f} s | {r['traced_s']:.2f} s "
            f"| {r['ns_per_event']:.1f} ns | {mib(r['trace_bytes'])} | {r['bytes_per_event']:.2f} B "
            f"| {r['load_s']:.2f} s | {mib(r['load_rss_bytes'])} "
            + (f"| {r['perfetto_s']:.2f} s | {mib(r['perfetto_bytes'])} |" if r["perfetto_s"] is not None else "| – | – |")
        )
    if args.json:
        args.json.write_text(json.dumps({"machine": platform.machine(), "system": platform.system(), "results": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()

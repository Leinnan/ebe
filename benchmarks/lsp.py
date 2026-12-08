#!/usr/bin/env python3
"""Measure warm stdio LSP latency on identical small and dependency-heavy projects."""

import argparse
import json
import math
import os
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
import time


SOURCE = """struct Point { x: i32 }
fn main() {
    let point = Point { x: 1 };
    let value: i32 = 23;
    println("{} {}", point.x, value);
}
"""


def fixture(binary, temporary, name, dependencies):
    subprocess.run([binary, "new", name], cwd=temporary, check=True, stdout=subprocess.DEVNULL)
    root = temporary / name
    with (root / "ebe.toml").open("a") as manifest:
        manifest.write("\n[dependencies]\n")
        for package in range(dependencies):
            manifest.write(f'dep{package} = {{ path = "../dep{package}" }}\n')
            directory = temporary / f"dep{package}"
            directory.mkdir()
            (directory / "ebe.toml").write_text(f'[package]\nname = "dep{package}"\n')
            sources = directory / "src"
            sources.mkdir()
            for file in range(24):
                (sources / f"part{file}.ebe").write_text(
                    f"pub fn bench_{file}(x: i32) -> i32 {{ x + {file} }}\n"
                )
    imports = "".join(f"use dep{i};\n" for i in range(dependencies))
    main = root / "src" / "main.ebe"
    main.write_text(imports + SOURCE)
    return root, main


class Client:
    def __init__(self, binary, root):
        self.incoming = queue.Queue()
        self.unmatched = []
        self.id = 0
        self.process = subprocess.Popen(
            [binary, "lsp"], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            env={**os.environ, "EBE_LSP_TIMINGS": "1"},
        )
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        stream = self.process.stdout
        while header := stream.readline():
            length = int(header.split(b":", 1)[1])
            while line := stream.readline():
                if not line.strip():
                    break
            self.incoming.put(json.loads(stream.read(length)))
        self.incoming.put(None)

    def send(self, method, params=None, request_id=None):
        frame = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            frame["params"] = params
        if request_id is not None:
            frame["id"] = request_id
        body = json.dumps(frame).encode()
        self.process.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
        self.process.stdin.flush()

    def wait(self, matches):
        for index, reply in enumerate(self.unmatched):
            if matches(reply):
                return self.unmatched.pop(index)
        deadline = time.monotonic() + 30
        while True:
            reply = self.incoming.get(timeout=max(0, deadline - time.monotonic()))
            if reply is None:
                raise RuntimeError("language server exited")
            if matches(reply):
                return reply
            self.unmatched.append(reply)

    def request(self, method, params=None):
        self.id += 1
        self.send(method, params, self.id)
        reply = self.wait(lambda frame: frame.get("id") == self.id)
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply["result"]

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def summary(samples):
    ordered = sorted(samples)
    return "/".join(f"{ordered[math.ceil(q * len(ordered)) - 1]:.2f}" for q in (0.50, 0.95))


def measure(binary, root, main, iterations):
    client = Client(binary, root)
    try:
        client.request("initialize", {"rootUri": root.as_uri(), "capabilities": {}})
        client.send("initialized", {})
        uri = main.as_uri()
        text = main.read_text()
        client.send("textDocument/didOpen", {
            "textDocument": {"uri": uri, "languageId": "ebe", "version": 1, "text": text},
        })
        line = next(i for i, line in enumerate(text.splitlines()) if "point.x" in line)
        column = text.splitlines()[line].index("point.x")
        position = lambda column: {"textDocument": {"uri": uri}, "position": {"line": line, "character": column}}
        requests = {
            "hover": ("textDocument/hover", position(column + 1)),
            "completion": ("textDocument/completion", position(column + len("point."))),
        }
        for method, params in requests.values():
            assert client.request(method, params)
        version = 1
        for mode in ("idle", "check"):
            stop = threading.Event()
            started = threading.Event()
            errors = []

            def check():
                while not stop.is_set():
                    process = subprocess.Popen(
                        [binary, "check"], cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                    )
                    started.set()
                    _, stderr = process.communicate()
                    if process.returncode:
                        errors.append(stderr.decode(errors="replace"))
                        break

            worker = None
            logs = list((root / ".ebe").rglob("daemon.log"))
            log = logs[0] if logs else None
            before = log.stat().st_size if log else 0
            if mode == "check":
                worker = threading.Thread(target=check)
                worker.start()
                if not started.wait(timeout=5):
                    raise RuntimeError("ebe check did not start")
            samples = {name: [] for name in (*requests, "diagnostics")}
            try:
                for _ in range(iterations):
                    version += 1
                    changed = text.replace("= 23;", "= true;") if version % 2 == 0 else text
                    began = time.perf_counter()
                    client.send("textDocument/didChange", {
                        "textDocument": {"uri": uri, "version": version},
                        "contentChanges": [{"text": changed}],
                    })
                    for name, (method, params) in requests.items():
                        start = time.perf_counter()
                        assert client.request(method, params)
                        samples[name].append((time.perf_counter() - start) * 1000)
                    client.wait(lambda frame: frame.get("method") == "textDocument/publishDiagnostics"
                                and frame["params"].get("version") == version
                                and frame["params"]["uri"] == uri)
                    samples["diagnostics"].append((time.perf_counter() - began) * 1000)
            finally:
                stop.set()
                if worker:
                    worker.join()
            if errors:
                raise RuntimeError(errors[0])
            timings = {}
            if log:
                for name, queued, analysis in re.findall(
                    r"lsp timing: (\w+) queue_us=(\d+) analysis_us=(\d+)",
                    log.read_bytes()[before:].decode(errors="replace"),
                ):
                    if name in samples:
                        waits, work = timings.setdefault(name, ([], []))
                        waits.append(int(queued) / 1000)
                        work.append(int(analysis) / 1000)
            print(f"{root.name} {mode}", flush=True)
            for name, measurements in samples.items():
                detail = ""
                if name in timings:
                    waits, work = timings[name]
                    detail = f"  queue {summary(waits)}  analysis {summary(work)}"
                print(f"  {name:12} {summary(measurements)}{detail}", flush=True)
        client.request("shutdown")
        client.send("exit")
    finally:
        client.close()
        subprocess.run([binary, "daemon", "stop"], cwd=root, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--iterations", type=int, default=24)
    args = parser.parse_args()
    if args.iterations < 1:
        parser.error("--iterations must be positive")
    binary = args.binary.resolve(strict=True)
    print("p50/p95 milliseconds", flush=True)
    with tempfile.TemporaryDirectory(prefix="ebe-lsp-benchmark-") as directory:
        for name, count in (("small", 0), ("dependency-heavy", 12)):
            project, main = fixture(binary, Path(directory).resolve(), name, count)
            measure(binary, project, main, args.iterations)

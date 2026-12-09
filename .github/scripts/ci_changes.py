"""Select commit checks from the diff of the tree that CI will test."""

import json
import os
import posixpath
import re
import subprocess
import tomllib
from pathlib import Path


# The ignored Rust harnesses construct test projects using these packages. Follow their
# Ebe manifests as well, including native sources and headers read from sibling packages.
NATIVE_PROJECTS = {
    "libui": ("vendor/libui",),
    "imgui": ("vendor/imgui", "vendor/imgui_glfw", "vendor/imgui_raylib"),
    "sdl3": ("vendor/sdl3", "vendor/sdl3_image", "vendor/sdl3_ttf", "vendor/sdl3_mixer", "vendor/imgui_sdl3"),
    "box3d": ("vendor/box3d",),
    "tracy": ("vendor/tracy",),
    "iroh": ("vendor/iroh",),
}
GPU_PROJECTS = (
    "vendor/wgpu_sdl3", "vendor/iroh", "vendor/ebegine_bake", "vendor/ebegine_dev",
    "vendor/ebegine_world", "tests/ebegine", "tests/ebegine_extras",
)
ALL_SUITES = frozenset({"workspace", "vendor_docs", "vscode", "gpu", *NATIVE_PROJECTS})


def manifest(directory):
    with (directory / "ebe.toml").open("rb") as file:
        return tomllib.load(file)


def native_paths(value):
    if isinstance(value, str) and value.startswith("../"):
        yield value
    elif isinstance(value, list):
        for item in value:
            yield from native_paths(item)
    elif isinstance(value, dict):
        for item in value.values():
            yield from native_paths(item)


def vendor_dependencies(root, projects):
    visited = set()
    pending = list(projects)
    while pending:
        directory = pending.pop()
        if directory in visited:
            continue
        visited.add(directory)
        package = manifest(root / directory)
        for section in ("dependencies", "dev-dependencies"):
            for name, dependency in package.get(section, {}).items():
                if isinstance(dependency, dict) and "path" in dependency:
                    pending.append(posixpath.normpath(f"{directory}/{dependency['path']}"))
                elif isinstance(dependency, dict) and dependency.get("vendor"):
                    pending.append(f"vendor/{name}")
        for path in native_paths(package.get("native", {})):
            source = posixpath.normpath(f"{directory}/{path}")
            # A native include or source can refer to part of a sibling package.
            parts = source.split("/")
            if parts[0] == "vendor" and len(parts) >= 2:
                pending.append("/".join(parts[:2]))
    return {directory.split("/")[1] for directory in visited if directory.startswith("vendor/")}


def select_suites(root, paths):
    selected = set()
    vendor_packages = set()
    for path in paths:
        if path.startswith(("crates/", "core/", ".cargo/")) or path in {
            "Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml", ".gitattributes",
        }:
            return ALL_SUITES
        if path.startswith("vendor/"):
            selected.update(("workspace", "vendor_docs"))
            parts = path.split("/")
            if len(parts) < 3:
                return ALL_SUITES
            vendor_packages.add(parts[1])
        elif path.startswith(("tests/ebegine/", "tests/ebegine_extras/")):
            selected.update(("workspace", "gpu"))
        elif path.startswith("examples/inventory/"):
            selected.update(("workspace", "vscode"))
        elif path.startswith("editors/vscode/"):
            selected.add("vscode")
        elif path.startswith((
            "examples/", "tests/", "site/api-workspace/", "site/src/api-fixture/",
            "skills/ebe/", "benchmarks/projects/", "benchmarks/runtime/",
        )) or path == "assets/icon/ebe-icon-256.png":
            selected.add("workspace")
        elif path.startswith(("docs/", "site/", "assets/", "benchmarks/results/", "editors/zed/")) or path in {
            "README.md", "CHANGELOG.md", "AGENTS.md", "LICENSE-APACHE", "LICENSE-MIT",
            ".github/workflows/pages.yml",
        }:
            continue
        else:
            return ALL_SUITES

    if vendor_packages:
        # A deleted or unrecognized package may have had dependencies in the old tree.
        if any(not (root / "vendor" / name / "ebe.toml").is_file() for name in vendor_packages):
            return ALL_SUITES
        for suite, projects in {**NATIVE_PROJECTS, "gpu": GPU_PROJECTS}.items():
            if suite not in selected and vendor_packages & vendor_dependencies(root, projects):
                selected.add(suite)
    return selected


def changed_paths(root, base):
    if not re.fullmatch(r"[0-9a-f]{40}", base) or base == "0" * 40:
        raise ValueError("no base commit")
    # This also fails closed when the base object is missing from the checkout.
    subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], cwd=root, check=True)
    diff = subprocess.check_output(
        ["git", "diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--"], cwd=root,
    )
    return [os.fsdecode(path) for path in diff.split(b"\0") if path]


def workspace_matrix(runners, docs_runner, run_docs):
    entries = [
        {"runner": runner, "suite": "workspace", "vendor_docs": run_docs and runner != docs_runner}
        for runner in runners
    ]
    if run_docs:
        entries.append({"runner": docs_runner, "suite": "vendor-docs", "vendor_docs": True})
    return entries


def outputs_for(suites):
    native = [suite for suite in NATIVE_PROJECTS if suite in suites]
    native_runners = ["ubuntu-latest", "windows-latest"]
    if any(suite != "libui" for suite in native):
        native_runners.insert(1, "macos-latest")
    return {
        **{suite: suite in suites for suite in sorted(ALL_SUITES)},
        "native": bool(native),
        "native_selection": "-".join(native),
        "native_runners": native_runners,
        "cranelift_matrix": workspace_matrix(
            ["ubuntu-latest", "macos-latest", "windows-latest"], "windows-latest", "vendor_docs" in suites,
        ),
        "llvm_matrix": workspace_matrix(
            ["ubuntu-24.04", "ubuntu-24.04-arm", "macos-15", "macos-15-intel", "windows-latest"],
            "macos-15-intel", "vendor_docs" in suites,
        ),
    }


def main():
    root = Path.cwd()
    event = os.environ["GITHUB_EVENT_NAME"]
    if event == "workflow_dispatch" or os.environ.get("FORCED_PUSH") == "true":
        suites, reason = ALL_SUITES, "Full run requested or branch force-pushed."
    else:
        try:
            paths = changed_paths(root, os.environ.get("BASE_SHA", ""))
            suites = select_suites(root, paths)
            reason = f"Compared {len(paths)} changed paths with the base commit."
        except (ValueError, OSError, subprocess.CalledProcessError):
            suites, reason = ALL_SUITES, "Change detection could not establish coverage. Running all suites."
            print(f"::warning::{reason}")

    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        for key, value in outputs_for(suites).items():
            print(f"{key}={value if isinstance(value, str) else json.dumps(value, separators=(',', ':'))}", file=file)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as file:
        print("## Selected CI suites\n", file=file)
        print(reason, file=file)
        print("\n" + ("\n".join(f"- `{suite}`" for suite in sorted(suites)) or "No test inputs changed."), file=file)


if __name__ == "__main__":
    main()

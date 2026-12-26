#!/usr/bin/env python3
"""Decides how much of CI a change needs.

GitHub disables Actions on a fork that uses too much compute, so pull requests
and main test on Linux and Windows. The full four-system matrix runs in the
merge queue, by hand, on a change to the dependencies, and on a pull request
that carries the `all-platforms` label. macOS joins when macOS code changes.
A change to Markdown, the site, or the repository's GitHub settings alone is
tested on Linux only (the branding test reads the guide) and skips the Rust
lints. A change to ci.yml or to this script is tested like code.

A release is checked again on Linux and Windows, whatever its last push
changed. Its macOS app is experimental, and the version change in Cargo.toml
already ran the macOS tests, so the release does not spend another hour of a
Mac runner on them. Add MACOS to RELEASE once the Mac app is no longer
experimental.

Usage: ci-scope.py --repo <owner/name> --event <name> [--pr <number>]
                   [--before <sha> --after <sha>] [--release]
Writes `code` and `platforms` to $GITHUB_OUTPUT.
"""

import argparse
import fnmatch
import json
import os
import subprocess

LABEL = "all-platforms"
LINUX = "ubuntu-latest"
PULL_REQUEST = [LINUX, "windows-latest"]
# GitHub often has no free Apple silicon runner for macos-latest and cancels
# the job after 15 minutes. release.yml builds on this Intel runner too.
MACOS = "macos-26-intel"
EVERYTHING = [LINUX, MACOS, "windows-latest", "windows-11-arm"]
RELEASE = [LINUX, "windows-latest", "windows-11-arm"]
NO_BUILD = ["docs/*", "*.md", ".github/*"]
FULL = ["Cargo.toml", "Cargo.lock", ".cargo/*", "rust-toolchain*", "build.rs"]
CI = [".github/workflows/ci.yml", ".github/scripts/ci-scope.py"]


def matches(path, globs):
    """fnmatch's * crosses folders, so docs/* is the whole site."""
    return any(fnmatch.fnmatch(path, glob) for glob in globs)


def scope(event, paths, labels, release=False):
    """Whether the Rust code needs checking, and the systems to test on.

    `paths` is None when the change could not be read, which runs everything.
    """
    if release:
        return True, RELEASE
    if paths and all(matches(path, NO_BUILD) and not matches(path, FULL + CI) for path in paths):
        return False, [LINUX]
    if event not in ("pull_request", "push") or paths is None or LABEL in labels:
        return True, EVERYTHING
    if any(matches(path, FULL) for path in paths):
        return True, EVERYTHING
    systems = list(PULL_REQUEST)
    if any("macos" in path.lower() for path in paths):
        systems.insert(1, MACOS)
    return True, systems


def api(path, jq):
    out = subprocess.run(
        ["gh", "api", "--paginate", path, "--jq", jq], check=True, capture_output=True, text=True
    ).stdout
    return [line for line in out.splitlines() if line]


def changed(args):
    try:
        if args.event == "pull_request":
            return api(f"repos/{args.repo}/pulls/{args.pr}/files", ".[].filename")
        if args.event == "push" and args.before and set(args.before) != {"0"}:
            return api(f"repos/{args.repo}/compare/{args.before}...{args.after}", ".files[].filename")
    except subprocess.CalledProcessError:
        pass
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", required=True)
    parser.add_argument("--event", required=True)
    parser.add_argument("--pr")
    parser.add_argument("--before")
    parser.add_argument("--after")
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    labels = set()
    if args.event == "pull_request":
        labels = set(api(f"repos/{args.repo}/issues/{args.pr}/labels", ".[].name"))
    code, platforms = scope(args.event, changed(args), labels, args.release)
    print(f"Rust checks: {code}. Test systems: {', '.join(platforms)}.")
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        out.write(f"code={json.dumps(code)}\nplatforms={json.dumps(platforms)}\n")


if __name__ == "__main__":
    main()

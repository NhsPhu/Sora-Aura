#!/usr/bin/env python3
"""Generates THIRD-PARTY-NOTICES.txt from `cargo metadata --format-version 1 --locked`."""

import json
import subprocess
import sys
from pathlib import Path


def main() -> int:
    repo_root = Path(__file__).resolve().parent.parent
    out_path = repo_root / "THIRD-PARTY-NOTICES.txt"

    proc = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(f"cargo metadata failed:\n{proc.stderr}\n")
        return proc.returncode

    meta = json.loads(proc.stdout)
    workspace_ids = set(meta.get("workspace_members", []))

    third_party = []
    for pkg in meta.get("packages", []):
        if pkg.get("id") in workspace_ids:
            continue
        name = pkg.get("name", "")
        version = pkg.get("version", "")
        license_str = pkg.get("license") or pkg.get("license_file") or "UNKNOWN"
        repo = pkg.get("repository") or pkg.get("homepage") or ""
        third_party.append((name.lower(), name, version, license_str, repo))

    third_party.sort()

    lines = [
        "Sora Aura — Third-Party Software Notices",
        "========================================",
        "",
        "Sora Aura is dual-licensed under MIT OR Apache-2.0.",
        "This distribution includes the following open-source Rust crates:",
        "",
    ]

    for _, name, version, license_str, repo in third_party:
        entry = f"- {name} {version} — License: {license_str}"
        if repo:
            entry += f" ({repo})"
        lines.append(entry)

    lines.append("")
    lines.append(f"Total third-party crates: {len(third_party)}")
    lines.append("")

    out_path.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"Wrote {out_path} ({len(third_party)} third-party crates)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

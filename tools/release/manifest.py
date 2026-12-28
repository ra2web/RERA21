"""Record native archive timestamps before upload and verify the release on Linux."""

import hashlib
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

TARGETS = ("windows-x64.zip", "macos-arm64.dmg", "macos-x64.dmg", "linux-x64.tar.gz")


def utc(seconds):
    return datetime.fromtimestamp(seconds, timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")


def digest(path):
    md5 = hashlib.md5(usedforsecurity=False)
    sha256 = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            md5.update(block)
            sha256.update(block)
    return dict(name=path.name, bytes=path.stat().st_size, md5=md5.hexdigest(), sha256=sha256.hexdigest())


def receipt(path):
    return dict(**digest(path), packaged_utc=utc(path.stat().st_mtime),
                commit=os.environ["GITHUB_SHA"], run_id=os.environ["GITHUB_RUN_ID"],
                attempt=os.environ["GITHUB_RUN_ATTEMPT"])


def record(path):
    path.with_name(path.name + ".json").write_text(json.dumps(receipt(path)), encoding="utf-8")


def assemble(version):
    tag = "v" + version
    prefix = "RERA21-" + tag
    commit = os.environ["GITHUB_SHA"]
    run_id = os.environ["GITHUB_RUN_ID"]
    repo = os.environ["GITHUB_REPOSITORY"]
    run = f"https://github.com/{repo}/actions/runs/{run_id}"
    if subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip() != commit:
        raise ValueError("Source checkout does not match the workflow commit")

    incoming = Path("packages")
    names = [prefix + "-" + target for target in TARGETS]
    expected = set(names) | {name + ".json" for name in names}
    if {p.name for p in incoming.iterdir()} != expected:
        raise ValueError("Expected exactly four native archives and their build receipts")

    dist = Path("dist")
    dist.mkdir()
    records = []
    for name in names:
        path = incoming / name
        entry = json.loads((incoming / (name + ".json")).read_text(encoding="utf-8"))
        actual = digest(path)
        if (not actual["bytes"] or any(entry[k] != v for k, v in actual.items())
                or entry["commit"] != commit or entry["run_id"] != run_id):
            raise ValueError(f"Native build receipt mismatch for {name}")
        datetime.strptime(entry["packaged_utc"], "%Y-%m-%dT%H:%M:%SZ")
        path.rename(dist / name)
        records.append(entry)

    source = dist / (prefix + "-source.tar.gz")
    subprocess.run(["git", "archive", "--format=tar.gz", "--prefix=" + prefix + "/",
                    "--output=" + str(source), commit], check=True)
    records.append(receipt(source))
    info = dist / "BUILDINFO.json"
    data = dict(tag=tag, commit=commit, workflow=run, packages=records)
    info.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    for algorithm in ("md5", "sha256"):
        lines = [f"{row[algorithm]}  {row['name']}\n" for row in records + [digest(info)]]
        (dist / (algorithm.upper() + "SUMS")).write_text("".join(lines), encoding="utf-8")

    notes = Path("tools/release/NOTES.md").read_text(encoding="utf-8")
    rows = [f"| `{p['name']}` | {p['packaged_utc']} | `{p['md5']}` |" for p in records]
    notes += "\n".join(rows) + "\n\n"
    notes += f"[Source commit](https://github.com/{repo}/commit/{commit}) · [Build log]({run})\n"
    Path("release-notes.md").write_text(notes, encoding="utf-8")


if __name__ == "__main__":
    action, argument = sys.argv[1:]
    if action == "record":
        record(Path(argument))
    elif action == "assemble":
        assemble(argument)
    else:
        raise SystemExit("Expected record or assemble")

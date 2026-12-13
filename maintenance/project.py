"""Maintainer commands. Does not discover, start or install into games."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
PROJECT = "ViceLink-Optimized"
TAG = (ROOT / "maintenance/version.txt").read_text().strip()
PLUGIN = "ViceLink.dll"
BINARY = Path("target/release") / PLUGIN
DIST = Path("dist") / TAG
if not re.fullmatch(r"v[0-9]+[a-z0-9.+-]*", TAG):
    raise ValueError("Invalid release tag")


def run(*cmd, **opts):
    sp.run(cmd, check=True, **opts)


def output(*cmd):
    return sp.check_output(cmd, text=True).strip()


def update():
    run("git", "fetch", "--no-tags", "upstream", "main")
    run("git", "log", "--oneline", "upstream-clean..upstream/main")
    run("git", "diff", "--stat", "upstream-clean", "upstream/main")
    run("git", "diff", "--stat", "upstream-clean", "develop")


def cargo(*args):
    env = dict(os.environ)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
        f"--remap-path-prefix={Path.home()}=/user", f"--remap-path-prefix={ROOT}=/src"])
    env["VL_TEST_IP"] = "127.0.0.1"
    run("cargo", *args, env=env)


def build():
    cargo("build", "--release", "--locked", "-p", "vicelink-mp")
    check_plugin(BINARY)


def validate():
    # No external locale catalogs. Validate UI source encoding and required attribution.
    for directory in ("mp/src", "crates/vicelink-mp-ui/src"):
        for p in Path(directory).rglob("*.rs"):
            if "\ufffd" in p.read_text(encoding="utf-8"):
                raise ValueError(f"Invalid UI text {p}")
    credit = "Based on GotTwoApples by TideOPL and contributors: https://github.com/TideOPL/GotTwoApples"
    for path in ["README.md", "mp/src/runtime.rs", "INSTALL.md"]:
        if credit not in Path(path).read_text(encoding="utf-8"):
            raise ValueError("Missing credit in " + path)


def test():
    validate()
    cargo("test", "--release", "--locked", "--workspace", "--", "--test-threads=1")
    run("node", "--test", "cloud/test/worker.test.js")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_bytes(name, data):
    # Check both native strings and Win32 UTF-16 strings.
    for buf in (data, data.replace(b"\x00", b"")):
        if re.search(rb"(?i)(?:[a-z]:[\\/]users[\\/]|[a-z]:[\\/]conversation files[\\/]|github_pat_[a-z0-9_]{30,}|gh[pousr]_[a-z0-9]{30,}|-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----)", buf):
            raise ValueError("Profile path or credential pattern in " + name)
    if re.search(rb"(?<![\d.])(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{1,3}\.\d{1,3}(?![\d.])", data):
        raise ValueError("Private address in " + name)


def check_plugin(path):
    blob = path.read_bytes()
    pe = int.from_bytes(blob[60:64], "little")
    if blob[:2] != b"MZ" or blob[pe:pe+6] != b"PE\x00\x00\x64\x86":
        raise ValueError("Expected x64 PE")
    if TAG[1:].encode() not in blob:
        raise ValueError("Runtime version and release tag differ")
    check_bytes(str(path), blob)


def package(report):
    if output("git", "status", "--porcelain"):
        raise ValueError("Commit all source changes before packaging")
    if not report or not report.is_file():
        raise ValueError("Provide a reviewed UTF-8 test summary with --report")
    check_plugin(BINARY)
    head = output("git", "rev-parse", "HEAD")
    DIST.mkdir(exist_ok=True, parents=True)
    prefix = PROJECT + "-" + TAG
    src = DIST / (prefix + "-source.zip")
    bundle = DIST / (prefix + "-windows-x64.zip")
    run("git", "archive", "--format=zip", "--prefix=" + prefix + "/", "-o", str(src), "HEAD")
    with zipfile.ZipFile(src) as z:
        for n in z.namelist():
            if n.endswith("/"):
                continue
            if Path(n).suffix.lower() in {".rpf", ".xvd", ".ymt", ".awc", ".exe", ".asi", ".dll", ".pdb", ".log", ".pcapng", ".zip"} or Path(n).name.lower() in {".env", "settings.ini", "account.dat", "bans.txt"}:
                raise ValueError("Unexpected release file " + n)
            check_bytes(n, z.read(n))
    results = DIST / "TESTS.txt"
    results.write_text(f"{PROJECT} {TAG}\nCommit {head}\nBinary SHA-256 {digest(BINARY)}\n\n" +
                       report.read_text(encoding="utf-8-sig"), encoding="utf-8")
    check_bytes(results.name, results.read_bytes())
    shutil.copyfile(BINARY, DIST / PLUGIN)
    paths = ["LICENSE", "CHANGELOG.md", "INSTALL.md", "README.md", "NOTICE.md", "LICENSE-ATTRIBUTION.md", "AUTHORS.md"]
    with zipfile.ZipFile(bundle, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(BINARY, "mods/" + PLUGIN)
        for item in paths:
            z.write(item)
        z.write(results, results.name)
        for path in output("git", "ls-files", "LICENSES").splitlines():
            z.write(path)
    for name in ("INSTALL.md", "CHANGELOG.md"):
        shutil.copyfile(name, DIST / name)
    assets = [bundle, DIST / PLUGIN, src, results, DIST / "INSTALL.md", DIST / "CHANGELOG.md"]
    (DIST / "SHA256SUMS.txt").write_text("".join(f"{digest(p)}  {p.name}\n" for p in assets), encoding="ascii")
    verify()
    print(DIST)


def verify():
    entries = (DIST / "SHA256SUMS.txt").read_text().splitlines()
    if len(entries) != 6:
        raise ValueError("Incomplete release")
    for line in entries:
        value, name = line.split("  ", 1)
        if name != Path(name).name or digest(DIST / name) != value:
            raise ValueError("Checksum mismatch " + name)
    check_plugin(DIST / PLUGIN)
    with zipfile.ZipFile(DIST / f"{PROJECT}-{TAG}-windows-x64.zip") as z:
        if z.testzip() or z.read("mods/" + PLUGIN) != (DIST / PLUGIN).read_bytes():
            raise ValueError("Corrupt update")


def deploy(folder):
    # Explicit staging only. Refuse existing folders, including existing game roots.
    verify()
    if not folder:
        raise ValueError("Supply --stage with a new empty staging path")
    folder.mkdir(exist_ok=False)
    with zipfile.ZipFile(DIST / f"{PROJECT}-{TAG}-windows-x64.zip") as z:
        for n in z.namelist():
            if n.startswith("mods/") and ".." not in Path(n).parts:
                z.extract(n, folder)
    print("Staged update at", folder)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["build", "test", "update", "package", "deploy", "verify", "validate"])
    parser.add_argument("--report", type=Path)
    parser.add_argument("--stage", type=Path)
    args = parser.parse_args()
    if args.command == "package":
        package(args.report)
    elif args.command == "deploy":
        deploy(args.stage)
    else:
        globals()[args.command]()

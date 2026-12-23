import hashlib
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGET = "aarch64-unknown-none"

def copy_source(destination):
    files = subprocess.check_output(
        ["git", "ls-files", "-z"],
        cwd=ROOT,
    )

    for filename in files.decode().split("\0"):
        if not filename:
            continue

        source = ROOT / filename
        target = destination / filename

        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)

def build_kernel(source, features):
    target_dir = source / "target"

    command = [
        "cargo",
        "build",
        "--release",
        "--locked",
        "--target", TARGET,
        "--target-dir", str(target_dir),
    ]

    if features:
        command.extend(["--features", features])

    subprocess.run(
        command,
        cwd=source,
        check=True,
    )

    return target_dir / TARGET / "release/kernel"

def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def test_reproducible_build():
    with tempfile.TemporaryDirectory(
        prefix="lych-reproducible-"
    ) as directory:
        root = Path(directory)

        first = root / "first-build"
        second = root / "second-build"

        copy_source(first)
        copy_source(second)

        for features in (None, "scheduler-check"):
            configuration = features or "default"

            first_kernel = build_kernel(first, features)
            second_kernel = build_kernel(second, features)

            first_hash = sha256(first_kernel)
            second_hash = sha256(second_kernel)

            print(f"\nConfiguration: {configuration}")
            print(f"First build:  {first_hash}")
            print(f"Second build: {second_hash}")

            if first_hash != second_hash:
                raise RuntimeError(
                    f"Builds differ for {configuration}"
                )

            print(f"PASS: reproducible {configuration} build")

if __name__ == "__main__":
    test_reproducible_build()
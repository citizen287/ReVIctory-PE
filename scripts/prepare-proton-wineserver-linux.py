#!/usr/bin/env python3
"""Copy Proton to an isolated directory and replace only the copy's server."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def prepare(proton, server, output):
    proton, server, output = (Path(p).expanduser().resolve() for p in (proton, server, output))
    if output.exists():
        raise ValueError("output already exists; choose a fresh directory")
    if output == proton or proton in output.parents:
        raise ValueError("output must be outside the original Proton directory")
    if any((p / ".victory-root").is_file() for p in (output, *output.parents)):
        raise ValueError("keep the runtime copy outside the repository")
    original = proton / "files/bin/wineserver"
    if not (proton / "proton").is_file() or not original.is_file() or not server.is_file():
        raise ValueError("expected a Proton directory and a built wineserver file")
    original_hash, custom_hash = digest(original), digest(server)
    # Independent files: a later runtime fixup must not write through a
    # hardlink into Steam. Relative DLL links remain relative in the copy.
    shutil.copytree(proton, output, symlinks=True)
    replacement = output / "files/bin/wineserver"
    replacement.unlink()
    shutil.copy2(server, replacement)
    if digest(original) != original_hash:
        raise RuntimeError("original server changed during preparation")
    if digest(replacement) != custom_hash:
        raise RuntimeError("copied server checksum differs")
    identity = {
        "original": str(proton),
        "server_source": str(server),
        "original_server_sha256": original_hash,
        "custom_server_sha256": custom_hash,
        "client_startup_verified": False,
        "gameplay_verified": False,
    }
    # Preparation never means client compatibility. Run the synthetic
    # client against this copy and a separate test prefix before using it.
    (output / "victory-server-identity.json").write_text(json.dumps(identity, indent=2) + "\n")
    return identity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--proton", required=True, type=Path)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    try:
        prepare(args.proton, args.server, args.output)
    except (OSError, ValueError, RuntimeError) as error:
        parser.exit(2, f"{error}\n")
    print(f"Prepared {args.output}; client compatibility still needs verification.")


if __name__ == "__main__":
    main()

"""Find costly compute pipelines and build isolated, validated shader candidates.

Uses the interval JSON from a pipeline profile and previously exported DXIL
bitcode named <shader hash>.bc. Compiler commands are JSON argument arrays;
they run without a shell. Outputs are experiments, never installed in a cache.
See docs/shader-optimizer.md for the command contract and limitations.
"""

import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import subprocess
import sys


REPO = Path(__file__).resolve().parents[1]
COMPUTE = re.compile(r"\[compute ([0-9a-fA-F]{16})\]")
STEPS = ("assemble_original", "validate_original", "optimize", "assemble", "validate")


def read_profile(data):
    text = data.decode("utf-8-sig")
    if text.lstrip().startswith("{"):
        return json.loads(text)
    # The diagnostics meter reports only after completed recordings reset.
    # Unrelated logger output may be interleaved between the header and rows.
    intervals = []
    current = None
    for line in text.splitlines():
        if "victory_gpu::host::dispatch_times: dispatch timestamps: completed recordings only;" in line:
            fields = dict(re.findall(r"\b(frames|skipped|discarded)=(\d+(?:\.\d+)?)\b", line))
            if set(fields) != {"frames", "skipped", "discarded"}:
                raise ValueError("incomplete dispatch timing header")
            current = {"frames": float(fields["frames"]), "passes": [],
                       "skipped_samples": int(fields["skipped"]),
                       "discarded_samples": int(fields["discarded"])}
            rate = re.search(r"\bsample_rate=(\d+)\b", line)
            sampled_out = re.search(r"\bsampled_out=(\d+)\b", line)
            current["sample_rate"] = int(rate[1]) if rate else 1
            current["sampled_out"] = int(sampled_out[1]) if sampled_out else 0
            intervals.append(current)
        elif "victory_gpu::host::dispatch_times: dispatch time " in line:
            match = re.search(r"dispatch time (\d+(?:\.\d+)?) ms/frame, \d+ samples, "
                              r"mean [\d.]+ ms, max [\d.]+ ms: (direct|indirect) (\[compute [0-9a-fA-F]{16}\])\s*$", line)
            if not match or current is None:
                raise ValueError("unpaired or malformed dispatch timing row")
            name, ms = match[3].lower(), float(match[1])
            command = re.search(r", (\d+) samples, mean ([\d.]+) ms, max ([\d.]+) ms:", line)
            samples, mean, maximum = int(command[1]), float(command[2]), float(command[3])
            existing = next((p for p in current["passes"] if p["name"] == name), None)
            if existing is None:
                current["passes"].append({"name": name, "ms": ms,
                    "samples": samples, "command_total_ms": samples * mean, "max_command_ms": maximum})
            else:
                existing["ms"] += ms  # Direct and indirect spans of the same shader.
                existing["samples"] += samples
                existing["command_total_ms"] += samples * mean
                existing["max_command_ms"] = max(existing["max_command_ms"], maximum)
    if not intervals:
        raise ValueError("expected interval profile JSON or a dispatch timing log")
    return {"intervals": intervals, "measurement": "completed dispatch timestamp spans",
            "limitations": ["Retirement can move completed samples into a later frame interval.",
                            "Filtered, skipped, discarded and top-N omitted samples are not measured.",
                            "Sparse sample times are unscaled observed contributions, not estimates of total cost.",
                            "Timestamp commands perturb overlap; these are not baseline FPS measurements."]}


def number(value, name, positive=False):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{name} must be a finite number")
    if not math.isfinite(value) or value < 0 or (positive and value == 0):
        raise ValueError(f"{name} must be {'positive' if positive else 'nonnegative'} and finite")
    return value


def hotspots(profile, minimum, limit, ranking="frame"):
    """Frame-weighted attribution; absent top-N entries count as zero, not unknown wins."""
    totals = {}
    frames = 0
    for interval in profile["intervals"]:
        count = number(interval["frames"], "frames", positive=True)
        if int(count) != count:
            raise ValueError("frames must be an integer")
        frames += count
        seen = set()
        for item in interval["passes"]:
            match = COMPUTE.fullmatch(item["name"])
            if not match:
                continue  # A graphics span cannot be assigned to one of its stages.
            shader = match[1].lower()
            if shader in seen:
                raise ValueError(f"duplicate compute pipeline in an interval: {shader}")
            seen.add(shader)
            ms = number(item["ms"], "pipeline milliseconds")
            row = totals.setdefault(shader, {"weighted_ms": 0, "peak_ms": 0, "reported_frames": 0,
                                             "samples": 0, "command_ms": 0, "max_command_ms": 0})
            row["weighted_ms"] += ms * count
            row["peak_ms"] = max(row["peak_ms"], ms)
            row["reported_frames"] += count
            if ranking == "dispatch":
                if not {"samples", "command_total_ms", "max_command_ms"} <= item.keys():
                    raise ValueError("dispatch ranking requires completed dispatch sample statistics")
                n = number(item["samples"], "dispatch samples", positive=True)
                if int(n) != n:
                    raise ValueError("dispatch samples must be an integer")
                row["samples"] += n
                row["command_ms"] += number(item["command_total_ms"], "dispatch time")
                row["max_command_ms"] = max(row["max_command_ms"], number(item["max_command_ms"], "maximum dispatch time"))
    if not frames:
        raise ValueError("profile has no intervals")
    rows = []
    for shader, row in totals.items():
        result = dict(shader=shader, mean_attributed_ms=row["weighted_ms"] / frames,
                      peak_attributed_ms=row["peak_ms"], reported_frames=row["reported_frames"], profile_frames=frames)
        if ranking == "dispatch":
            result.update(mean_dispatch_ms=row["command_ms"] / row["samples"],
                          max_dispatch_ms=row["max_command_ms"], dispatch_samples=row["samples"])
        rows.append(result)
    field = "mean_dispatch_ms" if ranking == "dispatch" else "mean_attributed_ms"
    return sorted((row for row in rows if row[field] >= minimum),
                  key=lambda row: (-row[field], row["shader"]))[:limit]


def find_sources(directory):
    sources = {}
    for path in directory.rglob("*.bc"):
        if re.fullmatch(r"[0-9a-fA-F]{16}", path.stem):
            sources.setdefault(path.stem.lower(), []).append(path.resolve())
    return sources


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def outside_repo(path):
    path = path.resolve()
    if path.is_relative_to(REPO):
        raise ValueError("derived shader data must be outside the repository")
    return path


def commands_from(config):
    commands = config["commands"]
    for step in STEPS:
        args = commands[step]
        if not isinstance(args, list) or not args or not all(isinstance(a, str) and a for a in args):
            raise ValueError(f"{step} must be a nonempty argument array")
    if config.get("path_style", "native") not in ("native", "wine-z"):
        raise ValueError("path_style must be native or wine-z")
    return commands


def optimize(row, source, folder, config, timeout):
    """Validate both containers. Validation is not semantic equivalence or a GPU benchmark."""
    folder.mkdir()
    inputs = {"input": source, "original": folder / "original.dxil",
              "bitcode": folder / "candidate.bc", "candidate": folder / "candidate.dxil"}
    paths = {key: ("Z:" + str(value).replace("/", "\\")
                   if config.get("path_style") == "wine-z" else str(value))
             for key, value in inputs.items()}
    result = dict(row, source=str(source), source_sha256=digest(source),
                  source_bytes=source.stat().st_size, status="failed", steps=[],
                  correctness="not established", performance="not measured", approved=False)
    artifacts = {"assemble_original": "original", "optimize": "bitcode", "assemble": "candidate"}
    try:
        for step in STEPS:
            args = [arg.format_map(paths) for arg in config["commands"][step]]
            with (folder / f"{step}.txt").open("wb") as output:
                completed = subprocess.run(args, stdout=output, stderr=subprocess.STDOUT,
                                           timeout=timeout, check=False)
            result["steps"].append({"step": step, "argv": args, "exit": completed.returncode})
            if completed.returncode:
                raise ValueError(f"{step} failed with exit {completed.returncode}")
            if step in artifacts:
                artifact = inputs[artifacts[step]]
                if not artifact.is_file() or artifact.stat().st_size == 0:
                    raise ValueError(f"{step} did not produce a nonempty output")
        if digest(source) != result["source_sha256"]:
            raise ValueError("input changed during compilation")
        result.update(status="validated candidate", candidate=str(inputs["candidate"]),
                      candidate_sha256=digest(inputs["candidate"]),
                      candidate_bytes=inputs["candidate"].stat().st_size,
                      candidate_bitcode_bytes=inputs["bitcode"].stat().st_size)
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as error:
        result["error"] = str(error)
    return result


def run(profile_path, source_dir, output, config, minimum=1.0, limit=4, timeout=60, ranking="frame"):
    number(minimum, "minimum milliseconds", positive=True)
    number(timeout, "timeout", positive=True)
    if limit < 1:
        raise ValueError("limit must be positive")
    if ranking not in ("frame", "dispatch"):
        raise ValueError("ranking must be frame or dispatch")
    commands_from(config)
    output = outside_repo(output)
    source_dir = source_dir.resolve()
    if not source_dir.is_dir():
        raise ValueError("bitcode directory does not exist")
    if output.is_relative_to(source_dir) or source_dir.is_relative_to(output):
        raise ValueError("output must be separate from the bitcode directory")
    profile_bytes = profile_path.read_bytes()
    profile = read_profile(profile_bytes)
    selected = hotspots(profile, minimum, limit, ranking)
    sources = find_sources(source_dir)
    output.mkdir(parents=True, exist_ok=False)
    report = {"profile": str(profile_path.resolve()),
              "profile_sha256": hashlib.sha256(profile_bytes).hexdigest(),
              "profile_measurement": profile.get("measurement", "pipeline binding spans"),
              "profile_limitations": profile.get("limitations", []),
              "skipped_samples": sum(i.get("skipped_samples", 0) for i in profile["intervals"]),
              "discarded_samples": sum(i.get("discarded_samples", 0) for i in profile["intervals"]),
              "sampled_out": sum(i.get("sampled_out", 0) for i in profile["intervals"]),
              "sample_rates": sorted({i.get("sample_rate", 1) for i in profile["intervals"]}),
              "tools": config, "ranking": ranking, "results": [], "approved": False,
              "limitations": [
                  "Times are pipeline-span attribution, not isolated shader execution time.",
                  "Missing top-N contributions count as zero; means can underestimate cost.",
                  "Compiler validation does not prove equivalent pixels or faster execution.",
                  "No candidates are installed; GPU comparisons and timing are still required."]}
    for row in selected:
        matches = sources.get(row["shader"], [])
        if len(matches) != 1:
            result = dict(row, status="missing input" if not matches else "ambiguous input", approved=False)
        else:
            result = optimize(row, matches[0], output / row["shader"], config, timeout)
        report["results"].append(result)
        # Preserve completed work if a later compiler invocation fails or is interrupted.
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    if not selected:
        (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", type=Path)
    parser.add_argument("bitcode_dir", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--tools", required=True, type=Path, help="trusted compiler command JSON")
    parser.add_argument("--min-ms", type=float, default=1.0)
    parser.add_argument("--limit", type=int, default=4)
    parser.add_argument("--timeout", type=float, default=60)
    parser.add_argument("--rank", choices=("frame", "dispatch"), default="frame",
                        help="rank by observed time/frame or mean time per sampled dispatch; --min-ms uses that unit")
    args = parser.parse_args()
    try:
        report = run(args.profile, args.bitcode_dir, args.output,
                     json.loads(args.tools.read_text()), args.min_ms, args.limit, args.timeout, args.rank)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"{error}\n")
    for row in report["results"]:
        field, unit = ("mean_dispatch_ms", "ms/sampled dispatch") if args.rank == "dispatch" else ("mean_attributed_ms", "ms attributed/frame")
        print(f'{row["shader"]}: {row[field]:.2f} {unit}; {row["status"]}')
    print(f'Report: {args.output / "report.json"}; no candidates installed')
    return int(any(row["status"] != "validated candidate" for row in report["results"]))


if __name__ == "__main__":
    sys.exit(main())

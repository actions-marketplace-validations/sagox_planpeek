#!/usr/bin/env bash
set -euo pipefail

# Reproducible benchmark for planpeek CLI & MCP vs Python3 baseline.
# Usage: ./bench/run_bench.sh [runs]

RUNS="${1:-15}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${ROOT}/target/release/planpeek"

if [ ! -x "$BIN" ]; then
  echo "Building release binary..."
  (cd "$ROOT" && cargo build --release --bin planpeek >/dev/null)
fi

BIN_BYTES="$(stat -c%s "$BIN" 2>/dev/null || stat -f%z "$BIN")"
echo "Hardware: $(uname -s) $(uname -m) | CPU: $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2 | xargs || sysctl -n machdep.cpu.brand_string 2>/dev/null || echo unknown)"
echo "Binary  : ${BIN_BYTES} bytes ($((BIN_BYTES / 1024)) KB)"
echo "Runs    : ${RUNS} median CLI invocations + 500-iter MCP stdio throughput"
echo ""

python3 - "$BIN" "$ROOT" "$RUNS" <<'PY'
import json, os, re, statistics, subprocess, sys, tempfile, time

bin_path, root, runs = sys.argv[1], sys.argv[2], int(sys.argv[3])
before_p = os.path.join(root, "fixtures", "pg_before.json")
after_p = os.path.join(root, "fixtures", "pg_after.json")
mig_dir = os.path.join(root, "fixtures", "migrations")

def bench_cmd(cmd, n=runs):
    times = []
    for _ in range(n):
        t0 = time.perf_counter()
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        times.append((time.perf_counter() - t0) * 1000.0)
    return statistics.median(times)

with tempfile.TemporaryDirectory() as tmp:
    flame_svg = os.path.join(tmp, "flame.svg")
    diff_svg = os.path.join(tmp, "diff.svg")

    r_analyze = bench_cmd([bin_path, "analyze", before_p, "--format", "json"])
    r_flame = bench_cmd([bin_path, "flame", before_p, "--out", flame_svg])
    r_diff = bench_cmd([bin_path, "diff", before_p, after_p, "--out", diff_svg])
    r_scan = bench_cmd([bin_path, "scan", mig_dir, "--format", "json"])

    p_analyze = bench_cmd([
        "python3", "-c",
        "import json, sys; d=json.load(open(sys.argv[1])); "
        "walk=lambda n: 1+sum(walk(c) for c in n.get('Plans',[])); "
        "print(json.dumps({'nodes': walk(d[0]['Plan'])}))",
        before_p,
    ])
    p_flame = bench_cmd([
        "python3", "-c",
        "import json, sys; d=json.load(open(sys.argv[1])); "
        "open(sys.argv[2],'w').write(f'<svg><text>{d[0][\"Execution Time\"]}</text></svg>')",
        before_p, flame_svg,
    ])
    p_diff = bench_cmd([
        "python3", "-c",
        "import json, sys; a=json.load(open(sys.argv[1]))[0]; b=json.load(open(sys.argv[2]))[0]; "
        "print(a['Execution Time']-b['Execution Time'])",
        before_p, after_p,
    ])
    p_scan = bench_cmd([
        "python3", "-c",
        "import os, re, sys; "
        "hits=0\n"
        "for r,_,fs in os.walk(sys.argv[1]):\n"
        "  for f in fs:\n"
        "    if f.endswith(('.sql','.prisma')):\n"
        "      txt=open(os.path.join(r,f)).read()\n"
        "      hits += len(re.findall(r'SELECT\\s+\\*|OFFSET\\s+\\d+|LOWER\\(', txt, re.I))\n"
        "print(hits)",
        mig_dir,
    ])

    print("CLI Subprocess Median Latency (cold process startup included):")
    for label, r_ms, p_ms in [
        ("analyze (EXPLAIN JSON -> diagnostics + DDL)", r_analyze, p_analyze),
        ("flame   (EXPLAIN JSON -> flamegraph SVG)", r_flame, p_flame),
        ("diff    (before/after -> diff + diff.svg)", r_diff, p_diff),
        ("scan    (SQL + Prisma migrations audit)", r_scan, p_scan),
    ]:
        speedup = p_ms / r_ms
        print(f"  {label:46s} | Rust: {r_ms:5.2f} ms ({1000.0/r_ms:6.0f} ops/s) | Python3: {p_ms:5.2f} ms | {speedup:4.1f}x faster")

print("")
print("MCP Stdio Single-Process Throughput (500 calls/tool):")
before_raw = open(before_p).read()
after_raw = open(after_p).read()
sql_raw = open(os.path.join(mig_dir, "002_alter_and_queries.sql")).read()

proc = subprocess.Popen(
    [bin_path, "mcp"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
    bufsize=1,
)
iters = 500
calls = [
    ("analyze_explain_plan", {"plan": before_raw}),
    ("generate_flamegraph_svg", {"plan": before_raw}),
    ("generate_diff_svg", {"before": before_raw, "after": after_raw}),
    ("scan_sql_migrations", {"sql": sql_raw}),
]
for idx, (tool, args) in enumerate(calls):
    t0 = time.perf_counter()
    for i in range(iters):
        req = json.dumps({
            "jsonrpc": "2.0",
            "id": idx * iters + i + 1,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args},
        })
        proc.stdin.write(req + "\n")
        proc.stdin.flush()
        line = proc.stdout.readline()
        assert line, "empty MCP response"
    dt = time.perf_counter() - t0
    us = (dt / iters) * 1_000_000.0
    print(f"  {tool:26s} | {us:6.1f} us/call | {iters/dt:8.0f} calls/sec")

proc.stdin.close()
proc.wait()
PY

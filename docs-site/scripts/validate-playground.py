#!/usr/bin/env python3
"""Bounded real runner gate. Reads the actually imported TS example array on stdin."""
import importlib.util
import json
import os
from pathlib import Path
import re
import sys
import urllib.error
import urllib.request

if sys.version_info[:3] != (3, 12, 12):
    raise SystemExit("Use the pinned managed Python 3.12.12 interpreter")

site = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("sema_playground_runner", site / "playground/server.py")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)
examples = json.load(sys.stdin)
expected = {
    "hello": r"hello from Cortex SEMA\n",
    "fibonacci": r"fib\(10\) = 55\n",
    "strings-templates": r"single quotes\ncafé with a\nnewline escape\nprice= 1234\.50\n\{literal\} braces around double quotes\nraw template: \\d\+ interpolates, \\d stays literal\nref=8842\n",
    "regex-match": r"fee=250 currency=EUR \| ref=8842\n",
    "structured-data": r"page on-call now\n",
    "operators": r"EUR 1749\n",
    "semantic-dedup": r'unique=\["cat", "dog"\]\ngroups=2\nfirst_group_size=3\n',
    "agent-loop": r"stopped=(?:3 facts=9 confidence=0\.68\d*|4 facts=10 confidence=0\.72\d*)\n",
    "contracts": r"outstanding_minor=4300\n",
    "meter": r"calls=2 prompt_tokens=6 budget_blocked=true\n",
    "budget": r"BudgetExceeded: second model call blocked\n",
    "simulate": r"Gateway latency rose after deploy 42; rollback restored service\.\n",
    "policy": r"\(deterministic\) Acknowledged: Return a short local-only incident summary\n",
}
if len(examples) != len(expected) or {row["id"] for row in examples} != set(expected):
    raise SystemExit("Every actual playground example needs a reviewed output assertion")

url = os.environ.get("SEMA_PLAYGROUND_URL")
def execute(source):
    if not url:
        return runner.execute(source)
    request = urllib.request.Request(url.rstrip("/") + "/run", data=json.dumps({"source": source}).encode(), headers={"Content-Type": "application/json"}, method="POST")
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, json.load(error)

results = []
for row in examples:
    status, payload = execute(row["source"])
    if status != 200 or payload["status"] != "ok" or not re.fullmatch(expected[row["id"]], payload["output"]):
        raise SystemExit(f"{row['id']}: unexpected real runner result: {status} {payload}")
    if row["id"] == "agent-loop":
        fields = dict(part.split("=", 1) for part in payload["output"].strip().split())
        iteration = int(fields["stopped"])
        expected_mean = {3: 0.68, 4: 0.725}[iteration]
        if abs(float(fields["confidence"]) - expected_mean) > 1e-12:
            raise SystemExit(f"agent-loop: incorrect Beta posterior: {payload}")
    results.append({"id": row["id"], "http_status": int(status), "payload": payload})

negative = [
    ("parse-rejection", "def main() -> None !{}:\n    assert false\n", 422, "error", "`assert` is reserved and not a Sema statement: use `ensure <cond>` for a hard contract (raises ContractViolation) or `check <cond>` for a soft monitored check"),
    ("policy-denial", 'def main() -> None !{fs.write}:\n    fs.write("denied.txt", "must not be written")\n', 422, "error", "Denied"),
    # `while true` stops at the runtime's 1,000,000-iteration while cap long before
    # the runner deadline; bounded nested loops actually outlive the 3 s limit.
    ("timeout", "def main() -> None !{}:\n    for i in range(100000):\n        for j in range(100000):\n            pass\n", 408, "timeout", "Execution exceeded the 3 second limit."),
]
for name, source, expected_status, expected_kind, diagnostic in negative:
    status, payload = execute(source)
    if status != expected_status or payload["status"] != expected_kind or diagnostic not in payload["output"]:
        raise SystemExit(f"{name}: unexpected real runner result: {status} {payload}")
    results.append({"id": name, "http_status": int(status), "payload": payload})
print(json.dumps({"schema": "sema.playground-evidence/v1", "transport": "http" if url else "real-execute", "status": "PASS", "cases": results}))

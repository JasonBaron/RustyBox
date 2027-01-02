#!/usr/bin/env bash
# Scan the working tree or an already built local image. Keep raw matches out of CI logs.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
report=$(mktemp)
trap 'rm -f "$report"' EXIT
options=(--scanners vuln,secret --format json --output "$report" --no-progress)
case "$#" in
  0) trivy fs "${options[@]}" --skip-dirs .git --skip-dirs dist --skip-dirs target . ;;
  1) trivy image "${options[@]}" --image-src docker --platform linux/amd64 "$1" ;;
  *) echo "Usage: $0 [local-image]" >&2; exit 2 ;;
esac
python3 - "$report" "$#" <<'PY'
import collections, json, os, sys
with open(sys.argv[1]) as f:
    results = json.load(f)["Results"]
if sys.argv[2] == "0" and not any(r["Target"] == "Cargo.lock" for r in results):
    raise SystemExit("Expected a Rust lockfile scan")
if sys.argv[2] == "1" and not any(r.get("Class") == "os-pkgs" for r in results):
    raise SystemExit("Expected OS package results")
counts = collections.Counter()
high = collections.defaultdict(set)
blocked = 0
for r in results:
    for secret in r.get("Secrets") or []:
        print("Secret finding", secret["RuleID"], r["Target"], secret.get("StartLine"))
        blocked += 1
    for vuln in r.get("Vulnerabilities") or []:
        severity = vuln["Severity"]
        counts[severity] += 1
        if severity == "HIGH":
            high[vuln["VulnerabilityID"]].add(vuln["PkgName"])
        if severity in ("CRITICAL", "HIGH"):
            fix = vuln.get("FixedVersion")
            print(severity, vuln["VulnerabilityID"], vuln["PkgName"], fix or "no listed fix")
            if severity == "CRITICAL" or fix:
                blocked += 1
print("Distinct high severity IDs", len(high))
print("Vulnerability counts", dict(counts), "Blocking findings", blocked)
if summary := os.getenv("GITHUB_STEP_SUMMARY"):
    target = "source and Cargo.lock" if sys.argv[2] == "0" else "Linux AMD64 image"
    secrets = sum(len(r.get("Secrets") or []) for r in results)
    with open(summary, "a", encoding="utf-8") as out:
        print(f"### Trivy scan of {target}", file=out)
        print(f"{sum(counts.values())} vulnerabilities ({counts['CRITICAL']} critical, "
              f"{counts['HIGH']} high), {secrets} secret matches, {blocked} blocking findings.",
              file=out)
        if high:
            print(f"\n{len(high)} distinct high severity IDs across {counts['HIGH']} package matches.\n", file=out)
            print("| Advisory | Packages |\n| --- | --- |", file=out)
            for advisory, packages in sorted(high.items()):
                print(f"| {advisory} | {', '.join(sorted(packages))} |", file=out)
sys.exit(int(blocked > 0))
PY

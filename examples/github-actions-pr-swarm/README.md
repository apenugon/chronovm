# Cookbook #10: Autonomous GitHub Actions PR Review, Fix & Test Swarm

Fan out 4–16 hardware-isolated **4-vCPU / 8 GiB Linux 6.12 microVM** workers on every pull request (including untrusted fork PRs) in **`2.75 ms`**, 3-way merge clean autofixes in **`~50 ms`**, emit a signed `SHA-256` receipt directly into `$GITHUB_STEP_SUMMARY`, and cut 4-vCPU CI runner spend by **75%+** on **ChronoVM Pro (`$149/mo` w/ `$150/mo` credit)**.

## Files
- `pr_swarm.py` — Typed (`mypy --strict`), zero-dependency Python runner supporting `--dry-run`, `--json`, live execution, and automatic `$GITHUB_STEP_SUMMARY` Markdown reports.
- `chronovm-pr-swarm.yml` — Copy-paste GitHub Actions workflow template.

## Run Locally (Zero Signup Required)
```bash
PYTHONPATH=sdk/python python3 examples/github-actions-pr-swarm/pr_swarm.py --dry-run
PYTHONPATH=sdk/python python3 examples/github-actions-pr-swarm/pr_swarm.py --dry-run --json
```

## Run Live in GitHub Actions
Add `CHRONOVM_API_KEY` from [chronovm.com/pro](https://chronovm.com/pro) to **Settings -> Secrets and variables -> Actions**, copy `chronovm-pr-swarm.yml` into `.github/workflows/`, and open a PR.

Full architecture guide: **[chronovm.com/docs/github-actions-swarms](https://chronovm.com/docs/github-actions-swarms)**.

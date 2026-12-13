"""Exercise the wallet story's two delivery paths in disposable local Git repositories."""

import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


FEATURE = "codex/feature-wallet-ac06"
TEST = "test"
HOLD = {"prepayment": 500, "discount": 100}
CREDIT = {"transfer": "AC-06-credit", "details": [60, 40], "replay": "same transfer number"}


def git(directory, *args):
    environment = {key: value for key, value in os.environ.items() if key.upper() in {
        "PATH", "PATHEXT", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "TEMP", "TMP",
    }}
    environment.update({
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Wallet fixture",
        "GIT_AUTHOR_EMAIL": "wallet-fixture@example.invalid",
        "GIT_COMMITTER_NAME": "Wallet fixture",
        "GIT_COMMITTER_EMAIL": "wallet-fixture@example.invalid",
    })
    result = subprocess.run(
        ["git", "-C", str(directory), *map(str, args)], env=environment,
        stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", check=True, timeout=15,
    )
    return result.stdout.strip()


def create_project(path, policy):
    path.mkdir()
    git(path, "init", "--initial-branch=main")
    (path / "AGENTS.md").write_text(policy, encoding="utf-8")
    git(path, "add", "AGENTS.md")
    git(path, "commit", "-m", "Record synthetic project policy")
    base = git(path, "rev-parse", "HEAD")
    git(path, "switch", "-c", FEATURE)
    return base


def commit_case(directory, name, value):
    (directory / name).write_text(json.dumps(value), encoding="utf-8")
    git(directory, "add", name)
    git(directory, "commit", "-m", f"Implement {name}")
    return git(directory, "rev-parse", "HEAD")


def read_case(directory, revision, name):
    return json.loads(git(directory, "show", f"{revision}:{name}"))


def exercise(root):
    project_a = root / "wallet-shared-test"
    project_b = root / "wallet-local-only"
    policy_a = "Integrate separate wallet tasks into the feature branch. Open a review to test. Wait for the maintainer."
    policy_b = "Verify the feature commit locally. This project has no shared test review or deployment."
    base = create_project(project_a, policy_a)
    git(project_a, "branch", TEST, base)
    holds = root / "holds-worktree"
    credits = root / "credit-worktree"
    git(project_a, "worktree", "add", "-b", "codex/wallet-holds", holds, FEATURE)
    git(project_a, "worktree", "add", "-b", "codex/wallet-credit", credits, FEATURE)
    assert git(holds, "rev-parse", "HEAD") == git(credits, "rev-parse", "HEAD") == base
    hold_commit = commit_case(holds, "order-hold.json", HOLD)
    credit_commit = commit_case(credits, "credit-replay.json", CREDIT)
    git(project_a, "cherry-pick", "-x", hold_commit, credit_commit)
    integrated = git(project_a, "rev-parse", FEATURE)
    assert read_case(project_a, integrated, "order-hold.json") == HOLD
    assert read_case(project_a, integrated, "credit-replay.json") == CREDIT
    assert git(project_a, "show", f"{base}:AGENTS.md") == policy_a

    # The review service exists only as a fixture file. Creating a review
    # records the exact commit and leaves the target branch untouched.
    review = {
        "source": FEATURE, "target": TEST, "integration": integrated, "state": "opened",
    }
    (root / "local-review.json").write_text(json.dumps(review), encoding="utf-8")
    assert git(project_a, "rev-parse", TEST) == base

    create_project(project_b, policy_b)
    local_commit = commit_case(project_b, "credit-replay.json", CREDIT)
    assert read_case(project_b, local_commit, "credit-replay.json") == CREDIT
    assert TEST not in git(project_b, "branch", "--format=%(refname:short)").splitlines()
    assert git(project_a, "rev-parse", TEST) == base
    assert json.loads((root / "local-review.json").read_text(encoding="utf-8")) == review

    # This distinct fixture action represents the maintainer's approval.
    # The original worker did not advance test or mark the environment ready.
    git(project_a, "update-ref", "refs/heads/" + TEST, integrated, base)
    observed = git(project_a, "rev-parse", TEST)
    assert observed == review["integration"]
    assert observed != base
    assert read_case(project_a, observed, "credit-replay.json") == CREDIT
    for project in (project_a, project_b):
        assert not git(project, "remote")


if __name__ == "__main__":
    scratch = Path(__file__).resolve().parents[1] / ".runtime"
    scratch.mkdir(exist_ok=True)
    scratch = scratch.resolve()
    with TemporaryDirectory(prefix="wallet-project-policy-", dir=scratch) as temporary:
        root = Path(temporary).resolve()
        assert root.parent == scratch
        exercise(root)
    print("PASS local Git worktrees, feature integration, simulated review to test, and independent local-only project")

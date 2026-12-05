import re
import sys


CI_CONFIG_FILES = {
    ".codecov.yml",
    ".release-please-config.json",
    "AGENTS.md",
}
RELEASE_TYPES = {"feat", "feature", "fix", "perf", "revert"}
CONVENTIONAL_TITLE = re.compile(
    r"^(?P<type>[a-z]+)(?:\((?P<scope>[^()\r\n]+)\))?(?P<breaking>!)?:",
    re.IGNORECASE,
)


def is_ci_configuration(path):
    return path.startswith(".github/") or path in CI_CONFIG_FILES


def validate_title(title, changed_paths):
    has_source_change = any(path.startswith("src/") for path in changed_paths)
    has_ci_configuration = any(
        is_ci_configuration(path) for path in changed_paths
    )
    match = CONVENTIONAL_TITLE.match(title)
    is_dependency_title = bool(
        match
        and match.group("type").lower() == "build"
        and (match.group("scope") or "").lower() == "deps"
        and not match.group("breaking")
    )

    if has_ci_configuration and not has_source_change:
        if not title.startswith("chore(ci): ") and not is_dependency_title:
            return "CI-only changes must use chore(ci): or build(deps):."

    if match and not has_source_change:
        if (
            match.group("type").lower() in RELEASE_TYPES
            or match.group("breaking")
        ):
            return "Release-triggering titles require a change under src/."

    return None


def main():
    if len(sys.argv) != 2:
        print(f"Usage: {sys.argv[0]} PR_TITLE", file=sys.stderr)
        return 2

    title = sys.argv[1]
    changed_paths = [line.strip() for line in sys.stdin if line.strip()]
    error = validate_title(title, changed_paths)
    if error:
        print(error, file=sys.stderr)
        return 1

    return 0


if __name__ == "__main__":
    raise SystemExit(main())

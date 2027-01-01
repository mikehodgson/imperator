#!/usr/bin/env python3
"""Reject old branding and namespaces outside documented Maximus compatibility."""

from pathlib import Path
import re
import subprocess
import sys


ROOT = Path(__file__).resolve().parent.parent
LEGACY_COMMANDS = {
    "maxtoss": {
        "crates/imp-config/src/v3_control.rs",
        "crates/imp-config/tests/maxctl.rs",
        "crates/impcfg/src/menus.rs",
        "crates/impcfg/src/references.rs",
        "crates/imp-tools/tests/imptoss.rs",
        "crates/impd/src/event_actions.rs",
        "crates/impd/tests/e2e.rs",
        "docs/compatibility.md",
        "docs/configuration.md",
        "roadmap/M08-chat-console-events.toml",
        "roadmap/M11-fidonet.toml",
    },
}
OLD_PRODUCT_IDENTIFIERS = re.compile(
    r"\bMaximus\s*(?:v?4|IV)\b|\bMaximus4\b", re.IGNORECASE
)
OLD_PRODUCT_BRANDING = re.compile(
    r"\b(?:product|project|welcome to|powered by)\s+Maximus\b", re.IGNORECASE
)
OLD_PRODUCT_VERSION = re.compile(
    r"\b(?:Imperator|product|project)\s+v[34]\b|"
    r"\b(?:welcome to|powered by)\s+v[34]\b|"
    r"\bv[34]\s+(?:product|project|BBS|application)\b|"
    r"\bMaximus\s+v3\b|"
    r"\bv[34]-(?:only|era|format)\b|"
    r"\b(?:as in|like|from)\s+v[34]\b|"
    r"(?<!GPL )\bv[34](?:['’]s)?\s+(?:own\s+)?(?:default\s+)?"
    r"(?:sample|files?|formats?|data|directory|layout|menu commands?|importer|"
    r"database|source(?: tree)?|content|code|colou?r syntax|"
    r"default configuration|exporter|round[- ]trip|caller|workflows?|"
    r"defaults?|system|server|installation|install|keywords?|settings|"
    r"passwords?|intrinsic(?: table)?|level|tools?|utilit(?:y|ies)|stores?|"
    r"binary indexes?|control[- ]files?|rules|output(?: model)?|"
    r"indexes?|resolved|used|executes?|runs?|ran|builds?|parses?|compiles?|"
    r"language[- ]file mechanism|events? files?|\.?CTL files?)\b|"
    r"\bv[34]\s*(?:→|->)\s*v[34]\b",
    re.IGNORECASE,
)
HISTORICAL_PRODUCT_MENTIONS = {
    ("docs/compatibility.md", "Maximus v3"),
    ("crates/imp-import/src/lib.rs", "Maximus v3"),
    ("crates/imp-import/tests/framework.rs", "Maximus v3"),
    ("docs/requirements.md", "Replace Maximus/Maximus4 when they name this project"),
    ("roadmap/M12-release.toml", "Replace Maximus/Maximus4 with Imperator"),
    ("roadmap/M12-release.toml", "flags unapproved Maximus/Maximus4 product branding"),
    (
        "roadmap/M12-release.toml",
        "v3 or v4 used as product names in tracked project-facing prose and comments",
    ),
}
OLD_CRATE_NAMES = re.compile(
    r"\bmax-(?:admin|config|core|display|door|ftn|import|legacy|mex|net|paths|"
    r"session|store|term|xfer|tools|v3-lab)\b|"
    r"\bmax_(?:admin|config|core|display|door|ftn|import|legacy|mex|net|paths|"
    r"session|store|term|xfer)\b",
    re.IGNORECASE,
)
OLD_EXECUTABLES = re.compile(
    r"\b(?:maxctl|maxd|maxcon|max-import|max-tools|max-v3-lab)\b", re.IGNORECASE
)
OLD_ENVIRONMENT_VARIABLES = re.compile(r"\bMAXIMUS_[A-Z0-9_]+\b")
LEGACY_UTILITY_INVOCATIONS = re.compile(r"\bimp-tools\s+(?:maxfb|maxtoss)\b", re.IGNORECASE)
# The `max.ctl` parser tests are named after the file, not the old executable.
CONFIG_TEST_LINK = re.compile(r"\]\(([^)]*crates/imp-config/tests/maxctl\.rs)\)")
REFERENCE_ONLY_PREFIXES = ("docs/v3-reference/", "tests/fixtures/v3/")
CHECKER_PATH = "scripts/check_product_identity.py"
REQUIRED_COMPATIBILITY_ENTRIES = (
    "max.ctl",
    "max.prm",
    "max.mh",
    "MAXIMUS.QWK",
    "MAXIMUS.REP",
    "MaxEd",
    "MaxedHelp",
    "v4_*",
    "v4_colour_*",
    "v4color",
    "impv4.mh",
    "Max_*",
    "Maximus v3",
    " (v3 #N)",
    "max.ctl.v3.bak",
    "Family::Maximus",
    "maxtoss",
    "max_hash",
    "max_hash_str",
    "imp-v3-lab",
    "Maximus 3.01",
    "MAXIMUS.*",
    "MAXIMUS",
    "v3_control",
    "V4Settings",
    "settings.v4",
    "--v3",
    "IMP_V3_MEX_SOURCE",
)
REQUIRED_DOCUMENT_IDENTITY = {
    "docs/compatibility.md": ("Imperator", "Maximus 3.02"),
    "docs/v3-reference/README.md": ("Imperator", "Maximus 3.02"),
}
REQUIRED_COMPATIBILITY_TESTS = (
    "crates/imp-config/tests/fixture_tree.rs",
    "crates/imp-config/tests/maxctl.rs",
    "crates/imp-config/tests/transfer.rs",
    "crates/imp-legacy/tests/users.rs",
    "crates/imp-import/tests/e2e.rs",
    "crates/imp-paths/src/lib.rs",
)


def findings_for(path: str, text: str) -> list[str]:
    if path == CHECKER_PATH or path.startswith(REFERENCE_ONLY_PREFIXES):
        return []

    findings = []
    for line_number, line in enumerate(text.splitlines(), start=1):
        for pattern in (
            OLD_PRODUCT_IDENTIFIERS,
            OLD_PRODUCT_BRANDING,
            OLD_PRODUCT_VERSION,
            OLD_CRATE_NAMES,
            OLD_EXECUTABLES,
            OLD_ENVIRONMENT_VARIABLES,
        ):
            for match in pattern.finditer(line):
                if (
                    pattern is OLD_EXECUTABLES
                    and match[0].lower() == "maxctl"
                    and re.search(r"\bmax\.ctl\b", line, re.IGNORECASE)
                    and any(
                        link.start(1) <= match.start() and match.end() <= link.end(1)
                        for link in re.finditer(r"\]\([^)]*#([^)]+)\)", line)
                    )
                ):
                    continue
                if (
                    pattern is OLD_EXECUTABLES
                    and match[0].lower() == "maxctl"
                    and any(
                        link.start(1) <= match.start() and match.end() <= link.end(1)
                        for link in CONFIG_TEST_LINK.finditer(line)
                    )
                ):
                    continue
                if pattern in (OLD_PRODUCT_IDENTIFIERS, OLD_PRODUCT_VERSION) and any(
                    path == allowed_path and phrase in line
                    for allowed_path, phrase in HISTORICAL_PRODUCT_MENTIONS
                ):
                    continue
                findings.append(f"{path}:{line_number}: unapproved identifier {match[0]!r}")
        for match in re.finditer(r"\bmaxfb\b", line, re.IGNORECASE):
            findings.append(f"{path}:{line_number}: unapproved legacy utility name {match[0]!r}")
        if path not in LEGACY_COMMANDS["maxtoss"]:
            for match in re.finditer(r"\bmaxtoss\b", line, re.IGNORECASE):
                findings.append(f"{path}:{line_number}: undocumented Maximus keyword {match[0]!r}")
        for match in LEGACY_UTILITY_INVOCATIONS.finditer(line):
            findings.append(f"{path}:{line_number}: unapproved legacy utility invocation {match[0]!r}")
    return findings


def tracked_files() -> list[str]:
    result = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard", "-z"],
        cwd=ROOT,
        check=True,
        capture_output=True,
    )
    return [
        path.decode("utf-8")
        for path in result.stdout.split(b"\0")
        if path and not path.decode("utf-8").startswith(REFERENCE_ONLY_PREFIXES)
    ]


def main() -> int:
    compatibility = (ROOT / "docs/compatibility.md").read_text(encoding="utf-8")
    missing = [entry for entry in REQUIRED_COMPATIBILITY_ENTRIES if entry not in compatibility]
    findings = [f"docs/compatibility.md: missing retained-identifier entry {entry!r}" for entry in missing]
    missing_tests = [
        test for test in REQUIRED_COMPATIBILITY_TESTS if test not in compatibility
    ]
    findings.extend(
        f"docs/compatibility.md: missing compatibility regression test {test!r}"
        for test in missing_tests
    )
    for path, required_terms in REQUIRED_DOCUMENT_IDENTITY.items():
        document = (ROOT / path).read_text(encoding="utf-8")
        findings.extend(
            f"{path}: missing product identity term {term!r}"
            for term in required_terms
            if term not in document
        )

    for relative_path in tracked_files():
        try:
            text = (ROOT / relative_path).read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        findings.extend(findings_for(relative_path, text))

    if findings:
        print("\n".join(findings), file=sys.stderr)
        return 1
    print("Imperator product identity check passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

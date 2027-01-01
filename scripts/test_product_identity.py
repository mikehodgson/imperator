import json
from pathlib import Path
import re
import subprocess
import unittest

from check_product_identity import (
    REQUIRED_COMPATIBILITY_ENTRIES,
    REQUIRED_COMPATIBILITY_TESTS,
    findings_for,
)


class ProductIdentityTests(unittest.TestCase):
    def test_cargo_packages_and_library_targets_use_imperator_namespace(self):
        root = Path(__file__).resolve().parent.parent
        for manifest in (root / "Cargo.toml", root / "fuzz" / "Cargo.toml"):
            metadata = json.loads(
                subprocess.run(
                    [
                        "cargo", "metadata", "--no-deps", "--format-version", "1",
                        "--locked", "--manifest-path", str(manifest),
                    ],
                    cwd=root,
                    check=True,
                    capture_output=True,
                    text=True,
                ).stdout
            )
            self.assertTrue(metadata["packages"])
            for package in metadata["packages"]:
                with self.subTest(manifest=manifest, package=package["name"]):
                    self.assertTrue(package["name"].startswith("imp"))
                    if package["description"]:
                        self.assertNotRegex(package["description"], r"\bv[34]\b")
                    for target in package["targets"]:
                        if "lib" in target["kind"]:
                            self.assertEqual(
                                target["name"], package["name"].replace("-", "_")
                            )
                    for dependency in package["dependencies"]:
                        if dependency.get("path"):
                            self.assertTrue(dependency["name"].startswith("imp"))
                            if dependency["rename"]:
                                self.assertTrue(dependency["rename"].startswith("imp"))

    def test_project_overview_uses_product_names(self):
        root = Path(__file__).resolve().parent.parent
        readme = (root / "README.md").read_text(encoding="utf-8")
        self.assertNotRegex(readme, r"\bv[34]\b(?![-/])")

    def test_migration_guide_describes_rebranding_and_existing_data(self):
        root = Path(__file__).resolve().parent.parent
        guide = (root / "docs/migration-guide.md").read_text(encoding="utf-8")
        self.assertIn("product and its tools use the Imperator name", guide)
        self.assertIn("Maximus files or directories", guide)
        self.assertIn("importer only **reads** Maximus files", guide)
        configuration = (root / "docs/configuration.md").read_text(encoding="utf-8")
        self.assertIn("## Imperator additions to `max.ctl`", configuration)
        self.assertIn("configuration.md#imperator-additions-to-" + "max" + "ctl", guide)

    def test_old_v4_namespaces_and_product_names_are_rejected(self):
        names = (
            "max" + "-core",
            "max" + "_store",
            "max" + "ctl",
            "max" + "d",
            "max" + "con",
            "max" + "-tools",
            "Maximus" + " v4",
            "Maximus" + "4",
            "Welcome to " + "Maximus",
            "product " + "Maximus",
            "Imperator " + "v4",
            "the " + "v3" + " product",
            "v4 " + "application",
            "Welcome to " + "v3",
        )
        for name in names:
            with self.subTest(name=name):
                self.assertTrue(findings_for("README.md", name))

    def test_product_shorthand_in_prose_and_comments_is_rejected(self):
        examples = (
            ("docs/requirements.md", "Every " + "v3" + " menu command is supported."),
            ("docs/requirements.md", "using v4" + "'s own default configuration"),
            ("docs/decisions/0003.md", "The importer reads v3" + " data."),
            ("docs/requirements.md", "An existing v3 " + "system is upgraded."),
            ("docs/requirements.md", "All v4" + "-only settings are new."),
            ("docs/requirements.md", "All v3 " + ".CTL files are parsed."),
            ("docs/decisions/0014.md", "Maximus " + "v3" + "'s caller loop."),
            ("docs/decisions/0013.md", "The v3 " + "utility compiled the index."),
            ("docs/decisions/0013.md", "v4" + " stores its catalogue in SQLite."),
            ("docs/decisions/0013.md", "No v3-" + "format indexes are written."),
            (
                "crates/imp-core/src/lib.rs",
                "// v4 " + "code supports a v3" + " round-trip.",
            ),
        )
        for path, text in examples:
            with self.subTest(path=path, text=text):
                self.assertTrue(findings_for(path, text))

    def test_literal_paths_compatibility_names_and_other_versions_are_allowed(self):
        examples = (
            "../v3",
            "docs/v3-reference/ and tests/fixtures/v3/",
            "v3_control, V4Settings, settings.v4, --v3, and IMP_V3_MEX_SOURCE",
            "v4_colour_depth() and the v4color keyword",
            "SSH protocol v3 and Telnet v4",
            "RIPscrip 3.0",
            "GPL v3 source",
        )
        for text in examples:
            with self.subTest(text=text):
                self.assertEqual(findings_for("README.md", text), [])

    def test_compatibility_inventory_links_contract_regression_tests(self):
        root = Path(__file__).resolve().parent.parent
        compatibility = (root / "docs/compatibility.md").read_text(encoding="utf-8")

        for entry in REQUIRED_COMPATIBILITY_ENTRIES:
            with self.subTest(entry=entry):
                self.assertIn(entry, compatibility)
        for test in REQUIRED_COMPATIBILITY_TESTS:
            with self.subTest(test=test):
                self.assertIn(test, compatibility)

    def test_compatibility_and_reference_documents_agree_on_product_identity(self):
        root = Path(__file__).resolve().parent.parent
        for path in ("docs/compatibility.md", "docs/v3-reference/README.md"):
            document = (root / path).read_text(encoding="utf-8")
            with self.subTest(path=path):
                self.assertIn("Imperator", document)
                self.assertIn("Maximus 3.02", document)

    def test_legacy_config_filenames_and_historical_references_are_not_rejected(self):
        self.assertEqual(findings_for("docs/configuration.md", "max.ctl Maximus 3.02"), [])
        self.assertEqual(
            findings_for("docs/compatibility.md", "Maximus " + "v3 import provenance"),
            [],
        )

    def test_legacy_executable_in_valid_config_link_fragment_is_not_rejected(self):
        line = (
            "`max.ctl` (see [Configuration](configuration.md#v4-additions-to-"
            + "max"
            + "ctl))."
        )
        self.assertEqual(findings_for("docs/network.md", line), [])
        self.assertTrue(findings_for("docs/network.md", f"Run {'max' + 'ctl'}; {line}"))

    def test_link_to_the_config_parser_test_is_not_rejected(self):
        name = "max" + "ctl"
        link = f"[config](../crates/imp-config/tests/{name}.rs)"
        self.assertEqual(findings_for("docs/compatibility.md", link), [])
        self.assertTrue(findings_for("docs/compatibility.md", f"Run {name}; {link}"))

    def test_identity_requirement_may_name_the_old_product_it_replaces(self):
        phrase = "Replace Maximus/" + "Maximus" + "4 when they name this project"
        self.assertEqual(findings_for("docs/requirements.md", phrase), [])
        self.assertTrue(findings_for("README.md", phrase))

    def test_legacy_utility_names_are_rejected_but_maximus_config_keyword_is_retained(self):
        self.assertTrue(findings_for("README.md", "max" + "fb"))
        self.assertTrue(findings_for("README.md", "imp-tools max" + "fb"))
        self.assertTrue(findings_for("README.md", "imp-tools max" + "toss"))
        self.assertTrue(findings_for("docs/configuration.md", "imp-tools max" + "toss in"))
        parser_test = "crates/imp-config/tests/" + "max" + "ctl.rs"
        self.assertEqual(
            findings_for(
                parser_test,
                "Event Action 20 inbound exclusive " + "max" + "toss in",
            ),
            [],
        )

    def test_v3_reference_material_is_exempt(self):
        self.assertEqual(
            findings_for(
                "docs/v3-reference/config-syntax.md",
                "max" + "ctl Maximus" + " v4",
            ),
            [],
        )
        self.assertEqual(
            findings_for(
                "tests/fixtures/v3/system/max.ctl",
                "Welcome to " + "Maximus",
            ),
            [],
        )

    def test_reference_prose_uses_product_names(self):
        root = Path(__file__).resolve().parent.parent
        shorthand = re.compile(r"\bv[34]\b", re.IGNORECASE)
        findings = []
        for path in sorted((root / "docs/v3-reference").glob("*.md")):
            for line_number, line in enumerate(
                path.read_text(encoding="utf-8").splitlines(), start=1
            ):
                for match in shorthand.finditer(line):
                    before = line[: match.start()]
                    after = line[match.end() :]
                    if match[0].lower() == "v3" and (
                        before.endswith("/")
                        or after.startswith("/")
                        or (before.endswith("docs/") and after.startswith("-reference"))
                        or (
                            after.startswith("-lab")
                            and (before.endswith("imp-") or before.endswith("scripts/"))
                        )
                    ):
                        continue
                    findings.append(f"{path.relative_to(root)}:{line_number}: {line}")

        self.assertEqual(findings, [])

    def test_source_comments_and_project_templates_use_product_names(self):
        root = Path(__file__).resolve().parent.parent
        paths = subprocess.run(
            ["git", "ls-files", "-z", "crates", "fuzz"],
            cwd=root, check=True, capture_output=True,
        ).stdout.decode("utf-8").split("\0")
        shorthand = re.compile(
            r"(?<![/\w#])v[34]\b(?!/|-reference\b|-lab\b|\.\d)", re.IGNORECASE
        )
        findings = []
        for name in paths:
            path = root / name
            if path.suffix not in {".rs", ".sql", ".mh"}:
                continue
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if (
                    line.lstrip().startswith(("//", "--", "reason = "))
                    and shorthand.search(line)
                ):
                    findings.append(f"{name}:{number}: {line}")

        for name in (
            ".gitattributes", "deny.toml", ".github/ISSUE_TEMPLATE/bug.md",
            ".github/ISSUE_TEMPLATE/story.md", ".github/pull_request_template.md",
        ):
            for number, line in enumerate((root / name).read_text(encoding="utf-8").splitlines(), 1):
                if shorthand.search(line):
                    findings.append(f"{name}:{number}: {line}")

        self.assertEqual(findings, [])


if __name__ == "__main__":
    unittest.main()

import json
from pathlib import Path
import subprocess
import unittest

from check_product_identity import findings_for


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

    def test_old_v4_namespaces_and_product_names_are_rejected(self):
        names = (
            "max" + "-core",
            "max" + "_store",
            "max" + "ctl",
            "Maximus" + " v4",
        )
        for name in names:
            with self.subTest(name=name):
                self.assertTrue(findings_for("README.md", name))

    def test_legacy_config_filenames_and_historical_references_are_not_rejected(self):
        self.assertEqual(findings_for("docs/configuration.md", "max.ctl Maximus 3.02"), [])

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

    def test_legacy_utility_names_are_confined_to_documented_locations(self):
        utilities = "max" + "fb and max" + "toss"
        self.assertEqual(findings_for("docs/compatibility.md", utilities), [])
        self.assertTrue(findings_for("README.md", "max" + "fb"))

    def test_legacy_utility_variants_are_allowed_only_in_their_own_modules(self):
        names = ("Max" + "fb", "Max" + "toss")
        paths = (
            "crates/imp-tools/src/" + "max" + "fb.rs",
            "crates/imp-tools/src/" + "max" + "toss.rs",
        )
        for index, path in enumerate(paths):
            with self.subTest(path=path):
                self.assertEqual(findings_for(path, names[index]), [])
                self.assertTrue(findings_for(path, names[1 - index]))

    def test_v3_reference_material_is_exempt(self):
        self.assertEqual(
            findings_for(
                "docs/v3-reference/config-syntax.md",
                "max" + "ctl Maximus" + " v4",
            ),
            [],
        )


if __name__ == "__main__":
    unittest.main()

"""Tests for Imperator package and release artifact identities."""

from pathlib import Path
import unittest
import xml.etree.ElementTree as ET


ROOT = Path(__file__).resolve().parent.parent


class ReleaseIdentityTest(unittest.TestCase):
    def test_release_archives_checksums_and_display_names_are_imperator_branded(self):
        release = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        local = (ROOT / "scripts/CreateLocalRelease.ps1").read_text(encoding="utf-8")

        self.assertIn('dist/imperator-$TARGET.$ARCHIVE', release)
        self.assertIn('"imperator-$TARGET.sha256"', release)
        self.assertIn("name: imperator-${{ matrix.target }}", release)
        self.assertIn('--title "Imperator $GITHUB_REF_NAME"', release)
        self.assertIn(
            "target/dist/imperator-x86_64-pc-windows-msvc.zip", ci
        )
        self.assertIn(
            "target/dist/imperator-x86_64-unknown-linux-gnu.tar.gz", ci
        )
        self.assertIn(
            r".\target\dist\imperator-x86_64-pc-windows-msvc.zip", local
        )
        self.assertIn("Join-Path $PSScriptRoot '..'", local)
        self.assertNotIn("maximus\\v4", local.lower())

    def test_native_installers_use_imperator_identity_and_fresh_paths(self):
        namespace = {"wix": "http://wixtoolset.org/schemas/v4/wxs"}
        wix = ET.parse(ROOT / "packaging/windows/imperator.wxs").getroot()
        package = wix.find("wix:Package", namespace)
        self.assertIsNotNone(package)
        self.assertEqual(package.attrib["Name"], "Imperator BBS")
        self.assertEqual(package.attrib["Manufacturer"], "Imperator")
        install_dir = package.find(".//wix:Directory[@Id='InstallDir']", namespace)
        self.assertIsNotNone(install_dir)
        self.assertEqual(install_dir.attrib["Name"], "Imperator")
        service = package.find(".//wix:ServiceInstall", namespace)
        self.assertIsNotNone(service)
        self.assertEqual(service.attrib["Name"], "Imperator")
        self.assertEqual(service.attrib["DisplayName"], "Imperator BBS")

        native = (ROOT / "scripts/package_native.py").read_text(encoding="utf-8")
        post_install = (ROOT / "packaging/linux/post-install").read_text(encoding="ascii")
        service_unit = (ROOT / "packaging/systemd/imperator.service").read_text(
            encoding="ascii"
        )
        self.assertIn("Package: imperator", native)
        self.assertIn("Name: imperator", native)
        self.assertIn("imperator_{version}_amd64.deb", native)
        self.assertIn("imperator-{version}-1.x86_64.rpm", native)
        self.assertIn("board=/var/lib/imperator", post_install)
        self.assertIn("User=imperator", service_unit)
        self.assertIn("WorkingDirectory=/var/lib/imperator", service_unit)

    def test_configuration_editor_is_in_all_package_payloads(self):
        from package_release import PROGRAMS

        self.assertIn("impcfg", PROGRAMS)
        namespace = {"wix": "http://wixtoolset.org/schemas/v4/wxs"}
        package = ET.parse(ROOT / "packaging/windows/imperator.wxs").getroot()
        component = package.find(".//wix:Component[@Id='Configuration']", namespace)
        self.assertIsNotNone(component)
        self.assertEqual(
            component.find("wix:File", namespace).attrib["Source"],
            r"$(var.BinDir)\impcfg.exe",
        )
        self.assertIsNotNone(
            package.find(".//wix:Feature/wix:ComponentRef[@Id='Configuration']", namespace)
        )

    def test_native_installer_upgrade_guard_preserves_existing_maximus_board(self):
        windows = (ROOT / "packaging/windows/imperator.wxs").read_text(
            encoding="utf-8"
        )
        linux = (ROOT / "packaging/linux/pre-install").read_text(encoding="ascii")
        smoke = (ROOT / "scripts/test_native_package.py").read_text(encoding="utf-8")

        self.assertIn('Name="max.ctl"', windows)
        self.assertIn('Name="max.prm"', windows)
        self.assertIn("existing Maximus board", windows)
        self.assertIn("find \"$board\" -maxdepth 1", linux)
        self.assertIn("existing maximus board", linux.lower())
        self.assertIn("legacy.read_bytes() == original", smoke)
        self.assertIn("not (BOARD / \"Imperator.db\").exists()", smoke)


if __name__ == "__main__":
    unittest.main()

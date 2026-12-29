"""Tests for native package smoke-test configuration."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from test_native_package import configure_login_smoke_test


class NativePackageConfigTest(unittest.TestCase):
    def test_sets_ban_threshold_in_system_section(self):
        with TemporaryDirectory() as directory:
            board = Path(directory)
            config = board / "max.ctl"
            config.write_bytes(b"; original\nSystem Section\n Nodes 4\nEnd System Section\n")
            configure_login_smoke_test(board)
            self.assertEqual(
                config.read_bytes(),
                b"; original\nSystem Section\n    Ban Attempts 10\n Nodes 4\nEnd System Section\n",
            )

    def test_refuses_missing_or_ambiguous_system_section(self):
        with TemporaryDirectory() as directory:
            board = Path(directory)
            config = board / "max.ctl"
            for content in [b"Other Section\n", b"System Section\nSystem Section\n"]:
                config.write_bytes(content)
                with self.assertRaises(RuntimeError):
                    configure_login_smoke_test(board)
                self.assertEqual(config.read_bytes(), content)

    def test_preserves_windows_line_endings(self):
        with TemporaryDirectory() as directory:
            board = Path(directory)
            config = board / "max.ctl"
            config.write_bytes(b"System Section\r\nEnd System Section\r\n")
            configure_login_smoke_test(board)
            self.assertEqual(
                config.read_bytes(),
                b"System Section\r\n    Ban Attempts 10\r\nEnd System Section\r\n",
            )

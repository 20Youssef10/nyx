"""Phase 0 SDK tests: binary discovery contract (api-spec §6).

Run: PYTHONPATH=sdks/nyx-python/src python3 -m unittest discover -s sdks/nyx-python/tests
"""

from __future__ import annotations

import unittest
from unittest import mock

from nyx import Nyx, NyxNotConfiguredError, find_binary


class FindBinaryTests(unittest.TestCase):
    def test_env_override_wins(self) -> None:
        self.assertEqual(find_binary({"NYX_BINARY": "/opt/nyx"}), "/opt/nyx")

    def test_path_fallback(self) -> None:
        with mock.patch("shutil.which", return_value="/usr/bin/nyx"):
            self.assertEqual(find_binary({}), "/usr/bin/nyx")

    def test_missing_binary_is_none(self) -> None:
        with mock.patch("shutil.which", return_value=None):
            self.assertIsNone(find_binary({}))


class ClientStubTests(unittest.TestCase):
    def test_scrape_without_binary_fails_loudly(self) -> None:
        with mock.patch("shutil.which", return_value=None):
            client = Nyx()
            with self.assertRaises(NyxNotConfiguredError):
                client.scrape("https://example.com")

    def test_remote_mode_constructs_without_binary(self) -> None:
        # Remote mode talks REST (Batch 6); construction must not
        # require a local binary. Request-level behaviour is covered
        # in test_client.py with httpx.MockTransport.
        client = Nyx(url="http://127.0.0.1:7410")
        self.assertEqual(client.url, "http://127.0.0.1:7410")


if __name__ == "__main__":
    unittest.main()

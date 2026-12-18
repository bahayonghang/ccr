"""Contract tests for the isolated loopback check-in fixture."""
import http.client
import importlib.util
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("checkin_fixture", ROOT / "scripts/checkin_fixture.py")
checkin_fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checkin_fixture)


class RunningFixture:
    def __init__(self):
        self.stdout = io.StringIO()
        self.server = checkin_fixture.FixtureServer(("127.0.0.1", 0), delay_ms=0, output=self.stdout)
        self.thread = threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *args):
        self.server.shutdown()
        self.thread.join(timeout=5)
        self.server.server_close()

    def request(self, method, path, user=None, cookie=None):
        headers = {}
        if user is not None:
            headers["new-api-user"] = user
        if cookie is not None:
            headers["Cookie"] = cookie
        conn = http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=5)
        try:
            conn.request(method, path, headers=headers)
            response = conn.getresponse()
            body = json.loads(response.read().decode("utf-8"))
            return response.status, body
        finally:
            conn.close()

    def journal(self):
        with self.server.lock:
            return [line for line in self.stdout.getvalue().splitlines() if line]


class CheckinFixtureContract(unittest.TestCase):
    def test_prepare_generates_isolated_fixture_config_and_marker(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            checkin_fixture.prepare(root, 43210)
            self.assertEqual((root / "config.toml").read_text(encoding="utf-8"), "")
            self.assertEqual((root / "profiles.toml").read_text(encoding="utf-8"), "")
            self.assertEqual(
                (root / ".ccr-gpui-checkin-fixture").read_bytes(),
                b"ccr-gpui-checkin-fixture-v1",
            )
            exported = json.loads((root / "accounts.json").read_text(encoding="utf-8"))
            providers = {item["id"]: item for item in exported["providers"]}
            self.assertEqual(set(providers), {"demo", "paused"})
            self.assertEqual(providers["demo"]["base_url"], "http://127.0.0.1:43210/demo")
            self.assertTrue(providers["demo"]["enabled"])
            self.assertEqual(providers["paused"]["base_url"], "http://127.0.0.1:43210/paused")
            self.assertFalse(providers["paused"]["enabled"])

            accounts = {item["api_user"]: item for item in exported["accounts"]}
            self.assertEqual(set(accounts), {"101", "102", "103", "104", "105"})
            self.assertFalse(accounts["104"]["enabled"])
            self.assertEqual(accounts["105"]["provider_id"], "paused")
            # Expired still starts with its initial rejected session so batch check-in fails out of the box.
            self.assertEqual(json.loads(accounts["103"]["cookies_json"]), {"session": "synthetic-103"})
            self.assertNotEqual(
                json.loads(accounts["103"]["cookies_json"])["session"],
                checkin_fixture.REPAIRED_EXPIRED_SESSION,
            )

    def test_initial_state_and_auth_boundaries(self):
        with RunningFixture() as fixture:
            status, body = fixture.request("GET", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertFalse(body["data"]["check_in_today"])

            status, body = fixture.request("GET", "/demo/api/user/self", "102", "session=synthetic-102")
            self.assertEqual(status, 200)
            self.assertTrue(body["data"]["check_in_today"])

            status, body = fixture.request("GET", "/demo/api/user/self", "103", "session=synthetic-103")
            self.assertEqual(status, 401)
            self.assertFalse(body["success"])

            status, _ = fixture.request("GET", "/unknown/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 404)

            status, _ = fixture.request("GET", "/demo/api/user/self", "999", "session=synthetic-999")
            self.assertEqual(status, 404)

            status, _ = fixture.request("POST", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 405)

            status, _ = fixture.request("GET", "/demo/api/user/checkin", "101", "session=synthetic-101")
            self.assertEqual(status, 405)

    def test_stateful_checkin_updates_self_and_blocks_duplicate_post(self):
        with RunningFixture() as fixture:
            status, body = fixture.request("GET", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertFalse(body["data"]["check_in_today"])

            status, body = fixture.request("POST", "/demo/api/user/checkin", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertTrue(body["success"])
            self.assertEqual(body["data"]["reward"], "1 USD")

            status, body = fixture.request("GET", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertTrue(body["data"]["check_in_today"])

            status, body = fixture.request("POST", "/demo/api/user/checkin", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertFalse(body["success"])
            self.assertEqual(body["message"], "Already checked in today")

            # Today (102) starts already checked in, so a direct POST returns already-checked-in.
            status, body = fixture.request("POST", "/demo/api/user/checkin", "102", "session=synthetic-102")
            self.assertEqual(status, 200)
            self.assertFalse(body["success"])
            self.assertEqual(body["message"], "Already checked in today")

            # Checked-in state is keyed by (provider prefix, user).
            status, body = fixture.request("GET", "/paused/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertFalse(body["data"]["check_in_today"])

            self.assertEqual(
                fixture.journal(),
                [
                    "1 GET Ready 200",
                    "2 POST Ready 200",
                    "3 GET Ready 200",
                    "4 POST Ready 200",
                    "5 POST Today 200",
                    "6 GET Ready 200",
                ],
            )

    def test_expired_account_recovers_only_with_controlled_repaired_cookie(self):
        repaired = f"session={checkin_fixture.REPAIRED_EXPIRED_SESSION}"
        with RunningFixture() as fixture:
            invalid_cookies = [
                None,
                "",
                "session=synthetic-103",
                "session=synthetic-101",
                "not-a-cookie",
                f"{repaired}; session=wrong",
                f"session=wrong; {repaired}",
                "other=1",
            ]
            for cookie in invalid_cookies:
                with self.subTest(cookie=cookie):
                    status, body = fixture.request("GET", "/demo/api/user/self", "103", cookie)
                    self.assertEqual(status, 401)
                    self.assertFalse(body["success"])
                    status, body = fixture.request("POST", "/demo/api/user/checkin", "103", cookie)
                    self.assertEqual(status, 401)
                    self.assertFalse(body["success"])

            status, body = fixture.request("GET", "/demo/api/user/self", "103", f"other=1; {repaired}")
            self.assertEqual(status, 200)
            self.assertEqual(body["data"]["id"], "103")
            self.assertFalse(body["data"]["check_in_today"])

            status, body = fixture.request("POST", "/demo/api/user/checkin", "103", repaired)
            self.assertEqual(status, 200)
            self.assertTrue(body["success"])
            self.assertEqual(body["data"]["reward"], "1 USD")

            status, body = fixture.request("GET", "/demo/api/user/self", "103", repaired)
            self.assertEqual(status, 200)
            self.assertTrue(body["data"]["check_in_today"])

            status, body = fixture.request("POST", "/demo/api/user/checkin", "103", repaired)
            self.assertEqual(status, 200)
            self.assertFalse(body["success"])
            self.assertEqual(body["message"], "Already checked in today")

            # Stale initial cookie remains rejected even after recovery.
            status, body = fixture.request("GET", "/demo/api/user/self", "103", "session=synthetic-103")
            self.assertEqual(status, 401)
            self.assertFalse(body["success"])

    def test_separate_server_instances_do_not_share_checked_in_state(self):
        with RunningFixture() as first, RunningFixture() as second:
            status, body = first.request("POST", "/demo/api/user/checkin", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertTrue(body["success"])

            status, body = first.request("GET", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertTrue(body["data"]["check_in_today"])

            status, body = second.request("GET", "/demo/api/user/self", "101", "session=synthetic-101")
            self.assertEqual(status, 200)
            self.assertFalse(body["data"]["check_in_today"])
            self.assertEqual(second.journal(), ["1 GET Ready 200"])

    def test_journal_is_flushed_before_http_response_returns(self):
        class DelayedOutput(io.StringIO):
            def write(self, text):
                time.sleep(0.05)
                return super().write(text)

        output = DelayedOutput()
        server = checkin_fixture.FixtureServer(("127.0.0.1", 0), delay_ms=0, output=output)
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True)
        thread.start()
        try:
            conn = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=5)
            try:
                conn.request(
                    "GET",
                    "/demo/api/user/self",
                    headers={"new-api-user": "101", "Cookie": "session=synthetic-101"},
                )
                response = conn.getresponse()
                response.read()
                with server.lock:
                    journal = output.getvalue()
            finally:
                conn.close()
            self.assertIn("1 GET Ready 200", journal)
        finally:
            server.shutdown()
            thread.join(timeout=5)
            server.server_close()

    def test_split_cookie_headers_reject_duplicates_and_malformed_entries(self):
        repaired = f"session={checkin_fixture.REPAIRED_EXPIRED_SESSION}"

        def send_split(fixture, cookies):
            conn = http.client.HTTPConnection("127.0.0.1", fixture.server.server_port, timeout=5)
            try:
                conn.putrequest("GET", "/demo/api/user/self")
                conn.putheader("new-api-user", "103")
                for cookie in cookies:
                    conn.putheader("Cookie", cookie)
                conn.endheaders()
                response = conn.getresponse()
                body = json.loads(response.read().decode("utf-8"))
                return response.status, body
            finally:
                conn.close()

        with RunningFixture() as fixture:
            for cookies in (
                [repaired, "session=wrong"],
                [repaired, "not-a-cookie"],
                [repaired, ""],
            ):
                with self.subTest(cookies=cookies):
                    status, body = send_split(fixture, cookies)
                    self.assertEqual(status, 401)
                    self.assertFalse(body["success"])

            status, body = send_split(fixture, ["other=1", repaired])
            self.assertEqual(status, 200)
            self.assertFalse(body["data"]["check_in_today"])

    def test_cli_startup_preserves_stdout_header_and_prints_repair_hint_on_stderr(self):
        proc = subprocess.Popen(
            [sys.executable, "-B", str(ROOT / "scripts/checkin_fixture.py"), "--delay-ms", "0"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )
        root = None
        try:
            launch = proc.stdout.readline().strip()
            imported = proc.stdout.readline().strip()
            if imported.startswith("Import: "):
                root = Path(imported.removeprefix("Import: ")).parent
            self.assertIn("--fixture-checkin-loopback", launch)
            self.assertTrue(imported.startswith("Import: "))
            accounts_path = Path(imported.removeprefix("Import: "))
            self.assertTrue(accounts_path.is_file())
            exported = json.loads(accounts_path.read_text(encoding="utf-8"))
            base_url = exported["providers"][0]["base_url"]
            port = int(base_url.rsplit(":", 1)[1].split("/", 1)[0])
            # Send one request so we know startup printing completed before terminating.
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                conn.request("GET", "/demo/api/user/self", headers={"new-api-user": "101", "Cookie": "session=synthetic-101"})
                resp = conn.getresponse()
                resp.read()
                self.assertEqual(resp.status, 200)
            finally:
                conn.close()
            proc.terminate()
            _, stderr_output = proc.communicate(timeout=5)
            self.assertIn(checkin_fixture.REPAIRED_EXPIRED_SESSION, stderr_output)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            if proc.stdout is not None and not proc.stdout.closed:
                proc.stdout.close()
            if proc.stderr is not None and not proc.stderr.closed:
                proc.stderr.close()
            if root is not None and root.exists():
                shutil.rmtree(root)


if __name__ == "__main__":
    unittest.main()

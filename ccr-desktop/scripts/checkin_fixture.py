"""Create a fresh native check-in fixture and serve its synthetic providers."""
import argparse
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import sys
import tempfile
import threading
import time

OUTPUTS = Path(__file__).resolve().parents[2] / "outputs" / "desktop"
USERS = {"101": "Ready", "102": "Today", "103": "Expired", "104": "Disabled", "105": "Paused provider"}
REPAIRED_EXPIRED_SESSION = "synthetic-103-repaired"
INITIAL_CHECKED_IN = frozenset({("demo", "102")})
ROUTES = {
    f"/{prefix}/api/user/{end}": (prefix, end)
    for prefix in ("demo", "paused")
    for end in ("self", "checkin")
}


def expected_session(user):
    """Return the accepted synthetic session value for a fixture user."""
    if user == "103":
        return REPAIRED_EXPIRED_SESSION
    return f"synthetic-{user}"


def parse_cookies(header):
    """Parse a Cookie header into unique key/value pairs, or None if malformed."""
    if not header:
        return None
    cookies = {}
    for segment in header.split(";"):
        item = segment.strip()
        if not item or "=" not in item:
            return None
        key, value = item.split("=", 1)
        key = key.strip()
        value = value.strip()
        if not key or key in cookies:
            return None
        cookies[key] = value
    return cookies


def parse_cookie_headers(headers):
    """Parse all Cookie headers together, rejecting empty, malformed, or duplicate entries."""
    if not headers:
        return None
    cookies = {}
    for header in headers:
        parsed = parse_cookies(header)
        if not parsed:
            return None
        for key, value in parsed.items():
            if key in cookies:
                return None
            cookies[key] = value
    return cookies


def prepare(root, port):
    now = datetime.now(timezone.utc).isoformat()
    base = f"http://127.0.0.1:{port}"
    providers = [
        {"id": key, "name": name, "base_url": base + "/" + key, "enabled": enabled, "created_at": now}
        for key, name, enabled in [("demo", "Check-in demo", True), ("paused", "Paused demo", False)]
    ]
    accounts = [
        {"id": "fixture-" + user, "name": name, "provider_id": "paused" if user == "105" else "demo",
         "enabled": user != "104", "api_user": user, "cookies_json_encrypted": False,
         "cookies_json": json.dumps({"session": "synthetic-" + user}), "created_at": now}
        for user, name in USERS.items()
    ]
    config = {"version": "1.0", "exported_at": now, "providers": providers, "accounts": accounts}
    (root / "config.toml").write_text("", encoding="utf-8")
    (root / "profiles.toml").write_text("", encoding="utf-8")
    (root / ".ccr-gpui-checkin-fixture").write_bytes(b"ccr-gpui-checkin-fixture-v1")
    (root / "accounts.json").write_text(json.dumps(config, indent=2), encoding="utf-8")


class FixtureServer(HTTPServer):
    """Loopback HTTP server holding per-instance synthetic check-in state."""

    def __init__(self, server_address=("127.0.0.1", 0), delay_ms=0, output=None):
        super().__init__(server_address, Handler)
        self.delay = delay_ms / 1000
        self.count = 0
        self.checked_in = set(INITIAL_CHECKED_IN)
        self.output = output
        self.lock = threading.Lock()

    def is_checked_in(self, state_key):
        with self.lock:
            return state_key in self.checked_in

    def try_checkin(self, state_key):
        with self.lock:
            if state_key in self.checked_in:
                return False
            self.checked_in.add(state_key)
            return True

    def record_journal(self, method, name, status):
        with self.lock:
            self.count += 1
            print(
                f"{self.count} {method} {name or 'unknown'} {status}",
                file=sys.stdout if self.output is None else self.output,
                flush=True,
            )


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def respond(self):
        user = self.headers.get("new-api-user")
        name = USERS.get(user)
        route = ROUTES.get(self.path)
        if route is None or not name:
            status, body = 404, {"message": "Unknown fixture request"}
        else:
            prefix, endpoint = route
            cookies = parse_cookie_headers(self.headers.get_all("Cookie"))
            state_key = (prefix, user)
            if not cookies or cookies.get("session") != expected_session(user):
                status, body = 401, {"success": False, "message": "Unauthorized"}
            elif self.command == "POST" and endpoint == "checkin":
                if not self.server.try_checkin(state_key):
                    status, body = 200, {"success": False, "message": "Already checked in today"}
                else:
                    status, body = 200, {"success": True, "message": "Fixture check-in saved", "data": {"reward": "1 USD"}}
            elif self.command == "GET" and endpoint == "self":
                status, body = 200, {
                    "success": True,
                    "data": {
                        "id": user,
                        "check_in_today": self.server.is_checked_in(state_key),
                        "quota": 500000,
                        "used_quota": 100000,
                    },
                }
            else:
                status, body = 405, {"message": "Unexpected method"}
        time.sleep(self.server.delay)
        payload = json.dumps(body).encode()
        self.server.record_journal(self.command, name, status)
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    do_GET = respond
    do_POST = respond


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--delay-ms", type=int, default=250, choices=range(0, 3001), metavar="0..3000")
    args = parser.parse_args()
    OUTPUTS.mkdir(parents=True, exist_ok=True)
    if OUTPUTS.resolve() != OUTPUTS:
        raise ValueError("outputs/desktop must be inside this checkout")
    with FixtureServer(("127.0.0.1", 0), delay_ms=args.delay_ms) as server:
        root = Path(tempfile.mkdtemp(prefix="checkin-", dir=OUTPUTS))
        prepare(root, server.server_port)
        print(f'just gpui-dev --fixture-checkin-loopback --fixture-profiles "{root / "profiles.toml"}" --fixture-registry "{root / "config.toml"}"', flush=True)
        print(f'Import: {root / "accounts.json"}', flush=True)
        print(f"Repair Expired (103) session: {REPAIRED_EXPIRED_SESSION}", file=sys.stderr, flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()

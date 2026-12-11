"""Security regression tests for the legacy Web optimizer."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from legacy.web import server

ROOT = Path(__file__).resolve().parents[2]
HTML = ROOT / "legacy" / "web" / "index.html"
LOOPBACK_HOST = "127.0.0.1:18765"


async def asgi_request(
    app,
    *,
    method: str = "GET",
    path: str = "/",
    headers: dict[str, str] | None = None,
    body: bytes = b"",
) -> tuple[int, dict[str, str], bytes]:
    """Call an ASGI app directly without adding a test-client dependency."""
    request_headers = {key.lower(): value for key, value in (headers or {}).items()}
    request_headers.setdefault("host", LOOPBACK_HOST)
    route_path, _, query = path.partition("?")
    if body:
        request_headers.setdefault("content-length", str(len(body)))
    scope = {
        "type": "http",
        "asgi": {"version": "3.0", "spec_version": "2.3"},
        "http_version": "1.1",
        "method": method,
        "scheme": "http",
        "path": route_path,
        "raw_path": route_path.encode("utf-8"),
        "query_string": query.encode("utf-8"),
        "root_path": "",
        "headers": [(key.encode("latin-1"), value.encode("latin-1")) for key, value in request_headers.items()],
        "client": ("127.0.0.1", 54321),
        "server": ("127.0.0.1", 18765),
    }
    messages: list[dict] = []

    async def receive() -> dict:
        return {"type": "http.request", "body": body, "more_body": False}

    async def send(message: dict) -> None:
        messages.append(message)

    await app(scope, receive, send)
    status = next(message["status"] for message in messages if message["type"] == "http.response.start")
    response_headers = {
        key.decode("latin-1").lower(): value.decode("latin-1")
        for key, value in next(message["headers"] for message in messages if message["type"] == "http.response.start")
    }
    response_body = b"".join(
        message.get("body", b"") for message in messages if message["type"] == "http.response.body"
    )
    return status, response_headers, response_body


NODE_HARNESS = r"""
const fs = require('node:fs');
const vm = require('node:vm');
const script = fs.readFileSync(0, 'utf8');
const elements = new Map();
const fetchCalls = [];
function makeElement(id = '') {
  const el = {
    id, innerHTML: '', textContent: '', value: '', style: {}, dataset: {}, children: [], className: '',
    appendChild(child) { this.children.push(child); },
    setAttribute() {},
    querySelector(selector) {
      const key = `${this.id || 'element'}:${selector}`;
      if (!elements.has(key)) {
        const child = makeElement(key);
        child.value = selector === '.m-prio' ? '1' : '0';
      }
      return elements.get(key);
    },
  };
  elements.set(id, el);
  return el;
}
const tokenElement = makeElement('sw-token');
tokenElement.content = 'test-launch-token';
const context = {
  console, setTimeout, clearTimeout, Headers, URL, process,
  document: {
    documentElement: { lang: '' },
    getElementById(id) {
      if (!elements.has(id)) makeElement(id);
      return elements.get(id);
    },
    querySelector(selector) {
      return selector === 'meta[name="sw-token"]' ? tokenElement : null;
    },
    querySelectorAll() { return []; },
    createElement(tag) { return makeElement(`${tag}-${elements.size}`); },
  },
  fetch: async (url, opts) => {
    fetchCalls.push({ url, opts });
    return { ok: true, json: async () => ({ ok: true }) };
  },
  __elements: elements,
  __fetchCalls: fetchCalls,
};
vm.createContext(context);
vm.runInContext(script, context, { filename: 'web-index.js' });
"""


def run_web_script(test_script: str) -> None:
    if shutil.which("node") is None:
        raise unittest.SkipTest("Node.js is required for Web JavaScript behavior tests")
    html = HTML.read_text(encoding="utf-8")
    match = re.search(r"<script>(.*?)</script>", html, re.DOTALL)
    assert match is not None
    source = match.group(1).split("(async function init()", 1)[0]
    result = subprocess.run(
        ["node", "-e", NODE_HARNESS.replace("\n", " ")],
        input=source + "\n" + test_script,
        text=True,
        encoding="utf-8",
        capture_output=True,
        timeout=20,
        check=False,
    )
    if result.returncode:
        raise AssertionError(f"Web JavaScript behavior test failed:\n{result.stdout}\n{result.stderr}")


class WebIndexSecurityTests(unittest.IsolatedAsyncioTestCase):
    def test_launch_token_is_random_per_process(self) -> None:
        code = "from legacy.web.server import _LAUNCH_TOKEN; print(_LAUNCH_TOKEN)"
        tokens = [
            subprocess.check_output(
                [sys.executable, "-c", code], cwd=ROOT, text=True, encoding="utf-8"
            ).strip()
            for _ in range(2)
        ]
        self.assertNotEqual(tokens[0], tokens[1])
        for token in tokens:
            self.assertGreaterEqual(len(token), 32)

    async def test_index_injects_a_launch_token_meta_tag(self) -> None:
        status, _headers, body = await asgi_request(server.app)
        self.assertEqual(status, 200)
        html = body.decode("utf-8")
        match = re.search(r'<meta\s+name="sw-token"\s+content="([A-Za-z0-9_-]+)"\s*/?>', html)
        self.assertIsNotNone(match, "served HTML must contain the per-launch API token")
        assert match is not None
        self.assertGreaterEqual(len(match.group(1)), 32)
        self.assertNotIn("{{SW_TOKEN}}", html)


class WebApiSecurityTests(unittest.IsolatedAsyncioTestCase):
    async def _launch_token(self) -> str:
        status, _headers, body = await asgi_request(server.app)
        self.assertEqual(status, 200)
        token_match = re.search(rb'<meta\s+name="sw-token"\s+content="([A-Za-z0-9_-]+)"', body)
        self.assertIsNotNone(token_match)
        assert token_match is not None
        return token_match.group(1).decode("ascii")

    async def test_host_header_must_be_loopback(self) -> None:
        token = await self._launch_token()
        for host in ("127.0.0.1:18765", "localhost:18765", "[::1]:18765"):
            for path in ("/", "/api/meta"):
                with self.subTest(host=host, path=path):
                    headers = {"Host": host}
                    if path.startswith("/api/"):
                        headers["X-SW-Token"] = token
                    status, _headers, _body = await asgi_request(server.app, path=path, headers=headers)
                    self.assertEqual(status, 200)

        for host in ("", "evil.example", "localhost.evil.example:18765", "127.0.0.1.evil.example", "[::2]:18765"):
            for path in ("/", "/api/meta"):
                with self.subTest(host=host, path=path):
                    headers = {"Host": host}
                    if path.startswith("/api/"):
                        headers["X-SW-Token"] = token
                    status, _headers, body = await asgi_request(server.app, path=path, headers=headers)
                    self.assertEqual(status, 403)
                    self.assertEqual(json.loads(body)["detail"], "不允许的 Host 请求头")

    async def test_origin_must_match_the_loopback_request_origin(self) -> None:
        token = await self._launch_token()
        allowed = (
            ("127.0.0.1:18765", None),
            ("127.0.0.1:18765", "http://127.0.0.1:18765"),
            ("localhost:18765", "http://localhost:18765"),
            ("[::1]:18765", "http://[::1]:18765"),
        )
        for host, origin in allowed:
            for path in ("/", "/api/meta"):
                with self.subTest(host=host, origin=origin, path=path):
                    headers = {"Host": host}
                    if origin is not None:
                        headers["Origin"] = origin
                    if path.startswith("/api/"):
                        headers["X-SW-Token"] = token
                    status, _headers, _body = await asgi_request(server.app, path=path, headers=headers)
                    self.assertEqual(status, 200)

        rejected = (
            "http://evil.example",
            "http://127.0.0.1:18765.evil.example",
            "http://127.0.0.1:9999",
            "https://127.0.0.1:18765",
            "http://127.0.0.1:18765/path",
            "http://user@127.0.0.1:18765",
            "null",
            "",
        )
        for origin in rejected:
            for path in ("/", "/api/meta"):
                with self.subTest(origin=origin, path=path):
                    headers = {"Host": "127.0.0.1:18765", "Origin": origin}
                    if path.startswith("/api/"):
                        headers["X-SW-Token"] = token
                    status, _headers, body = await asgi_request(server.app, path=path, headers=headers)
                    self.assertEqual(status, 403)
                    self.assertEqual(json.loads(body)["detail"], "不允许的 Origin 请求头")

    async def test_demo_account_and_optimizer_flow_remain_available(self) -> None:
        token = await self._launch_token()
        fresh_state = {"account": None, "locked_unit_ids": set(), "locked_rune_ids": set()}
        with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR")) as tmp_dir:
            with mock.patch.object(server, "DATA_DIR", Path(tmp_dir)), mock.patch.object(server, "_STATE", fresh_state):
                status, _headers, body = await asgi_request(
                    server.app,
                    method="POST",
                    path="/api/account/load-sample",
                    headers={"X-SW-Token": token},
                )
                self.assertEqual(status, 200)
                self.assertEqual(json.loads(body)["summary"]["monster_count"], 10)

                payload = json.dumps(
                    {
                        "unit_id": 10001,
                        "per_slot_limit": 6,
                        "top_n": 1,
                        "include_equipped": False,
                        "simulate_15": False,
                    }
                ).encode("utf-8")
                status, _headers, body = await asgi_request(
                    server.app,
                    method="POST",
                    path="/api/optimize/single",
                    headers={"X-SW-Token": token, "Content-Type": "application/json"},
                    body=payload,
                )
                self.assertEqual(status, 200, body.decode("utf-8"))
                self.assertIn("results", json.loads(body))

    async def test_api_requires_the_valid_launch_token(self) -> None:
        token = await self._launch_token()

        for headers in ({}, {"X-SW-Token": "wrong-token"}, {"X-SW-Token": "é"}):
            with self.subTest(headers=headers):
                status, _headers, body = await asgi_request(server.app, path="/api/meta", headers=headers)
                self.assertEqual(status, 403)
                self.assertEqual(json.loads(body)["detail"], "无效或缺少 Web 启动令牌")

        status, _headers, body = await asgi_request(
            server.app, path="/api/meta", headers={"X-SW-Token": token}
        )
        self.assertEqual(status, 200)
        self.assertIn("rune_sets", json.loads(body))


class WebClientSecurityTests(unittest.TestCase):
    def test_esc_encodes_html_sensitive_characters(self) -> None:
        run_web_script(
            r"""
            const actual = esc(`&<>"'`);
            const expected = '&amp;&lt;&gt;&quot;&#39;';
            if (actual !== expected) {
              throw new Error(`esc() returned ${JSON.stringify(actual)}`);
            }
            """
        )

    def test_multi_monster_and_optimizer_templates_escape_server_strings(self) -> None:
        run_web_script(
            r"""
            (async () => {
              const payload = `<img src=x onerror="globalThis.pwned=1">&'`;
              ACCOUNT = { monsters: [{ unit_id: 7, name: payload, element: payload }] };
              addMultiRow(7);
              const rendered = [];
              rendered.push(__elements.get('multiRows').children[0].innerHTML);

              api = async () => ({
                evaluated: 1, valid_count: 1, elapsed_ms: 1,
                results: [{
                  stats: { active_set_names: [payload], hp: 1, atk: 2, def: 3, spd: 4, cr: 5, cd: 6, acc: 7, res: 8, dmg: 9, ehp: 10 },
                  diff: {}, rune_ids: [1], runes: [],
                }],
              });
              await runSingleOptimize();
              rendered.push(__elements.get('singleResultsBox').innerHTML);

              api = async () => { throw new Error(payload); };
              await runSingleOptimize();
              rendered.push(__elements.get('singleResultsBox').innerHTML);

              api = async () => ({
                total_score: 1, elapsed_ms: 1,
                assignments: [{
                  monster: { name: payload },
                  build: { stats: { active_set_names: [payload], hp: 1, atk: 2, def: 3, spd: 4, cr: 5, cd: 6, dmg: 7 }, runes: [] },
                }],
              });
              await runMultiOptimize();
              rendered.push(__elements.get('multiResultsBox').innerHTML);

              api = async () => { throw new Error(payload); };
              await runMultiOptimize();
              rendered.push(__elements.get('multiResultsBox').innerHTML);

              for (const html of rendered) {
                if (html.includes('<img') || !html.includes('&lt;img')) {
                  throw new Error(`optimizer-controlled markup was not escaped: ${html}`);
                }
              }
            })().catch(error => { console.error(error); process.exitCode = 1; });
            """
        )

    def test_diagnostics_and_rune_cards_escape_server_strings(self) -> None:
        run_web_script(
            r"""
            (async () => {
              const payload = `<img src=x onerror="globalThis.pwned=1">&'`;
              api = async () => ({
                is_admin: true,
                ca_trusted: true,
                port_443_available: false,
                port_443_detail: payload,
                hosts_qpyou_entries: [],
                dns_results: {},
              });
              await loadDiagnostics();
              const diagnostics = __elements.get('diagBox').innerHTML;
              const cards = renderRunesCards([{
                slot: 1, set_name: payload, stars: 6, upgrade: 15, efficiency: 100,
                pri_label: payload, pri_val: 1, owner_name: payload, prefix: payload,
                subs: [{ label: payload, value: 2, grind: 3 }],
              }]);
              for (const html of [diagnostics, cards]) {
                if (html.includes('<img') || !html.includes('&lt;img')) {
                  throw new Error(`server-controlled markup was not escaped: ${html}`);
                }
              }
            })().catch(error => { console.error(error); process.exitCode = 1; });
            """
        )

    def test_account_strings_are_escaped_in_monster_and_rune_tables(self) -> None:
        run_web_script(
            r"""
            const payload = `<img src=x onerror="globalThis.pwned=1">&'`;
            ACCOUNT = {
              monsters: [{
                unit_id: 7, name: payload, element: `火<img src=x>`, stars: 5, level: 40, locked: false,
                current: { active_set_names: [payload], hp: 1, atk: 2, def: 3, spd: 4, cr: 5, cd: 6, res: 7, acc: 8 },
              }],
              top_runes: [{
                slot: 1, set_name: payload, stars: 6, upgrade: 15, pri_label: payload, pri_val: 9,
                subs: [{ label: payload, value: 10, grind: 0 }], efficiency: 100, owner_name: payload,
              }],
            };
            renderBox();
            const rows = [
              __elements.get('monsterTableBody').children[0].innerHTML,
              __elements.get('runeTableBody').children[0].innerHTML,
            ];
            for (const row of rows) {
              if (row.includes('<img') || !row.includes('&lt;img')) {
                throw new Error(`account-controlled markup was not escaped: ${row}`);
              }
            }
            """
        )

    def test_api_helper_sends_the_injected_token_and_preserves_headers(self) -> None:
        run_web_script(
            r"""
            (async () => {
              await api('/api/meta', { headers: { 'Content-Type': 'application/json' } });
              const call = __fetchCalls[0];
              const headers = new Headers(call.opts.headers);
              if (headers.get('X-SW-Token') !== 'test-launch-token') {
                throw new Error('api() did not send the injected launch token');
              }
              if (headers.get('Content-Type') !== 'application/json') {
                throw new Error('api() discarded the caller Content-Type header');
              }
            })().catch(error => { console.error(error); process.exitCode = 1; });
            """
        )

    def test_language_toggle_sends_language_with_the_launch_token(self) -> None:
        run_web_script(
            r"""
            (async () => {
              setLanguage('zh');
              await api('/api/account', { headers: { 'X-SW-Token': 'caller-token' } });
              const call = __fetchCalls[0];
              const url = new URL(call.url, 'http://127.0.0.1:18765');
              const headers = new Headers(call.opts.headers);
              if (url.searchParams.get('lang') !== 'zh') throw new Error('missing language query');
              if (headers.get('X-SW-Token') !== 'test-launch-token') throw new Error('launch token lost');
            })().catch(error => { console.error(error); process.exitCode = 1; });
            """
        )


if __name__ == "__main__":
    unittest.main()

"""Transparent local HTTPS reverse proxy for Steam Summoners War data capture."""

from __future__ import annotations

import asyncio
import atexit
import gzip
import json
import logging
import re
import ssl
import time
from pathlib import Path
from typing import Callable

from .cert_manager import ensure_certificates
from .crypto import decrypt_response
from .dns_resolver import resolve_a_bypass_hosts
from .hosts_manager import PROXIED_HOSTNAMES, install_hosts_entries, remove_hosts_entries

logger = logging.getLogger("sw_toolkit.exporter")


def _sanitize_filename(name: str) -> str:
    cleaned = re.sub(r'[\\/:*?"<>|]+', "_", name).strip()
    return cleaned or "wizard"


async def _read_http_message(
    reader: asyncio.StreamReader,
    is_response: bool = False,
) -> tuple[bytes, bytes, dict[str, str], bytes] | None:
    """Read a single HTTP/1.x message.

    Returns (start_line_bytes, raw_header_block_bytes, lower_headers, decoded_body_bytes)
    along with preserving raw wire framing for transparent forwarding.
    """
    raw_head = await reader.readuntil(b"\r\n\r\n")
    head_lines = raw_head[:-4].split(b"\r\n")
    if not head_lines:
        return None
    start_line = head_lines[0]
    headers: dict[str, str] = {}
    for line in head_lines[1:]:
        if b":" in line:
            k, v = line.split(b":", 1)
            headers[k.decode("latin1").strip().lower()] = v.decode("latin1").strip()

    # Responses like 204/304 have no body
    if is_response:
        parts = start_line.split(b" ", 2)
        if len(parts) >= 2 and parts[1] in (b"204", b"304"):
            return start_line, raw_head, headers, b""

    te = headers.get("transfer-encoding", "").lower()
    if "chunked" in te:
        body_chunks: list[bytes] = []
        raw_chunks: list[bytes] = []
        while True:
            size_line = await reader.readline()
            if not size_line:
                break
            raw_chunks.append(size_line)
            size_str = size_line.split(b";", 1)[0].strip()
            chunk_size = int(size_str, 16)
            if chunk_size == 0:
                # Read trailing CRLF (and any trailers until empty line)
                while True:
                    trailer = await reader.readline()
                    raw_chunks.append(trailer)
                    if trailer in (b"\r\n", b"\n", b""):
                        break
                break
            chunk_data = await reader.readexactly(chunk_size)
            crlf = await reader.readexactly(2)
            body_chunks.append(chunk_data)
            raw_chunks.append(chunk_data)
            raw_chunks.append(crlf)
        # Return raw wire bytes as raw_head + raw_body via tuple? Better: return decoded body separately
        # We store raw wire bytes in a helper tuple in caller; here return decoded body.
        return start_line, raw_head + b"".join(raw_chunks), headers, b"".join(body_chunks)

    content_length = int(headers.get("content-length", "0") or "0")
    if content_length > 0:
        body = await reader.readexactly(content_length)
        return start_line, raw_head + body, headers, body

    # If response has Connection: close and no Content-Length, read until EOF
    if is_response and headers.get("connection", "").lower() == "close":
        body = await reader.read()
        return start_line, raw_head + body, headers, body

    return start_line, raw_head, headers, b""


class SteamProxyExporter:
    """Listens on 127.11.12.13..18:443, transparently forwards to Com2uS, and saves HubUserLogin JSON."""

    def __init__(
        self,
        certs_dir: Path,
        data_dir: Path,
        on_export: Callable[[Path, dict], None] | None = None,
    ) -> None:
        self.certs_dir = certs_dir
        self.data_dir = data_dir
        self.data_dir.mkdir(parents=True, exist_ok=True)
        self.on_export = on_export

        self.upstream_ips: dict[str, str] = {}
        self.servers: list[asyncio.AbstractServer] = []
        self._hosts_installed = False
        self._active_conns = 0

    def _resolve_upstreams(self) -> None:
        logger.info("正在通过外部 DNS 解析 Com2uS 区服真实 IP（绕过本机 hosts）...")
        for host in PROXIED_HOSTNAMES:
            ips = resolve_a_bypass_hosts(host)
            if ips:
                self.upstream_ips[host] = ips[0]
                logger.info("  %s -> %s", host, ips[0])
            else:
                logger.warning("  未能解析 %s（如果不是你所在区服可忽略）", host)

    def _handle_gateway_response(
        self,
        hostname: str,
        path: str,
        headers: dict[str, str],
        body: bytes,
    ) -> None:
        if not body:
            return
        raw = body
        if "gzip" in headers.get("content-encoding", "").lower():
            try:
                raw = gzip.decompress(body)
            except Exception as exc:
                logger.warning("Gzip 解压失败 (%s): %s", path, exc)
                return

        try:
            resp_data = decrypt_response(raw)
        except Exception as exc:
            logger.warning("解密 %s 响应失败: %s（已保存原始样本到 data/debug_last_packet.txt）", path, exc)
            try:
                (self.data_dir / "debug_last_packet.txt").write_bytes(raw[:8192])
            except Exception:
                pass
            return

        cmd = resp_data.get("command", "unknown")
        logger.info("[%s] 捕获 API 指令: %s", hostname, cmd)

        if cmd in ("HubUserLogin", "GuestLogin"):
            wizard = resp_data.get("wizard_info") or {}
            wizard_name = _sanitize_filename(str(wizard.get("wizard_name") or "wizard"))
            wizard_id = str(wizard.get("wizard_id") or int(time.time()))
            unit_count = len(resp_data.get("unit_list") or [])
            bag_runes = len(resp_data.get("runes") or [])
            eq_runes = sum(len(u.get("runes") or []) for u in (resp_data.get("unit_list") or []))

            out_file = self.data_dir / f"{wizard_name}-{wizard_id}.json"
            latest_file = self.data_dir / "latest.json"
            payload_text = json.dumps(resp_data, ensure_ascii=False, indent=2)
            out_file.write_text(payload_text, encoding="utf-8")
            latest_file.write_text(payload_text, encoding="utf-8")

            logger.info(
                "==================================================\n"
                "  账号数据导出成功！\n"
                "  玩家: %s (ID: %s)\n"
                "  魔灵数量: %d | 符文总数: %d (已装备 %d + 仓库 %d)\n"
                "  保存路径: %s\n"
                "==================================================",
                wizard_name,
                wizard_id,
                unit_count,
                eq_runes + bag_runes,
                eq_runes,
                bag_runes,
                out_file,
            )
            if self.on_export:
                try:
                    self.on_export(out_file, resp_data)
                except Exception as exc:
                    logger.warning("导出回调异常: %s", exc)

    async def _handle_client(
        self,
        hostname: str,
        client_reader: asyncio.StreamReader,
        client_writer: asyncio.StreamWriter,
    ) -> None:
        if self._active_conns > 40:
            logger.error("检测到异常并发连接数 (%d)，可能存在代理回环！请重载 Clash Verge 配置后重试。", self._active_conns)
            client_writer.close()
            return
        self._active_conns += 1

        upstream_ip = self.upstream_ips.get(hostname)
        if not upstream_ip:
            ips = resolve_a_bypass_hosts(hostname)
            if not ips:
                logger.error("无法解析上游服务器 %s，断开连接", hostname)
                self._active_conns -= 1
                client_writer.close()
                return
            upstream_ip = ips[0]
            self.upstream_ips[hostname] = upstream_ip

        upstream_ctx = ssl.create_default_context()
        try:
            up_reader, up_writer = await asyncio.wait_for(
                asyncio.open_connection(
                    upstream_ip,
                    443,
                    ssl=upstream_ctx,
                    server_hostname=hostname,
                    limit=10 * 1024 * 1024,
                ),
                timeout=10.0,
            )
        except Exception as exc:
            logger.error("连接上游 %s (%s:443) 失败: %s", hostname, upstream_ip, exc)
            self._active_conns -= 1
            client_writer.close()
            return

        try:
            while True:
                try:
                    req = await asyncio.wait_for(_read_http_message(client_reader, is_response=False), timeout=30.0)
                except (asyncio.IncompleteReadError, ConnectionResetError, ssl.SSLError, TimeoutError):
                    break
                if req is None:
                    break
                req_start, req_wire, req_headers, _req_body = req
                parts = req_start.decode("latin1", errors="ignore").split(" ")
                req_path = parts[1] if len(parts) >= 2 else "/"

                up_writer.write(req_wire)
                await up_writer.drain()

                try:
                    resp = await asyncio.wait_for(_read_http_message(up_reader, is_response=True), timeout=30.0)
                except (asyncio.IncompleteReadError, ConnectionResetError, ssl.SSLError, TimeoutError):
                    break
                if resp is None:
                    break
                _resp_start, resp_wire, resp_headers, resp_body = resp

                client_writer.write(resp_wire)
                await client_writer.drain()

                if "/api/gateway_c2.php" in req_path:
                    self._handle_gateway_response(hostname, req_path, resp_headers, resp_body)

                if (
                    req_headers.get("connection", "").lower() == "close"
                    or resp_headers.get("connection", "").lower() == "close"
                ):
                    break
        finally:
            self._active_conns -= 1
            try:
                up_writer.close()
            except Exception:
                pass
            try:
                client_writer.close()
            except Exception:
                pass

    async def start(self) -> None:
        paths = ensure_certificates(self.certs_dir)
        self._resolve_upstreams()

        # Install hosts entries and register emergency cleanup
        install_hosts_entries()
        self._hosts_installed = True
        atexit.register(self._safe_cleanup_hosts)

        server_ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server_ctx.load_cert_chain(certfile=str(paths["leaf_crt"]), keyfile=str(paths["leaf_key"]))

        for hostname, bind_ip in PROXIED_HOSTNAMES.items():
            try:
                srv = await asyncio.start_server(
                    lambda r, w, h=hostname: self._handle_client(h, r, w),
                    host=bind_ip,
                    port=443,
                    ssl=server_ctx,
                    limit=10 * 1024 * 1024,
                )
                self.servers.append(srv)
                logger.info("监听就绪: %s:443 -> %s", bind_ip, hostname)
            except OSError as exc:
                self.stop_sync()
                raise RuntimeError(
                    f"绑定 {bind_ip}:443 失败 ({exc})。请检查是否仍有 443 端口被其他软件（如 SWEX/IIS/代理软件）占用。"
                ) from exc

        logger.info("Steam 抓包代理已全部启动！现在请通过 Steam 启动《魔灵召唤》并登录进岛...")
        logger.info("导出完成后按 Ctrl+C 停止代理（会自动还原 hosts 文件）。")

        try:
            await asyncio.gather(*(srv.serve_forever() for srv in self.servers))
        except asyncio.CancelledError:
            pass
        finally:
            await self.stop()

    def _safe_cleanup_hosts(self) -> None:
        if self._hosts_installed:
            try:
                remove_hosts_entries(clean_all_qpyou=True)
                self._hosts_installed = False
                logger.info("已自动还原 Windows hosts 文件并刷新 DNS。")
            except Exception as exc:
                logger.error("自动还原 hosts 失败: %s", exc)

    def stop_sync(self) -> None:
        for srv in self.servers:
            srv.close()
        self.servers.clear()
        self._safe_cleanup_hosts()

    async def stop(self) -> None:
        for srv in self.servers:
            srv.close()
            await srv.wait_closed()
        self.servers.clear()
        self._safe_cleanup_hosts()

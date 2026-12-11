"""One-click environment diagnostics for Steam Summoners War HTTPS capture."""

from __future__ import annotations

import socket
from pathlib import Path
from typing import Any

from .cert_manager import cert_paths, is_ca_installed_windows
from .dns_resolver import resolve_a_bypass_hosts
from .hosts_manager import PROXIED_HOSTNAMES, find_qpyou_entries, is_admin


def _check_port_bindable(ip: str, port: int = 443) -> tuple[bool, str]:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.bind((ip, port))
        return True, "可用"
    except OSError as exc:
        return False, str(exc)
    finally:
        sock.close()


def run_diagnostics(certs_dir: Path) -> dict[str, Any]:
    admin = is_admin()
    paths = cert_paths(certs_dir)
    certs_generated = all(p.exists() for p in paths.values())
    ca_trusted = is_ca_installed_windows()
    qpyou_hosts = find_qpyou_entries()

    # Check sample loopback 443 bindability
    sample_ip = "127.11.12.13"
    port_ok, port_msg = _check_port_bindable(sample_ip, 443)

    # Check DNS resolution for CN and GB servers bypassing hosts
    dns_results: dict[str, list[str]] = {}
    for host in ("summonerswar-cn-lb.qpyou.cn", "summonerswar-gb-lb.qpyou.cn", "summonerswar-sea-lb.qpyou.cn"):
        dns_results[host] = resolve_a_bypass_hosts(host)
    dns_ok = any(bool(v) for v in dns_results.values())
    fake_ip_detected = any(
        ip.startswith("198.18.") or ip.startswith("198.19.")
        for ips in dns_results.values()
        for ip in ips
    )

    issues: list[str] = []
    if not admin:
        issues.append("当前未以「管理员身份」运行：安装根证书和修改 hosts 需要管理员权限。")
    if not ca_trusted:
        issues.append("SW-Toolkit 本地根证书尚未安装到 Windows 受信任根证书颁发机构（运行 install-cert 即可一键安装）。")
    if qpyou_hosts:
        issues.append("检测到 hosts 中存在残留的 qpyou.cn 映射（可能是旧 SWEX 残留），建议先执行 clean-hosts 清理。")
    if not port_ok:
        issues.append(f"{sample_ip}:443 端口绑定测试失败（{port_msg}），请关闭占用 443 端口的软件或旧 SWEX。")
    if not dns_ok:
        issues.append("无法通过公共 DNS 解析 Com2uS 网关域名，请检查网络连接或防火墙是否拦截 UDP 53。")
    if fake_ip_detected:
        issues.append(
            "检测到代理软件 TUN / Fake-IP 模式（解析出 198.18.x.x）！这正是 SWEX 经常抓不到包的原因："
            "请先在代理/加速器中关闭 TUN 模式（或将 *.qpyou.cn 设为直连/跳过 Fake-IP），再启动抓包导出。"
        )

    return {
        "ok": len(issues) == 0,
        "is_admin": admin,
        "certs_generated": certs_generated,
        "ca_trusted": ca_trusted,
        "port_443_available": port_ok,
        "port_443_detail": port_msg,
        "hosts_qpyou_entries": qpyou_hosts,
        "dns_results": dns_results,
        "fake_ip_detected": fake_ip_detected,
        "issues": issues,
        "proxied_hosts_count": len(PROXIED_HOSTNAMES),
    }

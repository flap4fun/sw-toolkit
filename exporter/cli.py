"""CLI entrypoint for Summoners War Steam HTTPS data exporter."""

from __future__ import annotations

import argparse
import asyncio
import logging
import sys
from pathlib import Path

from .cert_manager import ensure_certificates, install_ca_windows
from .diagnostics import run_diagnostics
from .hosts_manager import remove_hosts_entries
from .proxy_server import SteamProxyExporter

BASE_DIR = Path(__file__).resolve().parent.parent
CERTS_DIR = BASE_DIR / "certs"
DATA_DIR = BASE_DIR / "data"


def _setup_logging() -> None:
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s [%(levelname)s] %(message)s",
        datefmt="%H:%M:%S",
    )


def cmd_check() -> int:
    diag = run_diagnostics(CERTS_DIR)
    print("\n=== SW-Toolkit Steam 导出环境自检 ===")
    print(f"管理员权限       : {'✅ 是' if diag['is_admin'] else '❌ 否（需以管理员身份运行）'}")
    print(f"本地证书已生成   : {'✅ 是' if diag['certs_generated'] else '⚠️ 尚未生成（install-cert 会自动生成）'}")
    print(f"系统信任根证书   : {'✅ 已安装' if diag['ca_trusted'] else '❌ 未安装'}")
    print(f"443 端口可用性   : {'✅ 可用' if diag['port_443_available'] else '❌ 不可用: ' + diag['port_443_detail']}")
    print(f"hosts 残留检查   : {'✅ 干净' if not diag['hosts_qpyou_entries'] else '⚠️ 发现 ' + str(len(diag['hosts_qpyou_entries'])) + ' 条残留'}")
    for host, ips in diag["dns_results"].items():
        print(f"DNS 解析 ({host}): {', '.join(ips) if ips else '❌ 失败'}")

    if diag["issues"]:
        print("\n待处理项:")
        for i, item in enumerate(diag["issues"], 1):
            print(f"  {i}. {item}")
        return 1
    print("\n✅ 所有检查通过！可以运行 `start` 开始导出 Steam 账号数据。")
    return 0


def cmd_install_cert() -> int:
    paths = ensure_certificates(CERTS_DIR)
    print(f"证书已就绪: {paths['ca_crt']}")
    ok, msg = install_ca_windows(paths["ca_crt"])
    if ok:
        print("✅ 已将 SW-Toolkit 根证书安装到 Windows 受信任的根证书颁发机构！")
        return 0
    print(f"❌ 证书安装失败:\n{msg}")
    return 1


def cmd_clean_hosts() -> int:
    try:
        remove_hosts_entries(clean_all_qpyou=True)
        print("✅ 已清理 hosts 中所有 qpyou.cn 映射并刷新 DNS。")
        return 0
    except PermissionError as exc:
        print(f"❌ {exc}")
        return 1


def cmd_start() -> int:
    _setup_logging()
    exporter = SteamProxyExporter(certs_dir=CERTS_DIR, data_dir=DATA_DIR)
    try:
        asyncio.run(exporter.start())
    except KeyboardInterrupt:
        print("\n正在停止代理并还原 hosts...")
        exporter.stop_sync()
        print("已安全退出。")
    except Exception as exc:
        print(f"\n❌ 启动失败: {exc}")
        exporter.stop_sync()
        return 1
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="魔灵召唤 Steam 版账号数据导出器")
    parser.add_argument(
        "action",
        choices=["check", "install-cert", "start", "clean-hosts"],
        help="check=环境自检 | install-cert=生成并安装根证书 | start=启动抓包导出 | clean-hosts=清理hosts残留",
    )
    args = parser.parse_args()

    if args.action == "check":
        return cmd_check()
    if args.action == "install-cert":
        return cmd_install_cert()
    if args.action == "clean-hosts":
        return cmd_clean_hosts()
    if args.action == "start":
        return cmd_start()
    return 0


if __name__ == "__main__":
    sys.exit(main())

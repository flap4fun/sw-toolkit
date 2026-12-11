"""Safe Windows hosts file manager for Steam transparent proxy mode."""

from __future__ import annotations

import ctypes
import subprocess
from pathlib import Path

HOSTS_PATH = Path(r"C:\Windows\System32\drivers\etc\hosts")
MARKER_BEGIN = "# >>> SW-TOOLKIT STEAM PROXY BEGIN >>>"
MARKER_END = "# <<< SW-TOOLKIT STEAM PROXY END <<<"

PROXIED_HOSTNAMES: dict[str, str] = {
    "summonerswar-eu-lb.qpyou.cn": "127.11.12.13",
    "summonerswar-gb-lb.qpyou.cn": "127.11.12.14",
    "summonerswar-sea-lb.qpyou.cn": "127.11.12.15",
    "summonerswar-jp-lb.qpyou.cn": "127.11.12.16",
    "summonerswar-kr-lb.qpyou.cn": "127.11.12.17",
    "summonerswar-cn-lb.qpyou.cn": "127.11.12.18",
}


def is_admin() -> bool:
    try:
        return bool(ctypes.windll.shell32.IsUserAnAdmin())
    except Exception:
        return False


def flush_dns() -> None:
    try:
        subprocess.run(
            ["ipconfig", "/flushdns"],
            capture_output=True,
            encoding="mbcs",
            errors="ignore",
            check=False,
        )
    except Exception:
        pass


def read_hosts() -> str:
    if not HOSTS_PATH.exists():
        return ""
    return HOSTS_PATH.read_text(encoding="utf-8", errors="ignore")


def find_qpyou_entries() -> list[str]:
    """Return any active (non-commented) hosts lines mentioning qpyou.cn."""
    hits: list[str] = []
    for line in read_hosts().splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if "qpyou.cn" in stripped.lower():
            hits.append(stripped)
    return hits


def _strip_managed_block(content: str) -> str:
    lines = content.splitlines()
    out: list[str] = []
    inside = False
    for line in lines:
        if line.strip() == MARKER_BEGIN:
            inside = True
            continue
        if line.strip() == MARKER_END:
            inside = False
            continue
        if not inside:
            out.append(line)
    # Trim trailing blank lines to keep file clean
    while out and not out[-1].strip():
        out.pop()
    return "\n".join(out)


def _strip_any_qpyou_lines(content: str) -> str:
    """Remove leftover SWEX or manual qpyou.cn loopback redirects."""
    lines = _strip_managed_block(content).splitlines()
    out: list[str] = []
    for line in lines:
        stripped = line.strip()
        if stripped and not stripped.startswith("#") and "qpyou.cn" in stripped.lower():
            continue
        out.append(line)
    while out and not out[-1].strip():
        out.pop()
    return "\n".join(out)


def install_hosts_entries() -> None:
    if not is_admin():
        raise PermissionError("修改 Windows hosts 文件需要管理员权限，请以管理员身份运行！")

    base = _strip_any_qpyou_lines(read_hosts())
    block_lines = [MARKER_BEGIN]
    for hostname, ip in PROXIED_HOSTNAMES.items():
        block_lines.append(f"{ip}\t{hostname}")
    block_lines.append(MARKER_END)

    new_content = (base + "\n\n" if base else "") + "\n".join(block_lines) + "\n"
    HOSTS_PATH.write_text(new_content, encoding="utf-8")
    flush_dns()


def remove_hosts_entries(clean_all_qpyou: bool = True) -> None:
    if not is_admin():
        raise PermissionError("清理 Windows hosts 文件需要管理员权限，请以管理员身份运行！")

    content = read_hosts()
    cleaned = _strip_any_qpyou_lines(content) if clean_all_qpyou else _strip_managed_block(content)
    HOSTS_PATH.write_text((cleaned + "\n") if cleaned else "", encoding="utf-8")
    flush_dns()

"""Direct UDP DNS A-record resolver that bypasses the Windows hosts file."""

from __future__ import annotations

import random
import socket
import struct
from typing import Iterable

DEFAULT_DNS_SERVERS = (
    "223.5.5.5",     # AliDNS (fast in China)
    "119.29.29.29",  # DNSPod
    "8.8.8.8",       # Google DNS
    "1.1.1.1",       # Cloudflare DNS
)


def _encode_qname(domain: str) -> bytes:
    parts = [p.encode("ascii") for p in domain.strip(".").split(".")]
    return b"".join(bytes([len(p)]) + p for p in parts) + b"\x00"


def _build_query(domain: str, txid: int) -> bytes:
    # Header: ID, Flags (0x0100 = standard query, recursion desired), QDCOUNT=1
    header = struct.pack("!HHHHHH", txid, 0x0100, 1, 0, 0, 0)
    question = _encode_qname(domain) + struct.pack("!HH", 1, 1)  # QTYPE=A, QCLASS=IN
    return header + question


def _skip_name(data: bytes, offset: int) -> int:
    while offset < len(data):
        length = data[offset]
        if length == 0:
            return offset + 1
        if (length & 0xC0) == 0xC0:
            return offset + 2
        offset += 1 + length
    return offset


def _parse_a_records(data: bytes, expected_txid: int) -> list[str]:
    if len(data) < 12:
        return []
    txid, _flags, qdcount, ancount, _nscount, _arcount = struct.unpack("!HHHHHH", data[:12])
    if txid != expected_txid:
        return []

    offset = 12
    for _ in range(qdcount):
        offset = _skip_name(data, offset) + 4

    ips: list[str] = []
    for _ in range(ancount):
        if offset >= len(data):
            break
        offset = _skip_name(data, offset)
        if offset + 10 > len(data):
            break
        rtype, rclass, _ttl, rdlength = struct.unpack("!HHIH", data[offset : offset + 10])
        offset += 10
        rdata = data[offset : offset + rdlength]
        offset += rdlength
        if rtype == 1 and rclass == 1 and len(rdata) == 4:
            ips.append(socket.inet_ntoa(rdata))
    return ips


def resolve_a_bypass_hosts(
    domain: str,
    dns_servers: Iterable[str] = DEFAULT_DNS_SERVERS,
    timeout: float = 2.5,
) -> list[str]:
    """Resolve IPv4 A records directly from public DNS servers, bypassing local hosts."""
    txid = random.randint(1, 65535)
    query = _build_query(domain, txid)

    for server in dns_servers:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.settimeout(timeout)
        try:
            sock.sendto(query, (server, 53))
            resp, _ = sock.recvfrom(4096)
            ips = _parse_a_records(resp, txid)
            if ips:
                return ips
        except OSError:
            continue
        finally:
            sock.close()
    return []

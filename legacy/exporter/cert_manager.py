"""Self-signed Root CA & SAN leaf certificate manager for local HTTPS interception."""

from __future__ import annotations

import datetime
import subprocess
from pathlib import Path

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

from .hosts_manager import PROXIED_HOSTNAMES, is_admin

CA_COMMON_NAME = "SW-Toolkit Local Root CA"


def cert_paths(certs_dir: Path) -> dict[str, Path]:
    certs_dir.mkdir(parents=True, exist_ok=True)
    return {
        "ca_key": certs_dir / "sw-toolkit-ca.key",
        "ca_crt": certs_dir / "sw-toolkit-ca.crt",
        "leaf_key": certs_dir / "sw-toolkit-leaf.key",
        "leaf_crt": certs_dir / "sw-toolkit-leaf.crt",
    }


def ensure_certificates(certs_dir: Path, force: bool = False) -> dict[str, Path]:
    paths = cert_paths(certs_dir)
    if not force and all(p.exists() for p in paths.values()):
        return paths

    now = datetime.datetime.now(datetime.timezone.utc)

    # 1. Generate Root CA
    ca_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    ca_subject = x509.Name(
        [
            x509.NameAttribute(NameOID.COUNTRY_NAME, "CN"),
            x509.NameAttribute(NameOID.ORGANIZATION_NAME, "SW-Toolkit"),
            x509.NameAttribute(NameOID.COMMON_NAME, CA_COMMON_NAME),
        ]
    )
    ca_cert = (
        x509.CertificateBuilder()
        .subject_name(ca_subject)
        .issuer_name(ca_subject)
        .public_key(ca_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - datetime.timedelta(days=1))
        .not_valid_after(now + datetime.timedelta(days=3650))
        .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=False,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=True,
                crl_sign=True,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(
            x509.SubjectKeyIdentifier.from_public_key(ca_key.public_key()),
            critical=False,
        )
        .sign(ca_key, hashes.SHA256())
    )

    # 2. Generate SAN Leaf Cert covering all Com2uS gateway hosts
    leaf_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    leaf_subject = x509.Name(
        [
            x509.NameAttribute(NameOID.ORGANIZATION_NAME, "SW-Toolkit"),
            x509.NameAttribute(NameOID.COMMON_NAME, "*.qpyou.cn"),
        ]
    )
    san_names = [x509.DNSName("*.qpyou.cn")] + [
        x509.DNSName(host) for host in PROXIED_HOSTNAMES.keys()
    ]
    leaf_cert = (
        x509.CertificateBuilder()
        .subject_name(leaf_subject)
        .issuer_name(ca_subject)
        .public_key(leaf_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - datetime.timedelta(days=1))
        .not_valid_after(now + datetime.timedelta(days=820))
        .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
        .add_extension(x509.SubjectAlternativeName(san_names), critical=False)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=True,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=False,
                crl_sign=False,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(
            x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]),
            critical=False,
        )
        .add_extension(
            x509.AuthorityKeyIdentifier.from_issuer_public_key(ca_key.public_key()),
            critical=False,
        )
        .sign(ca_key, hashes.SHA256())
    )

    paths["ca_key"].write_bytes(
        ca_key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.TraditionalOpenSSL,
            serialization.NoEncryption(),
        )
    )
    paths["ca_crt"].write_bytes(ca_cert.public_bytes(serialization.Encoding.PEM))
    paths["leaf_key"].write_bytes(
        leaf_key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.TraditionalOpenSSL,
            serialization.NoEncryption(),
        )
    )
    # Write full chain (leaf + CA) so clients verify cleanly
    paths["leaf_crt"].write_bytes(
        leaf_cert.public_bytes(serialization.Encoding.PEM)
        + ca_cert.public_bytes(serialization.Encoding.PEM)
    )
    return paths


def is_ca_installed_windows() -> bool:
    try:
        res = subprocess.run(
            ["certutil", "-store", "Root", CA_COMMON_NAME],
            capture_output=True,
            encoding="mbcs",
            errors="ignore",
            check=False,
        )
        return res.returncode == 0 and CA_COMMON_NAME in (res.stdout or "")
    except Exception:
        return False


def install_ca_windows(ca_crt: Path) -> tuple[bool, str]:
    if not is_admin():
        return False, "安装根证书到系统受信任存储区需要管理员权限，请以管理员身份运行！"
    res = subprocess.run(
        ["certutil", "-addstore", "-f", "Root", str(ca_crt)],
        capture_output=True,
        encoding="mbcs",
        errors="ignore",
        check=False,
    )
    output = (res.stdout or "") + "\n" + (res.stderr or "")
    return res.returncode == 0, output.strip()

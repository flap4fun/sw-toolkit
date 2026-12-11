"""Decode Summoners War Steam localvalue.dat offline.

Format: Base64 + trailing NUL -> AES-128-CBC (gateway key, zero IV) ->
PKCS#7 -> zlib -> versioned UTF-8 game-table archive.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import zlib
from pathlib import Path

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

GATEWAY_KEY = b"Gr4S2eiNl7zq5MrU"
ZERO_IV = bytes(16)


def decrypt_localvalue(raw: bytes) -> tuple[bytes, dict[str, object]]:
    ciphertext = base64.b64decode(raw.rstrip(b"\x00"), validate=True)
    if not ciphertext or len(ciphertext) % 16:
        raise ValueError("ciphertext length is not a positive multiple of 16")
    decryptor = Cipher(algorithms.AES(GATEWAY_KEY), modes.CBC(ZERO_IV)).decryptor()
    padded = decryptor.update(ciphertext) + decryptor.finalize()
    padding = padded[-1]
    if not 1 <= padding <= 16 or padded[-padding:] != bytes([padding]) * padding:
        raise ValueError("invalid PKCS#7 padding")
    compressed = padded[:-padding]
    data = zlib.decompress(compressed)
    return data, {
        "ciphertext_size": len(ciphertext),
        "pkcs7_padding": padding,
        "compressed_size": len(compressed),
        "decompressed_size": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "banner": data[:32].rstrip(b"\x00").decode("utf-8", "replace"),
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    data, metadata = decrypt_localvalue(args.input.read_bytes())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(data)
    print(json.dumps({"output": str(args.output), **metadata}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()

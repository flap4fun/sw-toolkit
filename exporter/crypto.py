"""Com2uS gateway_c2.php AES-128-CBC + zlib decryptor."""

from __future__ import annotations

import base64
import json
import os
import zlib
from typing import Any

from Crypto.Cipher import AES
from Crypto.Util.Padding import unpad

# Well-known Com2uS Summoners War API AES-128-CBC key (overridable via env SW_AES_KEY)
DEFAULT_AES_KEY = b"Gr4S2eiNl7zq5MrU"
ZERO_IV = b"\x00" * 16


def get_aes_key() -> bytes:
    env_key = os.environ.get("SW_AES_KEY")
    if env_key:
        raw = env_key.encode("utf-8")
        if len(raw) not in (16, 24, 32):
            raise ValueError(f"SW_AES_KEY length must be 16/24/32 bytes, got {len(raw)}")
        return raw
    return DEFAULT_AES_KEY


def decrypt_raw(b64_payload: bytes | str, key: bytes | None = None) -> bytes:
    if isinstance(b64_payload, str):
        b64_payload = b64_payload.strip().encode("ascii")
    else:
        b64_payload = b64_payload.strip()

    ciphertext = base64.b64decode(b64_payload)
    cipher = AES.new(key or get_aes_key(), AES.MODE_CBC, ZERO_IV)
    decrypted = cipher.decrypt(ciphertext)
    return unpad(decrypted, AES.block_size)


def decrypt_request(b64_payload: bytes | str, key: bytes | None = None) -> dict[str, Any]:
    raw = decrypt_raw(b64_payload, key=key)
    return json.loads(raw.decode("utf-8"))


def decrypt_response(b64_payload: bytes | str, key: bytes | None = None) -> dict[str, Any]:
    raw = decrypt_raw(b64_payload, key=key)
    # Com2uS responses are zlib-compressed after AES encryption
    try:
        decompressed = zlib.decompress(raw)
    except zlib.error:
        # Some responses might be raw JSON without zlib
        decompressed = raw
    return json.loads(decompressed.decode("utf-8"))

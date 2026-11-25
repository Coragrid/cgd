#!/usr/bin/env python3
"""Cargo credential provider for the crates.io upload in release.yml.

Gives Cargo the short-lived crates.io token from CGD_CRATES_IO_TOKEN for its
preparatory read request and for publishing exactly the approved package:
crate cgd, version CGD_APPROVED_VERSION, archive SHA-256
CGD_APPROVED_CHECKSUM (lowercase hex). Without a token and a complete
approval, and for any other request, it refuses. Answers are never cached
and hold for one operation only.
https://doc.rust-lang.org/cargo/reference/credential-provider-protocol.html
"""

import json
import os
import re
import sys

CRATES_IO = (
    "https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
)
VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?")
CHECKSUM = re.compile(r"[0-9a-f]{64}")


def answer(request: dict) -> dict:
    token = os.environ.get("CGD_CRATES_IO_TOKEN", "")
    version = os.environ.get("CGD_APPROVED_VERSION", "")
    checksum = os.environ.get("CGD_APPROVED_CHECKSUM", "")
    approved = (
        token
        and VERSION.fullmatch(version)
        and CHECKSUM.fullmatch(checksum)
        and request.get("v") == 1
        and request.get("kind") == "get"
        and request.get("registry", {}).get("index-url") in CRATES_IO
    )
    package = (request.get("name"), request.get("vers"), request.get("cksum"))
    operation = request.get("operation")
    if approved and (
        operation == "read"
        or (operation == "publish" and package == ("cgd", version, checksum))
    ):
        return {
            "Ok": {
                "kind": "get",
                "token": token,
                "cache": "never",
                "operation_independent": False,
            }
        }
    message = f"refused {request.get('kind')} {operation} {package}: not the approved cgd package"
    return {"Err": {"kind": "other", "message": message, "caused-by": []}}


if __name__ == "__main__":
    print(json.dumps({"v": [1]}), flush=True)
    for line in sys.stdin:
        print(json.dumps(answer(json.loads(line))), flush=True)

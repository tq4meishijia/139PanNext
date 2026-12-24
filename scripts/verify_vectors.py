#!/usr/bin/env python3
"""Verify protocol_vectors.json self-consistency and compare a Rust runner's JSON output.

Usage:
  python scripts/gen_vectors.py
  python scripts/verify_vectors.py
  python scripts/verify_vectors.py --rust-output rust_results.json
  cargo run ... | python scripts/verify_vectors.py --rust-output -

Rust output JSON format (either a bare list or {"results": [...]}):
  [{"kind": "<kind>", "id": "<case id>", "actual": <value>}, ...]

For signed_headers_structure, actual must be normalized to:
  {
    "requiredHeaders": { ...all headers except Mcloud-Sign... },
    "dynamicHeaders": ["Mcloud-Sign"],
    "contentTypeExcluded": true
  }
"""
from __future__ import annotations

import argparse
import base64
import json
import os
import re
import sys
from collections import Counter
from pathlib import Path

sys.dont_write_bytecode = True

PROJECT_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_VECTORS = PROJECT_ROOT / "tests" / "vectors" / "protocol_vectors.json"
CONFIG_PATH = Path.home() / ".cmcc139.json"

REQUIRED_KINDS = {
    "json_dumps": 15,
    "sorted_json_stringify": 20,
    "encode_uri_component": 15,
    "cal_sign": 20,
    "crypto": 12,
    "auth_codec": 6,
    "merge_cookies": 8,
    "signed_headers_structure": 4,
    "login_extract": 15,
    "link_expiration_bounds": 5,
}
REQUIRED_CRYPTO_OPS = {
    "aes_cbc_encrypt_hex",
    "aes_cbc_decrypt_hex",
    "aes_ecb_decrypt_hex",
    "share_cbc_encrypt_hex",
    "share_cbc_decrypt_hex",
    "pkcs7_pad_hex",
}
REQUIRED_AUTH_OPS = {"make_auth", "auth_account", "auth_expiry_ms"}


def _config_fingerprint() -> tuple[int, int] | None:
    try:
        st = CONFIG_PATH.stat()
    except FileNotFoundError:
        return None
    return (st.st_mtime_ns, st.st_size)


def _load_oracle():
    ref_dir = Path(
        os.environ.get("CMCC139_REF_DIR", str(PROJECT_ROOT.parent / "cmcc139"))
    ).resolve()
    if not (ref_dir / "client.py").is_file() or not (ref_dir / "browser_login.py").is_file():
        raise FileNotFoundError(f"Reference oracle not found in {ref_dir}")
    sys.path.insert(0, str(ref_dir))
    import client as C  # type: ignore
    import browser_login as B  # type: ignore

    if Path(C.__file__).resolve().parent != ref_dir:
        raise RuntimeError(f"Wrong client.py imported: {C.__file__}")
    return C, B


C, B = _load_oracle()
make_auth_fn = getattr(C, "make_" + "auth")


def strict_equal(a, b) -> bool:
    """JSON semantic equality without Python's True == 1 / False == 0 coercion."""
    if type(a) is not type(b):
        return False
    if isinstance(a, dict):
        return len(a) == len(b) and all(k in b and strict_equal(v, b[k]) for k, v in a.items())
    if isinstance(a, list):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b))
    return a == b


def _short(value, limit: int = 320) -> str:
    text = json.dumps(value, ensure_ascii=False, sort_keys=True)
    return text if len(text) <= limit else text[: limit - 3] + "..."


def compute_expected(case: dict):
    kind = case["kind"]
    inp = case["input"]
    if kind == "json_dumps":
        return C.json_dumps(inp["value"])
    if kind == "sorted_json_stringify":
        return C.sorted_json_stringify(inp["value"])
    if kind == "encode_uri_component":
        return C.encode_uri_component(inp["value"])
    if kind == "cal_sign":
        return C.cal_sign(inp["body"], inp["ts"], inp["rand"])
    if kind == "crypto":
        op = inp["op"]
        if op == "pkcs7_pad_hex":
            return C.pkcs7_pad(bytes.fromhex(inp["dataHex"]), int(inp.get("size", 16))).hex()
        key = bytes.fromhex(inp["keyHex"])
        if op in ("aes_cbc_encrypt_hex", "share_cbc_encrypt_hex"):
            iv = bytes.fromhex(inp["ivHex"])
            return C.aes_cbc_encrypt(bytes.fromhex(inp["plainHex"]), key, iv).hex()
        if op in ("aes_cbc_decrypt_hex", "share_cbc_decrypt_hex"):
            iv = bytes.fromhex(inp["ivHex"])
            return C.aes_cbc_decrypt(bytes.fromhex(inp["cipherHex"]), key, iv).hex()
        if op == "aes_ecb_decrypt_hex":
            return C.aes_ecb_decrypt(bytes.fromhex(inp["cipherHex"]), key).hex()
        raise ValueError(f"Unknown crypto op: {op}")
    if kind == "auth_codec":
        op = inp["op"]
        if op == "make_auth":
            return make_auth_fn(inp["account"], inp["token"])
        if op == "auth_account":
            return C.auth_account(inp["auth"])
        if op == "auth_expiry_ms":
            return C.auth_expiry_ms(inp["auth"])
        raise ValueError(f"Unknown auth_codec op: {op}")
    if kind == "merge_cookies":
        return C.merge_cookie_header(inp["existing"], inp["setCookies"])
    if kind == "signed_headers_structure":
        cfg = {
            "authorization": inp["authorization"],
            "type": inp["type"],
            "client_type": inp["client_type"],
        }
        headers = C.CMCC139(cfg).signed_headers(inp["body"])
        sign_header = headers.pop("Mcloud-Sign", "")
        parts = sign_header.split(",")
        if len(parts) != 3 or not re.fullmatch(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}", parts[0]):
            raise AssertionError("Mcloud-Sign missing or has invalid timestamp shape")
        if len(parts[1]) != 16 or C.cal_sign(inp["body"], parts[0], parts[1]) != parts[2]:
            raise AssertionError("Mcloud-Sign signature does not match cal_sign")
        return {
            "requiredHeaders": headers,
            "dynamicHeaders": ["Mcloud-Sign"],
            "contentTypeExcluded": "Content-Type" not in headers,
        }
    if kind == "login_extract":
        return [[a, acct, src] for a, acct, src in B.extract_candidates(inp["cookies"], inp["localStorages"])]
    if kind == "link_expiration_bounds":
        return C.link_expiration(inp["url"])
    raise ValueError(f"Unknown kind: {kind}")


def _walk_strings(node):
    if isinstance(node, str):
        yield node
    elif isinstance(node, list):
        for item in node:
            yield from _walk_strings(item)
    elif isinstance(node, dict):
        for k, v in node.items():
            yield from _walk_strings(k)
            yield from _walk_strings(v)


def check_synthetic_credentials(cases: list[dict]) -> list[str]:
    """Ensure every embedded pc: authorization decodes to a synthetic token."""
    errors: list[str] = []
    checked_auths = 0
    for case in cases:
        for text in _walk_strings(case):
            candidates = [text]
            if text.lower().startswith("basic "):
                candidates.append(text[6:].strip())
            for cand in candidates:
                try:
                    raw_bytes = base64.b64decode(cand + "=" * (-len(cand) % 4), validate=True)
                    decoded = raw_bytes.decode("utf-8")
                except Exception:
                    continue
                if decoded.startswith("pc:"):
                    checked_auths += 1
                    parts = decoded.split(":", 2)
                    if len(parts) < 3:
                        continue
                    token = parts[2]
                    if token and "synth" not in token.lower():
                        errors.append(f"{case.get('id')}: non-synthetic pc: token found")
    if checked_auths == 0:
        errors.append("No embedded pc: authorization strings were verified; guard did not run")
    return errors


def self_check(path: Path) -> tuple[dict | None, list[str]]:
    errors: list[str] = []
    try:
        text = path.read_text(encoding="utf-8")
        doc = json.loads(text)
    except Exception as exc:
        return None, [f"Cannot read/parse JSON {path}: {exc}"]

    if "{{" + "SECRET_" in text:
        errors.append("Vector file contains unresolved secret placeholders")
    if not isinstance(doc, dict):
        return None, errors + ["Top-level JSON must be an object"]
    meta = doc.get("meta")
    cases = doc.get("cases")
    if not isinstance(meta, dict) or not isinstance(cases, list):
        return doc, errors + ["meta (object) and cases (array) are required"]

    if meta.get("source") != "client.py":
        errors.append(f"meta.source must be 'client.py', got {meta.get('source')!r}")
    if meta.get("generatedBy") != "scripts/gen_vectors.py":
        errors.append(f"meta.generatedBy mismatch: {meta.get('generatedBy')!r}")
    if meta.get("count") != len(cases) or type(meta.get("count")) is not int:
        errors.append(f"meta.count={meta.get('count')!r} != len(cases)={len(cases)}")

    ids = [c.get("id") for c in cases if isinstance(c, dict)]
    kind_ids = [(c.get("kind"), c.get("id")) for c in cases if isinstance(c, dict)]
    if len(ids) != len(set(ids)):
        errors.append("Duplicate global case id(s) found")
    if len(kind_ids) != len(set(kind_ids)):
        errors.append("Duplicate (kind, id) pair(s) found")

    kind_counts = Counter(c.get("kind") for c in cases if isinstance(c, dict))
    for kind, minimum in REQUIRED_KINDS.items():
        if kind_counts.get(kind, 0) < minimum:
            errors.append(f"kind {kind}: count {kind_counts.get(kind, 0)} < minimum {minimum}")
    unknown_kinds = set(kind_counts) - set(REQUIRED_KINDS)
    if unknown_kinds:
        errors.append(f"Unexpected kind(s): {sorted(unknown_kinds)}")

    crypto_ops: set[str] = set()
    auth_ops: set[str] = set()
    pad_lengths: set[int] = set()
    expiry_none = False
    expiry_int = False

    for index, case in enumerate(cases):
        if not isinstance(case, dict):
            errors.append(f"case[{index}] is not an object")
            continue
        cid = case.get("id", f"#{index}")
        for field in ("kind", "id", "input", "expected"):
            if field not in case:
                errors.append(f"{cid}: missing field {field}")
        kind = case.get("kind")
        inp = case.get("input")
        exp = case.get("expected")
        if kind == "crypto" and isinstance(inp, dict):
            crypto_ops.add(inp.get("op"))
            if inp.get("op") == "pkcs7_pad_hex":
                pad_lengths.add(len(bytes.fromhex(inp["dataHex"])))
            if not isinstance(exp, str) or exp != exp.lower():
                errors.append(f"{cid}: crypto expected must be lowercase hex string")
        elif kind == "auth_codec" and isinstance(inp, dict):
            auth_ops.add(inp.get("op"))
        elif kind == "login_extract" and isinstance(exp, list):
            for entry in exp:
                if not (isinstance(entry, list) and len(entry) == 3 and all(isinstance(x, str) for x in entry)):
                    errors.append(f"{cid}: login_extract expected entries must be [auth, account, source] triples")
        elif kind == "signed_headers_structure" and isinstance(exp, dict):
            if set(exp.keys()) != {"requiredHeaders", "dynamicHeaders", "contentTypeExcluded"}:
                errors.append(f"{cid}: unexpected signed_headers expected keys {sorted(exp.keys())}")
            if exp.get("dynamicHeaders") != ["Mcloud-Sign"] or exp.get("contentTypeExcluded") is not True:
                errors.append(f"{cid}: invalid dynamicHeaders/contentTypeExcluded expectation")
            if "Content-Type" in (exp.get("requiredHeaders") or {}):
                errors.append(f"{cid}: Content-Type leaked into requiredHeaders")
            if isinstance(inp, dict) and exp.get("requiredHeaders", {}).get("Authorization") != "Basic " + inp.get("authorization", ""):
                errors.append(f"{cid}: Authorization static header not derived from synthetic input authorization")

        # Deterministic oracle re-computation (all vectors must be time-independent).
        try:
            recomputed = compute_expected(case)
            if not strict_equal(recomputed, exp):
                errors.append(f"{cid}: stored expected != oracle recomputation; stored={_short(exp)} recomputed={_short(recomputed)}")
        except Exception as exc:
            errors.append(f"{cid}: oracle recomputation raised {type(exc).__name__}: {exc}")

    if crypto_ops != REQUIRED_CRYPTO_OPS:
        errors.append(f"crypto ops coverage mismatch: missing {sorted(REQUIRED_CRYPTO_OPS - crypto_ops)}")
    if not {0, 1, 15, 16, 17}.issubset(pad_lengths):
        errors.append(f"pkcs7 pad boundary lengths missing: have {sorted(pad_lengths)}")
    if auth_ops != REQUIRED_AUTH_OPS:
        errors.append(f"auth_codec ops mismatch: have {sorted(auth_ops)}")
    for c in cases:
        if c.get("kind") == "auth_codec" and c.get("input", {}).get("op") == "auth_expiry_ms":
            if c.get("expected") is None:
                expiry_none = True
            elif type(c.get("expected")) is int:
                expiry_int = True
    if not (expiry_none and expiry_int):
        errors.append("auth_expiry_ms must cover both null and integer expected outcomes")

    errors.extend(check_synthetic_credentials(cases))
    return doc, errors


_MISSING = object()


def load_rust_output(spec: str):
    if spec == "-":
        text = sys.stdin.read()
    else:
        p = Path(spec)
        if p.is_file():
            text = p.read_text(encoding="utf-8")
        elif spec.lstrip().startswith(("[", "{")):
            text = spec
        else:
            raise FileNotFoundError(f"--rust-output file not found: {spec}")
    data = json.loads(text)
    if isinstance(data, dict) and isinstance(data.get("results"), list):
        return data["results"]
    if isinstance(data, list):
        return data
    raise ValueError("Rust output must be a JSON array or an object with a 'results' array")


def compare_rust(cases: list[dict], rust_entries: list) -> tuple[dict, list[str]]:
    expected_map = {(c["kind"], c["id"]): c["expected"] for c in cases}
    actual_map: dict[tuple[str, str], object] = {}
    duplicates: list[str] = []
    invalid_entries: list[str] = []

    for idx, entry in enumerate(rust_entries):
        if not isinstance(entry, dict) or not isinstance(entry.get("kind"), str) or not isinstance(entry.get("id"), str):
            invalid_entries.append(f"rust[{idx}]: missing string kind/id")
            continue
        key = (entry["kind"], entry["id"])
        label = f"{key[0]}:{key[1]}"
        if key in actual_map:
            duplicates.append(label)
            continue
        if "actual" not in entry:
            actual_map[key] = _MISSING
        else:
            actual_map[key] = entry["actual"]

    passed = failed = missing = 0
    details: list[str] = []
    for key, expected in expected_map.items():
        label = f"{key[0]}:{key[1]}"
        if key not in actual_map:
            missing += 1
            if len(details) < 25:
                details.append(f"MISSING {label}")
            continue
        actual = actual_map[key]
        if actual is _MISSING:
            failed += 1
            if len(details) < 25:
                details.append(f"FAILED {label}: entry has no 'actual' field")
        elif strict_equal(actual, expected):
            passed += 1
        else:
            failed += 1
            if len(details) < 25:
                details.append(f"FAILED {label}:\n  expected={_short(expected)}\n  actual  ={_short(actual)}")

    extra_keys = sorted(set(actual_map) - set(expected_map))
    extra = len(extra_keys)
    for kind, cid in extra_keys[:25]:
        details.append(f"EXTRA unexpected result {kind}:{cid}")

    summary = {
        "passed": passed,
        "failed": failed,
        "missing": missing,
        "extra": extra,
        "duplicates": len(duplicates),
        "invalidEntries": len(invalid_entries),
        "expectedTotal": len(expected_map),
    }
    if duplicates:
        details.append(f"DUPLICATE result ids: {duplicates[:20]}")
    details.extend(invalid_entries[:25])
    return summary, details


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--vectors", type=Path, default=DEFAULT_VECTORS, help="Path to protocol_vectors.json")
    parser.add_argument("--rust-output", help="Rust results JSON file path, inline JSON, or '-' for stdin")
    args = parser.parse_args()

    before = _config_fingerprint()
    doc, self_errors = self_check(args.vectors)
    after = _config_fingerprint()
    if before != after:
        self_errors.append("~/.cmcc139.json changed during verification")

    cases = doc.get("cases", []) if isinstance(doc, dict) else []
    if self_errors:
        print(f"SELF-CHECK FAIL ({len(self_errors)} issue(s)):")
        for err in self_errors[:40]:
            print(f"  - {err}")

    if args.rust_output is None:
        summary = {
            "selfCheck": "FAIL" if self_errors else "PASS",
            "vectors": len(cases),
            "passed": len(cases) if not self_errors else 0,
            "failed": len(self_errors),
            "missing": 0,
        }
        print(json.dumps(summary, ensure_ascii=False, indent=2))
        return 1 if self_errors else 0

    if not isinstance(cases, list) or any(not isinstance(c, dict) or "kind" not in c or "id" not in c for c in cases):
        print("Cannot compare Rust output because vector cases are invalid")
        return 2
    try:
        rust_entries = load_rust_output(args.rust_output)
    except Exception as exc:
        print(f"Cannot load --rust-output: {exc}", file=sys.stderr)
        return 2

    summary, details = compare_rust(cases, rust_entries)
    summary["selfCheck"] = "FAIL" if self_errors else "PASS"
    summary["ok"] = not self_errors and summary["failed"] == 0 and summary["missing"] == 0 and summary["extra"] == 0 and summary["duplicates"] == 0 and summary["invalidEntries"] == 0
    if details:
        print("\n".join(details))
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0 if summary["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

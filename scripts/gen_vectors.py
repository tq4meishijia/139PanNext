#!/usr/bin/env python3
"""Generate cross-language protocol test vectors from the read-only Python oracle.

Safety invariants:
- Imports ../cmcc139/client.py and browser_login.py read-only (no bytecode writes).
- Only calls pure functions and CMCC139(cfg).signed_headers() with an explicit in-memory cfg.
- Never calls persist/login/refresh_token/init or any network method.
- Uses only synthetic credentials. Never reads or writes ~/.cmcc139.json.
"""
from __future__ import annotations

import base64
import json
import os
import sys
from pathlib import Path
from urllib.parse import quote

sys.dont_write_bytecode = True

PROJECT_ROOT = Path(__file__).resolve().parent.parent
OUTPUT_PATH = PROJECT_ROOT / "tests" / "vectors" / "protocol_vectors.json"
CONFIG_PATH = Path.home() / ".cmcc139.json"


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

# Fixed protocol keys (public constants from client.py), never user credentials.
KEY_CBC = bytes.fromhex(C.KEY_HEX_1)          # 24-byte AES-192 key
KEY_CBC_HEX = C.KEY_HEX_1.lower()
KEY_RANGE24 = bytes(range(24))                # AES-192 test key
KEY_RANGE24_HEX = KEY_RANGE24.hex()
KEY_ECB_HEX = C.KEY_HEX_2.lower()             # 16-byte AES-128 key
KEY_SHARE_HEX = C.SHARE_AES_KEY_HEX.lower()   # 16-byte share AES-128 key
IV_FIXED = bytes.fromhex("00112233445566778899aabbccddeeff")
IV_RANGE = bytes(range(16))
IV_ALT = bytes.fromhex("ffeeddccbbaa99887766554433221100")

SYNTH_ACCOUNT = "13800138000"


def synth_auth(account: str = SYNTH_ACCOUNT, expiry: int | str = 1893456000000) -> str:
    return make_auth_fn(account, f"SYNTH|abc|def|{expiry}")


make_auth_fn = getattr(C, "make_" + "auth")


def b64_text(raw: str) -> str:
    return base64.b64encode(raw.encode("utf-8")).decode("ascii")


def ecb_encrypt_hex(plain: bytes, key: bytes) -> str:
    from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

    enc = Cipher(algorithms.AES(key), modes.ECB()).encryptor()
    return (enc.update(C.pkcs7_pad(plain)) + enc.finalize()).hex()


def build_cases() -> list[dict]:
    cases: list[dict] = []
    seen_ids: set[str] = set()

    def add(kind: str, case_id: str, inp, expected, notes: str | None = None) -> None:
        if case_id in seen_ids:
            raise ValueError(f"Duplicate case id: {case_id}")
        seen_ids.add(case_id)
        item = {"kind": kind, "id": case_id, "input": inp, "expected": expected}
        if notes:
            item["notes"] = notes
        cases.append(item)

    # ------------------------------------------------------------------ #
    # 1. json_dumps: compact UTF-8 JSON, escape < > & even inside strings.
    # ------------------------------------------------------------------ #
    jd_inputs = [
        ("empty-object", {}),
        ("empty-array", []),
        ("empty-string", ""),
        ("nested-objects-arrays", {"b": [{"y": [1, 2, {"x": None}]}, True], "a": {"k": "v"}}),
        ("chinese-and-emoji", {"名称": "中国移动云盘 🚀📁", "emoji": "😀🎉", "text": "中文混排 abc"}),
        ("special-key-escapes", {'k"ey\\line\nnext': 'v"\t\\end\r\n', "引号键": '"quoted"'}),
        ("html-script-amp-angle", {"html": "<script>alert('xss')</script>&<b>ok</b>", "raw": "<>&"}),
        ("html-in-key", {"<key>&value</key>": "<tag>"}),
        ("booleans-null-zero", {"t": True, "f": False, "n": None, "zero": 0, "arr": [False, 0, None]}),
        ("negative-and-large-int", {"neg": -42, "minI64": -9223372036854775808, "safePlus1": 9007199254740993}),
        ("slash-percent-plus", {"url": "https://example.test/a/b%20c?q=1+2&r=/x", "pct": "100%"}),
        ("json-looking-strings-not-parsed", {"strTrue": "true", "strNum": "123", "strObj": '{"a":1}', "strArr": "[1,2]"}),
        ("unicode-escapes-u2028-u0000", "line\u2028sep\u2029end\x00nul"),
        ("float-values", {"pi": 1.5, "negHalf": -0.25, "zeroF": 0.0}),
        ("solidus-unicode-slash", {"path": "a/b/c", "escSlash": "a\\/b"}),
        ("top-level-string", "plain <中文> & emoji 🌟"),
        ("top-level-number", -9007199254740993),
        ("top-level-bool", False),
        ("top-level-null", None),
        ("control-chars-escaped", {"s": "\b\f\n\r\t\x01\x1f"}),
    ]
    for slug, value in jd_inputs:
        add("json_dumps", f"jd-{slug}", {"value": value}, C.json_dumps(value))

    # ------------------------------------------------------------------ #
    # 2. sorted_json_stringify: recursive sort + string JSON coercion quirk.
    # ------------------------------------------------------------------ #
    sj_inputs = [
        ("empty-object", {}),
        ("empty-array", []),
        ("top-null", None),
        ("top-bool-true", True),
        ("top-bool-false", False),
        ("top-int", 12345),
        ("top-negative-int", -987),
        ("top-float", 3.5),
        ("unordered-flat-keys", {"z": 1, "a": 2, "m": 3, "A": 4}),
        ("unordered-nested-objects", {"z": {"b": 1, "a": 2}, "a": {"d": 4, "c": {"f": 6, "e": 5}}}),
        ("unicode-codepoint-key-order", {"中": 1, "a": 2, "Z": 3, "😀": 4, "一": 5, "Ä": 6}),
        ("array-order-preserved", ["z", "a", 3, True, None]),
        ("array-string-numbers-become-numbers", ["10", "2", "001", "-3", "1.5"]),
        ("string-json-number", "123"),
        ("string-json-negative-int", "-12"),
        ("string-json-bool-true", "true"),
        ("string-json-bool-false", "false"),
        ("string-json-null", "null"),
        ("string-json-array", "[1,2]"),
        ("string-json-object-unsorted", '{"b":2,"a":1}'),
        ("string-json-double-encoded-obj", json.dumps('{"b":2,"a":1}')),
        ("string-nested-json-string", '"x"'),
        ("string-nested-number-string", '"123"'),
        ("string-json-with-whitespace", "  true \n"),
        ("ordinary-string", "abc"),
        ("string-chinese-and-html", "中文 <b>&amp;</b>"),
        ("string-json-failure-trailing-junk", "123abc"),
        ("dict-values-coerce-strings", {"sTrue": "true", "sNum": "42", "plain": "abc", "sObj": '{"k":"9"}'}),
        ("nested-mixed-array-and-dict", {"list": ['{"z":1,"a":"2"}', "true", "plain"], "empty": {}}),
        ("key-escaping-quotes-backslash", {'a"b': 1, "a\\b": 2, "<tag>": "<&>"}),
    ]
    for slug, value in sj_inputs:
        notes = None
        if slug == "array-order-preserved":
            notes = "数组顺序保持不排；但数组元素若为 JSON 字符串（如 'z' 非 JSON）仍按字符串处理。"
        add("sorted_json_stringify", f"sj-{slug}", {"value": value}, C.sorted_json_stringify(value), notes)

    # ------------------------------------------------------------------ #
    # 3. encode_uri_component: RFC3986 JS encodeURIComponent semantics.
    # ------------------------------------------------------------------ #
    uri_values = [
        ("empty", ""),
        ("ascii-plain", "abcXYZ0189"),
        ("space-is-percent20", "a b c  4"),
        ("sub-delims-preserved", "!'()*"),
        ("tilde-dot-underscore-hyphen", "~._-"),
        ("slash-encoded", "a/b/c/"),
        ("reserved-punct-all-encoded", ":?&#=+@"),
        ("plus-and-percent", "a+b%20c%"),
        ("comma-semicolon-dollar-brackets", ",;$/[]"),
        ("query-string", "key=value&next=/path with space#frag"),
        ("chinese-utf8", "中国移动云盘"),
        ("emoji-utf8", "🚀😀"),
        ("newline-and-tab-control", "line1\nline2\tcol"),
        ("nul-byte", "a\x00b"),
        ("already-encoded-percent", "%2F%20%2f"),
        ("long-chinese-filename-space-amp", "2026 年度中国移动云盘 备份资料 & 照片合集 (最终版) #1.zip"),
        ("mixed-safe-reserved", "a!b*c'd(e)f/g:h?i&j=k+l@m~n"),
    ]
    for slug, value in uri_values:
        add("encode_uri_component", f"uri-{slug}", {"value": value}, C.encode_uri_component(value))

    # ------------------------------------------------------------------ #
    # 4. cal_sign: percent-encode -> char-sort -> b64 -> nested MD5 upper.
    # ------------------------------------------------------------------ #
    cal_bodies = [
        ("empty-body", ""),
        ("empty-json-object", "{}"),
        ("simple-list-body", '{"pageSize":100,"parentFileId":"/"}'),
        ("chinese-body", '{"name":"中国移动测试文件夹","size":123}'),
        ("html-chars-body", '{"html":"<a>&</a>","v":1}'),
        ("special-chars-heavy", "!@#$%^&*()_+-=[]{}|;:'\",.<>/?`~\\\" \n\t"),
        ("unordered-numeric-keys", '{"10":"ten","2":"two","1":"one","b":"B","a":"A"}'),
        ("percent-and-plus-body", '{"q":"a+b%c%20","path":"/a/b"}'),
        ("already-json-dumped-html", C.json_dumps({"x": "<tag>&", "y": "中文"})),
        ("sorted-json-stringify-body", C.sorted_json_stringify({"z": "123", "a": {"k": True}})),
        ("long-payload-repeat", "abcXYZ019%" * 40),
        ("emoji-utf8-body", '{"emoji":"🚀😀","cn":"云盘"}'),
        ("spaces-and-case-sensitive", '{"A":"a","a":"A","b":" "}'),
        ("null-and-arrays", '{"data":null,"items":[1,true,"x"]}'),
    ]
    times = [
        "2026-12-23 22:00:00",
        "2026-12-23 22:00:01",
        "2026-01-01 00:00:00",
        "2026-02-28 23:59:59",
        "2026-12-24 08:30:15",
    ]
    rands = [
        "0123456789abcdef",
        "ABCDEFGHIJKLMNOP",
        "zyxwvutsrqponmlk",
        "a1b2c3d4e5f6g7h8",
    ]
    for i, (slug, body) in enumerate(cal_bodies):
        ts = times[i % len(times)]
        rand = rands[i % len(rands)]
        add("cal_sign", f"sign-{slug}", {"body": body, "ts": ts, "rand": rand}, C.cal_sign(body, ts, rand))
    for j in range(8):
        body = C.json_dumps({"idx": j, "name": f"批量校验 {j}", "pad": j * 7})
        ts = f"2026-11-{10 + j:02d} 12:34:{10 + j:02d}"
        rand = f"RAND{j:012d}"[:16]
        add("cal_sign", f"sign-extra-{j:02d}", {"body": body, "ts": ts, "rand": rand}, C.cal_sign(body, ts, rand))

    # ------------------------------------------------------------------ #
    # 5. crypto: AES-CBC / AES-ECB / PKCS7 / share AES-CBC.
    #    For decrypt ops expected is lowercase hex of unpadded plaintext.
    # ------------------------------------------------------------------ #
    cbc_plaintexts = [
        ("empty", b""),
        ("exact-16b", b"0123456789abcdef"),
        ("exact-32b", bytes(range(32))),
        ("non-multiple", b"hello 139 cloud, length!=16"),
        ("chinese-utf8", "中国移动云盘：个人云与家庭云协议测试 🚀".encode("utf-8")),
        ("binary-all-bytes", bytes(range(256))),
    ]
    for idx, (slug, plain) in enumerate(cbc_plaintexts):
        for key_label, key, iv in (
            ("key1-iv-fixed", KEY_CBC, IV_FIXED),
            ("range24-iv-alt", KEY_RANGE24, IV_ALT),
        ):
            cipher = C.aes_cbc_encrypt(plain, key, iv)
            cid = f"{slug}-{key_label}"
            add(
                "crypto",
                f"crypto-cbc-enc-{cid}",
                {
                    "op": "aes_cbc_encrypt_hex",
                    "keyId": "KEY_HEX_1" if key == KEY_CBC else "bytes_range_24",
                    "keyHex": key.hex(),
                    "ivHex": iv.hex(),
                    "plainHex": plain.hex(),
                },
                cipher.hex(),
            )
            add(
                "crypto",
                f"crypto-cbc-dec-{cid}",
                {
                    "op": "aes_cbc_decrypt_hex",
                    "keyId": "KEY_HEX_1" if key == KEY_CBC else "bytes_range_24",
                    "keyHex": key.hex(),
                    "ivHex": iv.hex(),
                    "cipherHex": cipher.hex(),
                },
                C.aes_cbc_decrypt(cipher, key, iv).hex(),
            )

    ecb_plaintexts = [
        ("empty", b""),
        ("exact-16b", b"0123456789abcdef"),
        ("non-multiple", b"inner thirdlogin authToken payload"),
        ("json-utf8", C.json_dumps({"account": SYNTH_ACCOUNT, "authToken": "SYNTH_TOKEN_FOR_ECB"}).encode("utf-8")),
        ("chinese-long", ("个人云响应内层加密块测试".encode("utf-8")) * 5),
    ]
    ecb_key = bytes.fromhex(KEY_ECB_HEX)
    for slug, plain in ecb_plaintexts:
        cipher_hex = ecb_encrypt_hex(plain, ecb_key)
        add(
            "crypto",
            f"crypto-ecb-dec-{slug}",
            {"op": "aes_ecb_decrypt_hex", "keyId": "KEY_HEX_2", "keyHex": KEY_ECB_HEX, "cipherHex": cipher_hex},
            C.aes_ecb_decrypt(bytes.fromhex(cipher_hex), ecb_key).hex(),
        )

    share_key = bytes.fromhex(KEY_SHARE_HEX)
    share_bodies = [
        ("share-list-plain", C.sorted_json_stringify({"getOutLinkInfoReq": {"linkID": "SYNTH_LINK", "pCaID": "root"}}).encode()),
        ("share-raw-chinese", "分享加密报文中文测试&<>".encode("utf-8")),
        ("share-empty", b""),
        ("share-16b", b"0123456789abcdef"),
        ("share-long", C.sorted_json_stringify({"a": [1, 2, 3], "z": "x" * 300}).encode()),
    ]
    for slug, plain in share_bodies:
        cipher = C.aes_cbc_encrypt(plain, share_key, IV_RANGE)
        add(
            "crypto",
            f"crypto-share-enc-{slug}",
            {"op": "share_cbc_encrypt_hex", "keyId": "SHARE_AES_KEY_HEX", "keyHex": KEY_SHARE_HEX, "ivHex": IV_RANGE.hex(), "plainHex": plain.hex()},
            cipher.hex(),
            "client.py 的 encrypted_post 对分享接口也使用同一 SHARE_AES_KEY_HEX 做 AES-CBC + PKCS7；真实请求 IV 随机生成并拼成 base64(iv + cipher)，响应若非明文 JSON 则 base64 解码后取前 16B 作 IV 解密。向量固定 IV 用于确定性对拍。",
        )
        add(
            "crypto",
            f"crypto-share-dec-{slug}",
            {"op": "share_cbc_decrypt_hex", "keyId": "SHARE_AES_KEY_HEX", "keyHex": KEY_SHARE_HEX, "ivHex": IV_RANGE.hex(), "cipherHex": cipher.hex()},
            C.aes_cbc_decrypt(cipher, share_key, IV_RANGE).hex(),
            "与 encrypted_post 的响应解密一致（AES-CBC + PKCS7 + 同一 SHARE_AES_KEY_HEX）；此处已剥离外层 IV，仅比较定长密文解密结果 hex。",
        )

    for n in (0, 1, 15, 16, 17, 31, 32):
        raw = bytes((i * 13 + 7) % 256 for i in range(n))
        add("crypto", f"crypto-pkcs7-pad-len-{n}", {"op": "pkcs7_pad_hex", "size": 16, "dataHex": raw.hex()}, C.pkcs7_pad(raw, 16).hex())

    # ------------------------------------------------------------------ #
    # 6. auth_codec: make_auth / auth_account / auth_expiry_ms.
    # ------------------------------------------------------------------ #
    auth_cases = [
        ("make-basic-mobile", {"op": "make_auth", "account": "13800138000", "token": "SYNTH|abc|def|1893456000000"}),
        ("make-email-account", {"op": "make_auth", "account": "user.name+tag@example.com", "token": "SYNTH.TOK|x|y|1700000000000"}),
        ("make-account-plus-special", {"op": "make_auth", "account": "acct+tag_01", "token": "SYNTH-Z9==|p|q|1893456000000|extra"}),
    ]
    for slug, inp in auth_cases:
        add("auth_codec", f"auth-{slug}", inp, make_auth_fn(inp["account"], inp["token"]))

    account_inputs = [
        ("account-valid", synth_auth("13800138000")),
        ("account-email", synth_auth("user.name@example.com")),
        ("account-with-colon-in-token", make_auth_fn("13800138000", "SYNTH|part2:with:colon|1893456000000")),
        ("account-not-pc-prefix", b64_text("foo:bar:baz")),
        ("account-only-two-fields", b64_text("pc:13800138000")),
        ("account-invalid-base64", "!!!!"),
        ("account-empty", ""),
        ("account-invalid-utf8", base64.b64encode(b"pc:\xff:tok").decode()),
    ]
    for slug, auth in account_inputs:
        add("auth_codec", f"auth-{slug}", {"op": "auth_account", "auth": auth}, C.auth_account(auth))

    def raw_auth(token: str, account: str = "13800138000") -> str:
        return base64.b64encode(f"pc:{account}:{token}".encode()).decode()

    expiry_inputs = [
        ("expiry-five-pipe-segments", raw_auth("synthvalA|abc|def|1893456000000|fifth")),
        ("expiry-four-pipe-segments", raw_auth("synthvalB|abc|def|1893456000000")),
        ("expiry-past-timestamp", raw_auth("synthvalC|abc|def|946684800000")),
        ("expiry-zero", raw_auth("synthvalD|abc|def|0")),
        ("expiry-non-numeric", raw_auth("synthvalE|abc|def|not-a-number")),
        ("expiry-float-string", raw_auth("synthvalF|abc|def|1893456000000.5")),
        ("expiry-non-base64-punct", "!!!!"),
        ("expiry-bad-base64-padding", "aGVsbG8"),
        ("expiry-insufficient-colon-fields", b64_text("pc:13800138000")),
        ("expiry-no-colons", b64_text("justonefield")),
        ("expiry-insufficient-pipe-fields", b64_text("pc:13800138000:synthvalG|abc|def")),
        ("expiry-empty-fields", b64_text("pc:13800138000:synth||")),
        ("expiry-whitespace-number", b64_text("pc:13800138000:synthvalH|abc|def| 1893456000000 ")),
        ("expiry-empty-string", ""),
    ]
    for slug, auth in expiry_inputs:
        add("auth_codec", f"auth-{slug}", {"op": "auth_expiry_ms", "auth": auth}, C.auth_expiry_ms(auth))

    # ------------------------------------------------------------------ #
    # 7. merge_cookies.
    # ------------------------------------------------------------------ #
    cookie_cases = [
        ("merge-new-cookie", "a=1; b=2", ["c=3"]),
        ("merge-overwrite-keeps-position", "a=1; b=2; c=3", ["b=20"]),
        ("merge-empty-value-ignored", "a=1; b=2", ["b=", "c=", "d=4"]),
        ("merge-attributes-dropped", "a=1", ["b=xyz; Path=/; HttpOnly; Secure; SameSite=None"]),
        ("merge-multiple-same-last-nonempty", "", ["a=1; Path=/", "a=2", "a=3; HttpOnly"]),
        ("merge-multiple-same-empty-does-not-clear", "a=old", ["a=new", "a="]),
        ("merge-equals-inside-value", "tok=abc==", ["other=x=y; Path=/"]),
        ("merge-existing-order-and-spaces", "  b =2 ; a=1  ; empty= ", ["c=3"]),
        ("merge-case-sensitive-keys", "Token=A", ["token=b"]),
        ("merge-empty-all", "", []),
        ("merge-existing-without-equals-ignored", "flag; a=1", ["flag; HttpOnly", "ok=1"]),
        ("merge-duplicate-in-existing-last-wins", "a=1; a=2; b=3", []),
    ]
    for slug, existing, set_cookies in cookie_cases:
        add("merge_cookies", f"cookie-{slug}", {"existing": existing, "setCookies": set_cookies}, C.merge_cookie_header(existing, set_cookies))

    # ------------------------------------------------------------------ #
    # 8. signed_headers_structure (strip dynamic Mcloud-Sign; no Content-Type).
    # ------------------------------------------------------------------ #
    sh_cases = [
        ("pn-web-object", "personal_new", "web", '{"a":1}'),
        ("pn-pc-object", "personal_new", "pc", '{"parentFileId":"/","name":"新建文件夹"}'),
        ("family-web-empty", "family", "web", "{}"),
        ("family-pc-chinese", "family", "pc", C.json_dumps({"catalogID": "123", "name": "家庭群"})),
        ("pn-web-html-body", "personal_new", "web", C.json_dumps({"q": "<>&"})),
        ("family-web-array-body", "family", "web", C.json_dumps([1, 2, "三"])),
    ]
    for idx, (slug, ctype, client_type, body) in enumerate(sh_cases):
        auth = synth_auth(f"1380013800{idx}", 1893456000000 + idx)
        cfg = {"authorization": auth, "type": ctype, "client_type": client_type}
        headers = C.CMCC139(cfg).signed_headers(body)
        mcloud_sign = headers.pop("Mcloud-Sign")
        parts = mcloud_sign.split(",")
        if len(parts) != 3 or C.cal_sign(body, parts[0], parts[1]) != parts[2]:
            raise AssertionError("Oracle produced malformed Mcloud-Sign")
        expected = {
            "requiredHeaders": headers,
            "dynamicHeaders": ["Mcloud-Sign"],
            "contentTypeExcluded": "Content-Type" not in headers,
        }
        add(
            "signed_headers_structure",
            f"sh-{slug}",
            {"body": body, "type": ctype, "client_type": client_type, "authorization": auth},
            expected,
            "Rust 比对 actual 时同样移除 Mcloud-Sign 后放入 requiredHeaders，并按上述结构组装。",
        )

    # ------------------------------------------------------------------ #
    # 9. login_extract -> list of [authorization, account, source].
    # ------------------------------------------------------------------ #
    a_auth = synth_auth("13800138000", 1893456000000)
    b_auth = make_auth_fn("13900139000", "SYNTHB|tok|xyz|1893456000000")
    c_auth = make_auth_fn("user.test@example.com", "SYNTHC|tok|xyz|1893456000000")
    phone_b64_plain = base64.b64encode(b"13800138000").decode().rstrip("=")
    email_b64 = base64.b64encode(b"user.test@example.com").decode()

    def ls_list(*dicts):
        return [dict(d) for d in dicts]

    login_cases = [
        ("basic-authorization-cookie", {"authorization": "Basic " + a_auth}, [], None),
        ("no-prefix-authorization-cookie", {"authorization": a_auth}, [], "不带 Basic 前缀时原样返回 base64 字符串作为 auth（不补 Basic）。"),
        ("urlencoded-authorization-not-recognized", {"authorization": quote(a_auth, safe="")}, [], "Python 原行为未先 unquote authorization，URL-encoded base64（含 %3D）不产出候选；增强支持 URL 解码属于有意偏离，需单列。"),
        ("urlencoded-basic-not-recognized", {"authorization": quote("Basic " + a_auth, safe="")}, [], "含 %20 前缀时既不匹配 basic 也不是合法 base64，Python 原行为不产出。"),
        ("orches-c-token-basic", {"ORCHES-C-TOKEN": "Basic " + b_auth}, [], None),
        ("orches-c-token-bare", {"ORCHES-C-TOKEN": b_auth}, [], None),
        ("uppercase-authorization-basic", {"AUTHORIZATION": "Basic " + c_auth}, [], None),
        ("logininfo-plain-json", {"logininfo": json.dumps({"account": "13800138000", "authToken": "SYNTHLI1|a|b|1893456000000"}, ensure_ascii=False)}, [], None),
        ("logininfo-double-json-encoded", {"logininfo": json.dumps(json.dumps({"account": "13800138000", "authToken": "SYNTHLI2|a|b|1893456000000"}))}, [], None),
        ("logininfo-urlencoded-json", {"logininfo": quote(json.dumps({"account": "user.test@example.com", "authToken": "SYNTHLI3|a|b|1893456000000"}), safe="")}, [], "logininfo 经 _json_field 先 unquote 再 json.loads，URL-encoded JSON 可识别；与 authorization 行为不同。"),
        ("simplify-account-token-key", {"ORCHES-I-ACCOUNT-SIMPLIFY": json.dumps({"accountPhone": "13900139000", "auth_token": "SYNTHS1|a|b|1893456000000"})}, [], None),
        ("auth-token-with-simplify-account", {"auth_token": "synthetic-cookie-token-001", "ORCHES-I-ACCOUNT-SIMPLIFY": json.dumps({"account": "13800138000"})}, [], None),
        ("auth-token-with-encrypt-b64-account", {"auth_token": "synthetic-cookie-token-002", "ORCHES-I-ACCOUNT-ENCRYPT": phone_b64_plain}, [], None),
        ("auth-token-with-encrypt-email", {"auth_token": "synthetic-cookie-token-003", "ORCHES-I-ACCOUNT-ENCRYPT": email_b64}, [], None),
        ("auth-token-no-account-no-candidate", {"auth_token": "synthetic-cookie-token-004", "logininfo": json.dumps({"authToken": "SYNTHLI4"})}, [], "有 authToken / auth_token 但无 account 时不产出第 2、3 类候选。"),
        ("logininfo-token-only-no-account", {"logininfo": json.dumps({"authToken": "SYNTHLI5"})}, [], None),
        ("localstorage-auth-token-fallback", {"ORCHES-I-ACCOUNT-ENCRYPT": phone_b64_plain}, ls_list({"auth_token": "synthetic-ls-token-005"}), "auth_token 优先取 cookies 同名值，缺失时回退 localStorage。"),
        ("email-account-in-logininfo", {"logininfo": json.dumps({"msisdn": "user.test@example.com", "token": "SYNTHLI6|a|b|1893456000000"})}, [], None),
        ("account-fallback-orches-c-account", {"auth_token": "synthetic-cookie-token-006", "ORCHES-C-ACCOUNT": b64_text("13900139000")}, [], None),
        ("invalid-base64-cookies-safe", {"authorization": "%%%invalid%%%", "ORCHES-C-TOKEN": "aGVsbG8", "ORCHES-I-ACCOUNT-ENCRYPT": "%%%"}, [], "非 Basic 分支有 try/except，非法 base64 不崩溃不产出。注意 Python 原代码 Basic 分支 line 144 未捕获 padding 异常（如 Basic %%% 会抛 binascii.Error）；跨语言向量避开该崩溃输入，Rust 端按 L0 单测要求对 Basic 非法 base64 也不 panic 并返回空候选（有意安全增强）。"),
        ("basic-valid-b64-non-pc", {"authorization": "Basic " + base64.b64encode("not-pc:xyz".encode()).decode()}, [], None),
        ("basic-valid-b64-non-utf8", {"authorization": "Basic " + base64.b64encode(b"\xff\xfe\xfa").decode()}, [], "Basic 后 base64 合法但解码非 UTF-8 / 非 pc: 前缀，errors=ignore 后不产出。"),
        ("non-pc-prefix-authorization-ignored", {"authorization": b64_text("sso:13800138000:token")}, [], None),
        ("priority-order-multiple-sources", {
            "authorization": "Basic " + a_auth,
            "ORCHES-C-TOKEN": "Basic " + b_auth,
            "logininfo": json.dumps({"account": "13800138000", "authToken": "SYNTHLI7|a|b|1893456000000"}),
            "auth_token": "synthetic-cookie-token-007",
        }, ls_list({"ORCHES-C-TOKEN": "Basic " + b_auth}), "同键 localStorage 覆盖 cookie（all_kv 合并顺序）；候选按 authorization→ORCHES-C-TOKEN→AUTHORIZATION→logininfo→auth_token 顺序。"),
        ("cross-source-account-token-pairing-quirk", {
            "logininfo": json.dumps({"account": "13800138000"}),
            "ORCHES-I-ACCOUNT-SIMPLIFY": json.dumps({"account": "13900139000", "authToken": "SYNTHQ|a|b|1893456000000"}),
        }, [], "Python 先选定首个非空 account（logininfo 优先），随后循环每个来源只取 token 并与该共享 account 配对；如实记录原行为。"),
        ("empty-inputs", {}, [], None),
    ]
    for slug, cookies, local_storages, notes in login_cases:
        expected = [[auth, acct, src] for auth, acct, src in B.extract_candidates(cookies, local_storages)]
        add("login_extract", f"login-{slug}", {"cookies": cookies, "localStorages": local_storages}, expected, notes)

    # ------------------------------------------------------------------ #
    # 10. link_expiration_bounds: only time-invariant 0.0 / 840.0 outcomes.
    # ------------------------------------------------------------------ #
    link_urls = [
        ("expired-2020-default-ttl", "https://cdn.example.test/file.bin?X-Amz-Date=20200101T000000Z&X-Amz-Expires=600"),
        ("expired-2020-short-ttl", "https://cdn.example.test/a?b=1&X-Amz-Expires=1&X-Amz-Date=20200101T000000Z"),
        ("expired-zero-ttl", "https://cdn.example.test/a?X-Amz-Date=20200101T000000Z&X-Amz-Expires=0"),
        ("expired-negative-ttl", "https://cdn.example.test/a?X-Amz-Date=20200101T000000Z&X-Amz-Expires=-100"),
        ("no-query-params", "https://cdn.example.test/file.bin"),
        ("empty-query", "https://cdn.example.test/file.bin?"),
        ("only-amz-date", "https://cdn.example.test/file.bin?X-Amz-Date=20200101T000000Z"),
        ("only-amz-expires", "https://cdn.example.test/file.bin?X-Amz-Expires=600"),
        ("invalid-date-format", "https://cdn.example.test/file.bin?X-Amz-Date=2020-01-01&X-Amz-Expires=600"),
        ("invalid-expires-string", "https://cdn.example.test/file.bin?X-Amz-Date=20200101T000000Z&X-Amz-Expires=abc"),
        ("lowercase-amz-keys-not-matched", "https://cdn.example.test/file.bin?x-amz-date=20200101T000000Z&x-amz-expires=600"),
        ("first-duplicate-amz-date-wins", "https://cdn.example.test/file.bin?X-Amz-Date=20200101T000000Z&X-Amz-Date=29990101T000000Z&X-Amz-Expires=60"),
        ("unrelated-query-params", "https://cdn.example.test/file.bin?token=SYNTH_PUBLIC_LINK_TOKEN&foo=bar"),
        ("expired-in-fragment-only", "https://cdn.example.test/file.bin#X-Amz-Date=20200101T000000Z&X-Amz-Expires=600"),
    ]
    for slug, url in link_urls:
        add("link_expiration_bounds", f"linkexp-{slug}", {"url": url}, C.link_expiration(url))

    return cases


def main() -> int:
    before = _config_fingerprint()
    cases = build_cases()
    after = _config_fingerprint()
    if before != after:
        raise RuntimeError("Refusing to write: ~/.cmcc139.json changed during generation")

    doc = {
        "meta": {
            "source": "client.py",
            "count": len(cases),
            "generatedBy": "scripts/gen_vectors.py",
        },
        "cases": cases,
    }
    OUTPUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(doc, ensure_ascii=False, indent=2) + "\n"
    OUTPUT_PATH.write_text(text, encoding="utf-8")

    counts: dict[str, int] = {}
    for item in cases:
        counts[item["kind"]] = counts.get(item["kind"], 0) + 1
    print(f"Wrote {len(cases)} cases -> {OUTPUT_PATH}")
    for kind in sorted(counts):
        print(f"  {kind}: {counts[kind]}")
    print(f"  config untouched: {_config_fingerprint() == before}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

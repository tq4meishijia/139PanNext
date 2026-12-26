#!/usr/bin/env python3
"""Real Tauri WebView2 window E2E suite for 139PanNext (Playwright over CDP).

Run with the prepared isolated interpreter (standard library + playwright only):
  C:/tmp/cmcc139-setup/venv-e2e/Scripts/python.exe tests/e2e/run_e2e.py \
      --exe path/to/139PanNext.exe

  C:/tmp/cmcc139-setup/venv-e2e/Scripts/python.exe tests/e2e/run_e2e.py \
      --attach 9229

Contract sources (read-only):
  docs/IPC_CONTRACT.md (v1.0 camelCase commands/types/events, ERR_* prefixes)
  DESIGN.md section 7 (fixed data-testid list)

Safety:
  - Never modifies/deletes ~/.cmcc139.json (mtime/size/SHA256 checked in memory).
  - Never deletes cloud items outside this run's own root folder /139pannext-e2e-<runid>.
  - Never touches /test/test-1gb.bin except read-only URL lookup and download to local disk.
  - Never writes authorization, tokens, rpc-secret or signed URL queries to evidence.
"""
from __future__ import annotations

import argparse
import base64
import ctypes
from ctypes import wintypes
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import random
import re
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from local_http import LocalContentServer, sha256_file  # noqa: E402
from playwright.sync_api import Error as PlaywrightError  # noqa: E402
from playwright.sync_api import sync_playwright  # noqa: E402

PROJECT_ROOT = SCRIPT_DIR.parent.parent
LEGACY_CONFIG_PATH = Path.home() / ".cmcc139.json"
CREATE_NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
EMOJI_RE = re.compile(
    "["
    "\U0001F300-\U0001FAFF"
    "\U0001F1E6-\U0001F1FF"
    "]"
)
EXPLICIT_EMOJI = set("📁📂📄🗂📦⬇⬆✅❌✨🚀🔒🔍⚙📥📤⚠")


# --------------------------------------------------------------------------- #
# Basic exceptions and redaction
# --------------------------------------------------------------------------- #

class SkipStep(Exception):
    def __init__(self, reason: str, kind: str = "boundary") -> None:
        super().__init__(reason)
        self.kind = kind


class IpcError(Exception):
    def __init__(self, command: str, message: str) -> None:
        self.command = command
        self.message = message
        super().__init__(f"{command}: {message}")


def redact_url_summary(url: str) -> str:
    try:
        u = urllib.parse.urlsplit(url)
        return f"{u.scheme}://{u.netloc}{u.path[:60]}"
    except Exception:
        return "<invalid-url>"


def redact_text(text, secrets: list[str] | tuple[str, ...] = ()) -> str:
    s = "" if text is None else str(text)
    for secret in secrets:
        if secret and len(secret) >= 8:
            s = s.replace(secret, "<REDACTED_SECRET>")
    s = re.sub(r"Basic\s+[A-Za-z0-9+/=]{12,}", "Basic <REDACTED>", s, flags=re.IGNORECASE)

    def _strip_url_query(match):
        raw = match.group(0)
        try:
            u = urllib.parse.urlsplit(raw)
            tail = " (query redacted)" if u.query else ""
            return f"{u.scheme}://{u.netloc}{u.path[:80]}{tail}"
        except Exception:
            return "<url redacted>"

    s = re.sub(r"https?://[^\s\"'<>]+", _strip_url_query, s)
    return s


def legacy_fingerprint(path: Path = LEGACY_CONFIG_PATH) -> tuple:
    if not path.exists():
        return (False, 0, 0, "")
    st = path.stat()
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return (True, st.st_mtime_ns, st.st_size, digest.hexdigest())


def find_key_paths(obj, target_key: str, prefix: str = "") -> list[tuple[str, object]]:
    hits: list[tuple[str, object]] = []
    if isinstance(obj, dict):
        for key, val in obj.items():
            here = f"{prefix}.{key}" if prefix else str(key)
            if key == target_key:
                hits.append((here, val))
            hits.extend(find_key_paths(val, target_key, here))
    elif isinstance(obj, list):
        for idx, val in enumerate(obj):
            hits.extend(find_key_paths(val, target_key, f"{prefix}[{idx}]"))
    return hits


def norm_path(p: str) -> str:
    return os.path.normcase(os.path.normpath(str(p).strip().strip('"')))


def no_proxy_opener():
    return urllib.request.build_opener(urllib.request.ProxyHandler({}))


# --------------------------------------------------------------------------- #
# Windows Toolhelp32 process snapshots and command lines (read-only except A07 kill)
# --------------------------------------------------------------------------- #

class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("th32DefaultHeapID", ctypes.POINTER(ctypes.c_ulong)),
        ("th32ModuleID", wintypes.DWORD),
        ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD),
        ("pcPriClassBase", wintypes.LONG),
        ("dwFlags", wintypes.DWORD),
        ("szExeFile", wintypes.WCHAR * 260),
    ]


def snapshot_processes() -> list[dict]:
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32FirstW.restype = wintypes.BOOL
    kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32W)]
    kernel32.Process32NextW.restype = wintypes.BOOL
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel32.CloseHandle.restype = wintypes.BOOL

    snap = kernel32.CreateToolhelp32Snapshot(0x00000002, 0)  # TH32CS_SNAPPROCESS
    invalid = ctypes.cast(ctypes.c_void_p(-1), wintypes.HANDLE).value
    if not snap or snap == invalid:
        raise OSError(ctypes.get_last_error(), "CreateToolhelp32Snapshot failed")
    rows: list[dict] = []
    try:
        entry = PROCESSENTRY32W()
        entry.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = kernel32.Process32FirstW(snap, ctypes.byref(entry))
        while ok:
            rows.append(
                {
                    "pid": int(entry.th32ProcessID),
                    "ppid": int(entry.th32ParentProcessID),
                    "name": str(entry.szExeFile),
                }
            )
            ok = kernel32.Process32NextW(snap, ctypes.byref(entry))
    finally:
        kernel32.CloseHandle(snap)
    return rows


def process_cmdline(pid: int) -> str:
    script = (
        f"(Get-CimInstance Win32_Process -Filter 'ProcessId={int(pid)}' "
        "-ErrorAction SilentlyContinue).CommandLine"
    )
    try:
        proc = subprocess.run(
            ["powershell", "-NoProfile", "-Command", script],
            capture_output=True,
            text=True,
            timeout=15,
            creationflags=CREATE_NO_WINDOW,
        )
        return (proc.stdout or "").strip()
    except Exception:
        return ""


def process_descendants(root_pid: int, rows: list[dict] | None = None) -> set[int]:
    rows = rows if rows is not None else snapshot_processes()
    children: dict[int, list[int]] = {}
    for row in rows:
        children.setdefault(row["ppid"], []).append(row["pid"])
    result: set[int] = set()
    stack = [int(root_pid)]
    while stack:
        cur = stack.pop()
        for child in children.get(cur, []):
            if child not in result and child != root_pid:
                result.add(child)
                stack.append(child)
    return result


def terminate_process_tree_leaf(pid: int) -> None:
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel32.OpenProcess.restype = wintypes.HANDLE
    kernel32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
    kernel32.TerminateProcess.restype = wintypes.BOOL
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
    handle = kernel32.OpenProcess(0x0001, False, int(pid))  # PROCESS_TERMINATE
    if not handle:
        raise OSError(ctypes.get_last_error(), f"OpenProcess failed for pid={pid}")
    try:
        if not kernel32.TerminateProcess(handle, 1):
            raise OSError(ctypes.get_last_error(), f"TerminateProcess failed for pid={pid}")
    finally:
        kernel32.CloseHandle(handle)


def extract_rpc_secret(cmdline: str) -> str | None:
    m = re.search(r'--rpc-secret(?:=|\s+)(?:"([^"]+)"|([^\s"]+))', cmdline or "")
    if not m:
        return None
    return m.group(1) or m.group(2)


def extract_rpc_port(cmdline: str) -> int | None:
    m = re.search(r"--rpc-listen-port(?:=|\s+)(\d+)", cmdline or "")
    return int(m.group(1)) if m else None


def aria2_pids(rows: list[dict] | None = None) -> set[int]:
    rows = rows if rows is not None else snapshot_processes()
    return {r["pid"] for r in rows if r["name"].lower() == "aria2c.exe"}


def find_tauri_app_pid() -> int | None:
    script = (
        "Get-Process -Name '139PanNext' -ErrorAction SilentlyContinue | "
        "Where-Object { $_.MainWindowHandle -ne 0 } | "
        "Select-Object -First 1 -ExpandProperty Id"
    )
    try:
        out = subprocess.run(
            ["powershell", "-NoProfile", "-Command", script],
            capture_output=True,
            text=True,
            timeout=15,
            creationflags=CREATE_NO_WINDOW,
        ).stdout.strip()
        return int(out.splitlines()[0].strip()) if out else None
    except Exception:
        return None


class Aria2Tracker:
    def __init__(self) -> None:
        self.baseline_aria2 = aria2_pids()
        self.app_pid: int | None = None
        self.rpc_secret: str | None = None  # memory-only, never persisted

    def new_aria2_since_start(self) -> set[int]:
        return aria2_pids() - self.baseline_aria2

    def owned_candidates(self) -> list[dict]:
        rows = snapshot_processes()
        aria_rows = [r for r in rows if r["name"].lower() == "aria2c.exe"]
        descendants = process_descendants(self.app_pid, rows) if self.app_pid else set()
        owned: list[dict] = []
        for row in aria_rows:
            cmd = process_cmdline(row["pid"])
            if row["pid"] in descendants:
                owned.append({"pid": row["pid"], "cmd": cmd, "byDescendant": True})
            elif row["pid"] not in self.baseline_aria2:
                # Start-time difference set: require an aria2 RPC listener argument so
                # unrelated software launched by the user is never killed in A07.
                if extract_rpc_port(cmd) is not None or "--rpc-listen-port" in cmd:
                    owned.append({"pid": row["pid"], "cmd": cmd, "byDescendant": False})
        for item in owned:
            secret = extract_rpc_secret(item["cmd"])
            if secret:
                self.rpc_secret = secret
        return owned


# --------------------------------------------------------------------------- #
# Playwright / Tauri invocation helpers
# --------------------------------------------------------------------------- #

INVOKE_JS = r"""
({ command, args, timeoutMs }) => {
  return new Promise((resolve) => {
    const bridge = window.__TAURI_INTERNALS__ || (window.__TAURI__ && window.__TAURI__.core);
    if (!bridge || typeof bridge.invoke !== 'function') {
      resolve({ __e2eError: 'Tauri invoke bridge missing on window' });
      return;
    }
    const timer = setTimeout(() => resolve({ __e2eTimeout: true }), timeoutMs);
    Promise.resolve(bridge.invoke(command, args || {})).then(
      (value) => {
        clearTimeout(timer);
        resolve({ __e2eValue: value === undefined ? null : value });
      },
      (err) => {
        clearTimeout(timer);
        const msg = typeof err === 'string' ? err : (err && err.message ? err.message : String(err));
        resolve({ __e2eError: msg });
      }
    );
  });
}
"""


def parse_rgb(color: str) -> tuple[int, int, int] | None:
    m = re.search(r"rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)", color or "")
    return (int(m.group(1)), int(m.group(2)), int(m.group(3))) if m else None


class E2EContext:
    def __init__(self, args: argparse.Namespace, evidence_dir: Path, legacy_fp: tuple) -> None:
        self.args = args
        self.scale = float(args.timeout_scale)
        self.ui_timeout_ms = int(args.ui_timeout_ms)
        self.evidence_dir = evidence_dir
        self.evidence_dir.mkdir(parents=True, exist_ok=True)
        self.legacy_fp = legacy_fingerprint()
        assert self.legacy_fp == legacy_fp

        now = datetime.now()
        self.run_id = now.strftime("%Y%m%dT%H%M%S") + "-" + "".join(random.choice("abcdef0123456789") for _ in range(4))
        self.run_prefix = f"139pannext-e2e-{self.run_id}"
        self.remote_root_name = self.run_prefix
        self.remote_root_path = "/" + self.remote_root_name

        self.run_tmp = Path("C:/tmp") / f"pannext-e2e-{self.run_id}"
        self.upload_src = self.run_tmp / "upload-src"
        self.dir_a = self.run_tmp / "dirA"
        self.dir_b = self.run_tmp / "dirB"
        self.big_dir = self.run_tmp / "big"
        self.cloud_dl_dir = self.run_tmp / "cloud-dl"
        for d in (self.run_tmp, self.upload_src, self.dir_a, self.dir_b, self.big_dir, self.cloud_dl_dir):
            d.mkdir(parents=True, exist_ok=True)

        self.playwright = None
        self.browser = None
        self.page = None
        self.proc: subprocess.Popen | None = None
        self.app_pid: int | None = None
        self.launched_by_script = args.exe is not None
        self.cdp_port: int | None = args.attach
        self.tracker = Aria2Tracker()
        self.server: LocalContentServer | None = None
        self.fixtures: dict[str, dict] = {}

        self.flags: dict = {"logged_in": False, "cloud_blocked_reason": None}
        self.secrets: list[str] = []  # memory-only secrets for redaction
        self.test_gids: set[str] = set()
        self.baseline_download_gids: set[str] = set()
        self.upload_task_ids: set[str] = set()
        self.backup_settings: dict | None = None
        self.remote_root_created = False
        self.uploaded_cloud_names: list[str] = []
        self.a05_gid: str | None = None
        self.a05_fixture: dict | None = None
        self.settings_restored_via_ui = False
        self.last_green_msg_info: dict | None = None
        # Load legacy auth substrings into memory-only redaction set from the very start.
        if LEGACY_CONFIG_PATH.is_file():
            try:
                legacy_obj = json.loads(LEGACY_CONFIG_PATH.read_text(encoding="utf-8"))
                for _, val in find_key_paths(legacy_obj, "authorization"):
                    if isinstance(val, str) and len(val.strip()) >= 12:
                        raw_s = val.strip()
                        b64_s = raw_s[6:].strip() if raw_s.lower().startswith("basic ") else raw_s
                        self.secrets.extend([val, raw_s, b64_s])
            except Exception:
                pass

        self.current_evidence: list[str] = []
        self.current_warnings: list[str] = []

    def t(self, seconds: float) -> float:
        return seconds * self.scale

    def tid(self, testid: str):
        return self.get_page().get_by_test_id(testid)

    def get_page(self):
        if self.page is not None and not self.page.is_closed():
            return self.page
        self.page = self._find_main_page(timeout_s=20)
        return self.page

    def invoke(self, command: str, args: dict | None = None, timeout_s: float = 60):
        page = self.get_page()
        try:
            result = page.evaluate(
                INVOKE_JS,
                {"command": command, "args": args or {}, "timeoutMs": int(timeout_s * 1000)},
            )
        except PlaywrightError as exc:
            raise IpcError(command, redact_text(str(exc), self.secrets)) from None
        if not isinstance(result, dict):
            raise IpcError(command, "Invoke bridge returned non-object result")
        if result.get("__e2eTimeout"):
            raise IpcError(command, f"Invoke timed out after {timeout_s:.0f}s")
        if "__e2eError" in result:
            raise IpcError(command, redact_text(result["__e2eError"], self.secrets))
        return result.get("__e2eValue")

    def click(self, locator, desc: str = "", timeout_ms: int | None = None) -> None:
        timeout = timeout_ms if timeout_ms is not None else self.ui_timeout_ms
        try:
            locator.wait_for(state="visible", timeout=timeout)
            locator.scroll_into_view_if_needed(timeout=timeout)
            locator.click(timeout=timeout)
        except PlaywrightError as exc:
            raise AssertionError(f"UI click failed ({desc or 'testid'}): {redact_text(exc, self.secrets)}") from None

    def fill(self, locator, value: str, desc: str = "", timeout_ms: int | None = None) -> None:
        timeout = timeout_ms if timeout_ms is not None else self.ui_timeout_ms
        try:
            locator.wait_for(state="visible", timeout=timeout)
            locator.scroll_into_view_if_needed(timeout=timeout)
            locator.fill(str(value), timeout=timeout)
        except PlaywrightError as exc:
            raise AssertionError(f"UI fill failed ({desc}): {redact_text(exc, self.secrets)}") from None

    def screenshot(self, filename: str) -> str:
        target = self.evidence_dir / filename
        try:
            page = self.get_page()
            page.bring_to_front()
            page.wait_for_timeout(150)
            page.screenshot(path=str(target), full_page=False, timeout=15000)
            if filename not in self.current_evidence:
                self.current_evidence.append(filename)
        except Exception as exc:
            self.current_warnings.append(f"截图失败 {filename}: {redact_text(exc, self.secrets)}")
        return filename

    def write_evidence(self, filename: str, text: str) -> str:
        safe = redact_text(text, self.secrets)
        (self.evidence_dir / filename).write_text(safe, encoding="utf-8")
        if filename not in self.current_evidence:
            self.current_evidence.append(filename)
        return filename

    def warn(self, message: str) -> None:
        self.current_warnings.append(redact_text(message, self.secrets))

    def _find_main_page(self, timeout_s: float = 45):
        assert self.browser is not None
        deadline = time.monotonic() + timeout_s
        last_urls: list[str] = []
        while time.monotonic() < deadline:
            candidates = []
            for ctx in self.browser.contexts:
                for page in ctx.pages:
                    if page.is_closed():
                        continue
                    try:
                        url = page.url or ""
                    except Exception:
                        continue
                    if url.startswith("devtools://") or url == "about:blank":
                        continue
                    last_urls = list(dict.fromkeys(last_urls + [redact_url_summary(url)]))[-10:]
                    title = ""
                    try:
                        title = page.title() or ""
                    except Exception:
                        pass
                    score = 0
                    if "tauri.localhost" in url:
                        score += 40
                    if "127.0.0.1" in url or "localhost" in url:
                        score += 15
                    if "139PanNext" in title:
                        score += 30
                    if score > 0:
                        candidates.append((score, page))
            if candidates:
                candidates.sort(key=lambda x: x[0], reverse=True)
                page = candidates[0][1]
                try:
                    page.wait_for_selector("body", state="attached", timeout=3000)
                    ok = page.evaluate(
                        "() => !!document.getElementById('app') && document.getElementById('app').children.length > 0"
                    )
                    if ok:
                        page.set_default_timeout(self.ui_timeout_ms)
                        return page
                except Exception:
                    pass
            time.sleep(0.5)
        raise AssertionError(f"Could not find loaded Tauri main window page; seen={last_urls}")

    def wait_until(self, predicate, timeout_s: float, desc: str, interval: float = 0.5):
        deadline = time.monotonic() + self.t(timeout_s)
        last_error = None
        while time.monotonic() < deadline:
            try:
                val = predicate()
                if val:
                    return val
            except AssertionError:
                raise  # Definitive failure (e.g. task status=error) must fail immediately, not after timeout.
            except (IpcError, PlaywrightError, OSError) as exc:  # transient transport errors retried
                last_error = redact_text(exc, self.secrets)
            try:
                self.get_page().wait_for_timeout(int(interval * 1000))
            except Exception:
                time.sleep(interval)
        raise AssertionError(f"等待超时 ({self.t(timeout_s):.1f}s): {desc}; lastError={last_error}")

    def ensure_files_root_ui(self) -> None:
        self.click(self.tid("nav-files"), "nav-files")
        # Root breadcrumb item has data-path="/" per DESIGN section 7.2.
        root_crumb = self.get_page().locator('[data-testid="breadcrumb-item"][data-path="/"]')
        if root_crumb.count() == 0:
            root_crumb = self.tid("breadcrumb-item").first
        self.click(root_crumb.first, "breadcrumb root")

    def ensure_root_folder_ui(self) -> None:
        self.ensure_files_root_ui()
        row = self.file_row(self.remote_root_name)
        self.wait_until(lambda: row.count() > 0 and row.first.is_visible(), 30, "云盘根目录出现专属测试文件夹")
        self.click(row.first, f"enter {self.remote_root_name}")
        # If single click only selected, double-click explicitly.
        page = self.get_page()
        crumb_text = self.tid("breadcrumb").inner_text(timeout=5000)
        if self.remote_root_name not in crumb_text:
            try:
                row.first.dblclick(timeout=5000)
            except PlaywrightError:
                pass
        self.wait_until(
            lambda: self.remote_root_name in self.tid("breadcrumb").inner_text(timeout=3000),
            20,
            "面包屑进入专属测试文件夹",
        )

    def file_row(self, name: str):
        return self.get_page().locator(f'[data-testid="file-row"][data-name="{name}"]')

    def download_row(self, gid: str):
        return self.get_page().locator(f'[data-testid="download-task-row"][data-gid="{gid}"]')

    def list_downloads(self) -> list[dict]:
        res = self.invoke("list_downloads")
        assert isinstance(res, list), "list_downloads must return array"
        return res

    def download_by_gid(self, gid: str) -> dict | None:
        for task in self.list_downloads():
            if task.get("gid") == gid:
                return task
        return None

    def wait_download(self, gid: str, wanted: tuple[str, ...], timeout_s: float, fail_on_error: bool = True) -> dict:
        def probe():
            task = self.download_by_gid(gid)
            if not task:
                return None
            if fail_on_error and task.get("status") == "error" and "error" not in wanted:
                raise AssertionError(
                    f"下载任务进入 error: {task.get('errorMessage') or task.get('errorCode')}"
                )
            return task if task.get("status") in wanted else None

        return self.wait_until(probe, timeout_s, f"下载任务 {gid} 状态进入 {wanted}")

    def create_local_files(self) -> None:
        small_path = self.upload_src / f"upload-small-{self.run_id}.bin"
        multi_path = self.upload_src / f"upload-multi-{self.run_id}.bin"
        rng = random.Random(20261223)
        with open(small_path, "wb") as fh:
            fh.write(rng.randbytes(2 * 1024 * 1024))
        chunk = rng.randbytes(1024 * 1024)
        with open(multi_path, "wb") as fh:
            # 110 MiB (> 100 MiB single-part boundary), fast block writes with varying prefix.
            written = 0
            index = 0
            target = 110 * 1024 * 1024
            while written < target:
                size = min(len(chunk), target - written)
                block = (index.to_bytes(4, "little") + chunk[: size - 4]) if size > 4 else chunk[:size]
                fh.write(block)
                written += size
                index += 1
        assert small_path.stat().st_size == 2 * 1024 * 1024
        assert multi_path.stat().st_size == 110 * 1024 * 1024


# --------------------------------------------------------------------------- #
# Generic UI workflows
# --------------------------------------------------------------------------- #

def ui_mkdir(ctx: E2EContext, name: str) -> None:
    ctx.click(ctx.tid("new-folder-btn"), "new-folder-btn")
    ctx.fill(ctx.tid("mkdir-input"), name, "mkdir-input")
    ctx.click(ctx.tid("mkdir-confirm"), "mkdir-confirm")
    ctx.wait_until(lambda: ctx.file_row(name).count() > 0 and ctx.file_row(name).first.is_visible(), 40, f"列表出现新建文件夹 {name}")


def ui_open_folder(ctx: E2EContext, name: str) -> None:
    row = ctx.file_row(name).first
    row.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    row.scroll_into_view_if_needed(timeout=ctx.ui_timeout_ms)
    row.dblclick(timeout=ctx.ui_timeout_ms)
    ctx.wait_until(lambda: name in ctx.tid("breadcrumb").inner_text(timeout=3000), 20, f"面包屑出现 {name}")


def select_domain_ui(ctx: E2EContext, domain: str) -> None:
    sel = ctx.tid("storage-domain-select")
    tag = sel.evaluate("el => el.tagName.toLowerCase()")
    if tag == "select":
        sel.select_option(value=domain, timeout=ctx.ui_timeout_ms)
    else:
        ctx.click(sel, "storage-domain-select")
        opt = ctx.get_page().locator(f'[data-testid="storage-domain-option"][data-value="{domain}"]').first
        ctx.click(opt, f"storage-domain-option {domain}")


def _settings_dialog_fields_settled(ctx: E2EContext) -> None:
    def ready():
        inp = ctx.tid("default-download-path-input")
        if not inp.is_visible():
            return False
        path_val = inp.input_value(timeout=3000)
        dl_val = ctx.tid("download-concurrency-input").input_value(timeout=3000)
        backend = ctx.invoke("get_transfer_settings")
        if not path_val or not dl_val:
            return False
        return (
            int(dl_val) == int(backend["downloadConcurrency"])
            and norm_path(path_val) == norm_path(backend["defaultDownloadDir"])
        )

    ctx.wait_until(ready, 10, "设置弹窗已加载后端持久化字段")


def open_settings_ui(ctx: E2EContext) -> None:
    already_open = ctx.tid("download-concurrency-input").is_visible()
    if not already_open:
        ctx.click(ctx.tid("settings-entry-btn"), "settings-entry-btn")
        ctx.tid("download-concurrency-input").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
        _settings_dialog_fields_settled(ctx)


def _toasts_texts(ctx: E2EContext) -> list[str]:
    loc = ctx.get_page().locator('[data-testid="toast-item"]:visible')
    out = []
    for i in range(min(loc.count(), 12)):
        try:
            out.append(loc.nth(i).inner_text(timeout=1000))
        except Exception:
            pass
    return out


def ui_save_valid_settings(
    ctx: E2EContext,
    download: int | None = None,
    upload: int | None = None,
    default_dir: str | None = None,
) -> tuple[list[str], bool]:
    """Use the real settings dialog and verify modal close + success toast."""
    open_settings_ui(ctx)
    if download is not None:
        inp = ctx.tid("download-concurrency-input")
        ctx.fill(inp, str(download), "download-concurrency-input")
        inp.press("Tab")
    if upload is not None:
        inp = ctx.tid("upload-concurrency-input")
        ctx.fill(inp, str(upload), "upload-concurrency-input")
        inp.press("Tab")
    green_msg_info = None
    if default_dir is not None:
        ctx.fill(ctx.tid("default-download-path-input"), default_dir, "default-download-path-input")
        ctx.get_page().wait_for_timeout(150)
        ctx.click(ctx.tid("validate-path-btn"), "validate-path-btn")
        ctx.get_page().wait_for_timeout(150)
        ctx.wait_until(
            lambda: (lambda info: info["text"] and "正在检查" not in info["text"] and ("有效" in info["text"] or "可写" in info["text"]))(path_msg_style(ctx)),
            10,
            "路径校验返回有效可写结果",
        )
        green_msg_info = path_msg_style(ctx)
        assert _color_is_green(green_msg_info), f"校验通过提示未显示绿色: {green_msg_info}"
        ctx.last_green_msg_info = green_msg_info
    ctx.click(ctx.tid("save-settings-btn"), "save-settings-btn")

    state = {"sawToast": False, "toasts": []}

    def done():
        state["toasts"] = _toasts_texts(ctx)
        if any(("生效" in t or "已保存" in t) for t in state["toasts"]):
            state["sawToast"] = True
        closed = not ctx.tid("download-concurrency-input").is_visible()
        return closed and state["sawToast"]

    ctx.wait_until(done, 20, "设置弹窗关闭且出现保存成功 Toast")
    return state["toasts"], True


def path_msg_style(ctx: E2EContext) -> dict:
    return ctx.tid("path-validation-msg").evaluate(
        """el => {
          const st = getComputedStyle(el);
          const kids = Array.from(el.querySelectorAll('*')).slice(0, 8).map(k => getComputedStyle(k).color);
          return { text: el.innerText.trim(), color: st.color, childColors: kids, className: String(el.className || '') };
        }"""
    )


def _color_is_red(info: dict) -> bool:
    colors = [info.get("color", "")] + list(info.get("childColors") or [])
    for c in colors:
        rgb = parse_rgb(c)
        if rgb and rgb[0] > rgb[1] + 25 and rgb[0] > rgb[2] + 15:
            return True
    return "danger" in (info.get("className") or "").lower() or "error" in (info.get("className") or "").lower()


def _color_is_green(info: dict) -> bool:
    colors = [info.get("color", "")] + list(info.get("childColors") or [])
    for c in colors:
        rgb = parse_rgb(c)
        if rgb and rgb[1] > rgb[0] + 8 and rgb[1] >= rgb[2] - 5:
            return True
    return "success" in (info.get("className") or "").lower()


def assert_disk_concurrency(ctx: E2EContext, dl: int, ul: int) -> dict:
    paths = ctx.invoke("get_app_paths")
    settings_path = Path(paths["settingsPath"])
    raw = settings_path.read_text(encoding="utf-8")
    data = json.loads(raw)
    dl_hits = find_key_paths(data, "downloadConcurrency")
    ul_hits = find_key_paths(data, "uploadConcurrency")
    assert dl_hits, f"settings.json ({settings_path}) 缺少 downloadConcurrency 字段"
    assert ul_hits, f"settings.json 缺少 uploadConcurrency 字段"
    assert all(v == dl for _, v in dl_hits), f"磁盘 downloadConcurrency 不等于 {dl}: {dl_hits}"
    assert all(v == ul for _, v in ul_hits), f"磁盘 uploadConcurrency 不等于 {ul}: {ul_hits}"
    return {
        "settingsPath": str(settings_path),
        "downloadPaths": [p for p, _ in dl_hits],
        "uploadPaths": [p for p, _ in ul_hits],
        "downloadConcurrency": dl,
        "uploadConcurrency": ul,
    }


def local_task_file(ctx: E2EContext, task: dict) -> Path:
    candidate = Path(task["dir"]) / task["out"]
    if candidate.exists():
        return candidate
    folder = Path(task["dir"])
    if folder.is_dir():
        matches = [
            p for p in folder.iterdir()
            if p.is_file() and not p.name.endswith(".aria2") and p.name.startswith(Path(task["out"]).stem[:12])
        ]
        if len(matches) == 1:
            return matches[0]
    raise AssertionError(f"本地下载文件不存在: {candidate}")


def local_ui_add_url_download(ctx: E2EContext, url: str, expected_dir: Path, filename: str) -> str:
    before_gids = {t["gid"] for t in ctx.list_downloads()}
    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.tid("download-manager-page").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    ctx.click(ctx.tid("add-link-btn"), "add-link-btn")
    ctx.fill(ctx.tid("download-url-input"), url, "download-url-input")
    save_input = ctx.tid("download-save-dir-input")
    save_input.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    prefill = save_input.input_value(timeout=3000)
    if not prefill or norm_path(prefill) != norm_path(str(expected_dir)):
        ctx.warn(f"添加 URL 对话框保存目录预填值 {prefill!r} 与默认目录不一致，显式填入期望目录 {expected_dir}")
        ctx.fill(save_input, str(expected_dir), "download-save-dir-input")
    ctx.click(ctx.tid("add-download-confirm-btn"), "add-download-confirm-btn")

    def find_new():
        for t in ctx.list_downloads():
            if t["gid"] not in before_gids and (t.get("name") == filename or t.get("out") == filename):
                return t
        return None

    task = ctx.wait_until(find_new, 25, f"list_downloads 出现新 URL 任务 {filename}")
    gid = task["gid"]
    ctx.test_gids.add(gid)
    row = ctx.download_row(gid)
    ctx.wait_until(lambda: row.count() > 0 and row.first.is_visible(), 15, f"UI 出现 gid={gid} 的下载行")
    return gid


# --------------------------------------------------------------------------- #
# Test steps A01 - A09
# --------------------------------------------------------------------------- #

def step_A01(ctx: E2EContext) -> str:
    page = ctx.get_page()
    ctx.tid("top-toolbar").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    page.evaluate("() => document.getElementById('app') && document.getElementById('app').children.length")
    assert page.evaluate("() => document.getElementById('app').children.length > 0"), "#app 为空，白屏"
    body_text = page.locator("body").inner_text(timeout=10000).strip()
    assert body_text, "页面 body 无文本（疑似白屏）"

    nav_ids = ["nav-files", "nav-downloads", "nav-uploads", "nav-shares"]
    for nid in nav_ids:
        loc = ctx.tid(nid).first
        loc.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
        assert loc.inner_text(timeout=3000).strip(), f"导航 {nid} 文本为空"

    emoji_hits = sorted({ch for ch in body_text if EMOJI_RE.match(ch) or ch in EXPLICIT_EMOJI})
    assert not emoji_hits, f"界面文本含 emoji 功能图标字符: {emoji_hits}"

    gradients = page.evaluate(
        """() => {
          const out = [];
          for (const el of Array.from(document.querySelectorAll('*')).slice(0, 2500)) {
            const bg = getComputedStyle(el).backgroundImage;
            if (bg && bg !== 'none' && bg.toLowerCase().includes('gradient')) out.push(bg);
          }
          return Array.from(new Set(out));
        }"""
    )
    css_gradient_rules = page.evaluate(
        """() => {
          const out = [];
          for (const sheet of Array.from(document.styleSheets || [])) {
            try {
              for (const rule of Array.from(sheet.cssRules || [])) {
                const text = rule.cssText || '';
                if (text.toLowerCase().includes('gradient')) out.push(text);
              }
            } catch (_) {}
          }
          return out;
        }"""
    )
    purple_pink = []
    for g in gradients + css_gradient_rules:
        low = g.lower()
        has_purple = any(k in low for k in ("purple", "violet", "#7c3aed", "#8b5cf6", "#a855f7", "#6366f1"))
        has_pink = any(k in low for k in ("pink", "magenta", "#ec4899", "#f472b6", "#e879f9", "#d946ef"))
        if has_purple and has_pink:
            purple_pink.append(g)
    assert not purple_pink, f"存在紫粉渐变: {purple_pink}"

    sec = ctx.invoke("get_security_info")
    assert sec.get("storageMode") == "dpapi", f"get_security_info.storageMode 非 dpapi: {sec.get('storageMode')}"
    ctx.screenshot("01-home.png")
    ctx.screenshot("home-initial.png")
    return (
        f"窗口无白屏；4 个一级导航可见；emoji 图标扫描 0 命中；渐变检查 {len(gradients)} 个均无紫粉组合；"
        f"get_security_info.storageMode=dpapi"
    )


def step_A02(ctx: E2EContext) -> str:
    status = ctx.invoke("get_status")
    fallback_used = False
    ui_detail = "已处于登录态，仍验证 UI 导入按钮"
    if True:
        try:
            ctx.click(ctx.tid("login-entry-btn"), "login-entry-btn")
            ctx.tid("login-dialog").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
            ctx.click(ctx.tid("login-tab-auth"), "login-tab-auth")
            ctx.tid("auth-input").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
            ctx.click(ctx.tid("import-legacy-btn"), "import-legacy-btn", timeout_ms=ctx.ui_timeout_ms)
            ctx.wait_until(
                lambda: ctx.invoke("get_status").get("loggedIn") is True,
                90,
                "点击「从旧版配置一键导入」后 get_status.loggedIn",
                interval=1.0,
            )
            ctx.wait_until(lambda: not ctx.tid("login-dialog").is_visible(), 12, "导入成功后登录弹窗自动关闭")
            ui_detail = "通过真实 UI 按钮「从旧版配置一键导入」完成导入且弹窗自动关闭"
        except Exception as exc:
            fallback_used = True
            ctx.warn(f"A02 UI 导入路径超时/失败，按允许口径 fallback 调 import_legacy_config：{redact_text(exc, ctx.secrets)}")
            try:
                ctx.get_page().reload(wait_until="domcontentloaded", timeout=30000)
            except Exception:
                pass
            status_after_fallback = ctx.invoke("import_legacy_config", timeout_s=120)
            assert isinstance(status_after_fallback, dict) and status_after_fallback.get("loggedIn") is True, (
                "import_legacy_config fallback 返回未登录"
            )
            ctx.get_page().reload(wait_until="domcontentloaded", timeout=30000)
            ctx.tid("top-toolbar").wait_for(state="visible", timeout=ctx.ui_timeout_ms)

    status = ctx.invoke("get_status")
    assert status.get("loggedIn") is True, f"get_status.loggedIn 不为 true: {status.get('loggedIn')}"
    assert str(status.get("account") or "").strip(), "get_status.account 为空"
    quota = ctx.invoke("get_quota", timeout_s=60)
    assert int(quota.get("total") or 0) > 0, f"容量 total 应 >0: {quota.get('total')}"

    ctx.flags["logged_in"] = True
    ctx.flags["cloud_blocked_reason"] = None
    try:
        ctx.click(ctx.tid("nav-files"), "nav-files")
        ctx.tid("quota-card").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
        quota_text = ctx.tid("quota-card").inner_text(timeout=5000)
        ctx.screenshot("02-home-logged-in.png")
        ctx.screenshot("home-logged-in-quota.png")
    except Exception as exc:
        quota_text = f"quota-card UI 读取警告: {exc}"
        ctx.warn(quota_text)
    masked = status.get("accountMasked") or ""
    return (
        f"{ui_detail}；loggedIn=true，account 非空（报告仅记脱敏账号 {masked}），quota.total={quota['total']} 字节；"
        f"fallbackUsed={fallback_used}；容量卡文本片段={quota_text[:80]!r}"
    )


def step_A03(ctx: E2EContext) -> str:
    if ctx.args.skip_destructive:
        raise SkipStep("已指定 --skip-destructive，跳过云端创建/重命名测试目录", kind="operator")
    notes: list[str] = []
    ctx.ensure_files_root_ui()
    ctx.flags["current_domain"] = "personal_new"

    # 1) Create dedicated root via real UI and verify via list_dir.
    if not ctx.file_row(ctx.remote_root_name).count():
        ui_mkdir(ctx, ctx.remote_root_name)
        ctx.remote_root_created = True
    else:
        ctx.remote_root_created = True
    root_listing = ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"})
    root_item = next((it for it in root_listing["items"] if it["name"] == ctx.remote_root_name), None)
    assert root_item and root_item.get("isDir") is True, "IPC list_dir 未验证到自建测试文件夹 isDir=true"

    # Enter test folder, breadcrumb back to root, re-enter.
    ui_open_folder(ctx, ctx.remote_root_name)
    ctx.screenshot("03-test-folder-open.png")
    ctx.ensure_files_root_ui()
    ctx.wait_until(lambda: ctx.file_row(ctx.remote_root_name).count() > 0, 20, "面包屑返回 / 后看到测试文件夹")
    ui_open_folder(ctx, ctx.remote_root_name)

    # Create child sub and rename it via context menu -> rename-input.
    ui_mkdir(ctx, "sub")
    sub_row = ctx.file_row("sub").first
    sub_row.scroll_into_view_if_needed(timeout=ctx.ui_timeout_ms)
    sub_row.click(button="right", timeout=ctx.ui_timeout_ms)
    ctx.tid("context-menu").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    rename_item = ctx.get_page().locator('[data-testid="context-menu-item"][data-action="rename"]').first
    ctx.click(rename_item, "context-menu-item[data-action=rename]")
    ctx.fill(ctx.tid("rename-input"), "sub-renamed", "rename-input")
    ctx.tid("rename-input").press("Enter")
    try:
        ren_confirm = ctx.tid("rename-confirm")
        if ren_confirm.is_visible():
            ctx.click(ren_confirm, "rename-confirm")
    except Exception:
        pass
    ctx.wait_until(
        lambda: ctx.file_row("sub-renamed").count() > 0 and ctx.file_row("sub-renamed").first.is_visible(),
        25,
        "重命名后列表出现 sub-renamed",
    )
    inner = ctx.invoke("list_dir", {"path": ctx.remote_root_path})
    inner_names = {it["name"] for it in inner["items"]}
    assert "sub-renamed" in inner_names and "sub" not in inner_names, f"IPC 列表重命名结果异常: {inner_names}"
    ctx.screenshot("03-rename-verified.png")

    # 2) Share page with empty input must not retain previous file rows.
    ctx.click(ctx.tid("nav-shares"), "nav-shares")
    ctx.tid("share-link-input").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    ctx.fill(ctx.tid("share-link-input"), "", "share-link-input")
    page = ctx.get_page()
    leftover = page.evaluate(
        """(names) => Array.from(document.querySelectorAll('[data-testid="file-row"]'))
             .map(el => el.getAttribute('data-name') || '')
             .filter(name => names.includes(name))""",
        [ctx.remote_root_name, "sub", "sub-renamed"],
    )
    assert not leftover, f"分享空输入态残留旧文件行: {leftover}"
    ctx.screenshot("03-share-empty.png")
    notes.append("分享链接页空输入无旧文件行残留")

    # 3) personal legacy domain boundary: verify backend list_dir and UI error + no stale rows.
    ctx.click(ctx.tid("nav-files"), "nav-files")
    select_domain_ui(ctx, "personal_new")
    ctx.ensure_files_root_ui()
    prior_names = page.locator('[data-testid="file-row"]').evaluate_all(
        "els => els.map(e => e.getAttribute('data-name') || '')"
    )
    backend_personal_error = None
    backend_personal_items = None
    try:
        res = ctx.invoke("list_dir", {"path": "/", "domain": "personal", "folderId": None, "cloudId": None, "linkId": None}, timeout_s=45)
        backend_personal_items = res.get("items", [])
    except IpcError as exc:
        backend_personal_error = exc.message

    # Ensure UI also performs/refreshes personal domain switch (direct IPC may bypass Vue store).
    try:
        select_domain_ui(ctx, "personal")
    except Exception as exc:
        ctx.warn(f"UI 下拉切 personal 重复触发提示: {exc}")

    if backend_personal_error is not None and ("权限" in backend_personal_error or "无接口" in backend_personal_error):
        def ui_shows_perm_error():
            body = page.locator("body").inner_text(timeout=3000)
            alerts = page.locator('[role="alert"], [data-testid="toast-item"]').all_inner_texts()
            combined = "\n".join(alerts) + "\n" + body
            return ("无接口权限" in combined) or ("权限" in combined and ("失败" in combined or "无权" in combined or "无法" in combined))

        ctx.wait_until(ui_shows_perm_error, 20, "前端显示旧版个人云无接口权限中文错误")
        visible_names = page.locator('[data-testid="file-row"]:visible').evaluate_all(
            "els => els.map(e => e.getAttribute('data-name') || '')"
        )
        stale_table = bool(prior_names) and set(visible_names) == set(prior_names)
        assert not stale_table and ctx.remote_root_name not in visible_names, f"权限错误时残留先前目录行: {visible_names}"
        disabled_mkdir = ctx.tid("new-folder-btn").is_disabled()
        ctx.screenshot("03-personal-permission-boundary.png")
        notes.append(
            f"已知服务端权限边界已验证：personal 返回 {backend_personal_error[:80]!r}，UI 显示中文权限提示、"
            f"无旧数据行残留、新建按钮 disabled={disabled_mkdir}；未宣称该域数据链路通过"
        )
        ctx.flags["personal_boundary"] = True
    elif backend_personal_error is not None:
        raise AssertionError(f"personal 域返回非预期错误（不是已知权限边界）: {backend_personal_error[:120]}")
    else:
        notes.append(f"personal 域本次意外可访问（返回 {len(backend_personal_items or [])} 项），已正常核对列表；已知权限边界未触发")
        ctx.flags["personal_boundary"] = False

    # Always restore personal_new cleanly in backend + UI.
    select_domain_ui(ctx, "personal_new")
    ctx.wait_until(
        lambda: ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"}).get("domain") == "personal_new",
        25,
        "恢复 personal_new 域列表",
    )
    return "；".join(notes) + "；自建测试根目录与重命名验证完成（保留到最终清理）"


def _ensure_remote_root_exists(ctx: E2EContext) -> None:
    try:
        listing = ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"})
        if any(it["name"] == ctx.remote_root_name and it.get("isDir") for it in listing["items"]):
            ctx.remote_root_created = True
            return
        ctx.invoke("create_folder", {"parentPath": "/", "name": ctx.remote_root_name})
        ctx.remote_root_created = True
        ctx.warn("A03 未建立远端测试目录，A04 独立前置通过 create_folder 建立自有目录")
    except Exception as exc:
        raise AssertionError(f"无法确保远端测试目录存在: {exc}") from None


def step_A04(ctx: E2EContext) -> str:
    if ctx.args.skip_destructive:
        raise SkipStep("已指定 --skip-destructive，跳过 2MiB/110MiB 云端上传", kind="operator")
    _ensure_remote_root_exists(ctx)
    ctx.create_local_files()
    small_local = ctx.upload_src / f"upload-small-{ctx.run_id}.bin"
    multi_local = ctx.upload_src / f"upload-multi-{ctx.run_id}.bin"
    ctx.uploaded_cloud_names = [small_local.name, multi_local.name]

    result = ctx.invoke("enqueue_upload", {"localPaths": [str(small_local), str(multi_local)], "remoteDir": ctx.remote_root_path})
    task_ids = list(result.get("taskIds") or [])
    assert len(task_ids) == 2, f"enqueue_upload 应返回 2 个 taskIds: {task_ids}"
    ctx.upload_task_ids.update(task_ids)

    ctx.click(ctx.tid("nav-uploads"), "nav-uploads")
    ctx.tid("upload-tasks-page").wait_for(state="visible", timeout=ctx.ui_timeout_ms)

    def rows_visible():
        for tid in task_ids:
            loc = ctx.get_page().locator(f'[data-testid="transfer-task-row"][data-task-id="{tid}"]')
            if not (loc.count() > 0 and loc.first.is_visible()):
                return False
        return True

    ctx.wait_until(rows_visible, 20, "上传任务页出现两条任务行")
    ctx.screenshot("upload-in-progress.png")

    t0 = time.monotonic()

    def all_done():
        tasks = {t["id"]: t for t in ctx.invoke("list_transfers") if t.get("id") in set(task_ids)}
        if any(tasks.get(tid, {}).get("status") in ("failed", "canceled") for tid in task_ids):
            bad = [tasks.get(tid) for tid in task_ids]
            raise AssertionError(f"上传任务失败/取消: {redact_text(str(bad), ctx.secrets)}")
        if all(tasks.get(tid, {}).get("status") == "completed" for tid in task_ids):
            return tasks
        return None

    tasks = ctx.wait_until(all_done, 300, "2MB 与 110MB 分片上传全部 completed", interval=2.0)
    elapsed = time.monotonic() - t0
    for tid in task_ids:
        t = tasks[tid]
        assert t.get("transferredBytes") == t.get("totalBytes"), f"完成任务字节不一致: {t.get('id')}"
    avg_speed = sum(t["totalBytes"] for t in tasks.values()) / max(elapsed, 0.001)
    ctx.screenshot("upload-completed.png")

    listing = ctx.invoke("list_dir", {"path": ctx.remote_root_path})
    by_name = {it["name"]: it for it in listing["items"]}
    for local in (small_local, multi_local):
        item = by_name.get(local.name)
        assert item is not None, f"云端 list_dir 未见上传文件 {local.name}"
        assert int(item["size"]) == local.stat().st_size, f"{local.name} 云端大小 {item['size']} != 本地 {local.stat().st_size}"
        ctx.uploaded_cloud_names.append(local.name)

    direct_url = ctx.invoke("get_download_url", {"remotePath": f"{ctx.remote_root_path}/{small_local.name}"}, timeout_s=45)
    assert isinstance(direct_url, str) and direct_url.startswith(("http://", "https://")), "get_download_url 未返回有效 URL"
    # Reachability probe (only first 1KiB, never log query string).
    opener = no_proxy_opener()
    req = urllib.request.Request(direct_url, headers={"Range": "bytes=0-1023"})
    with opener.open(req, timeout=20) as resp:
        first_bytes = resp.read(1024)
        http_status = resp.status
    assert http_status in (200, 206) and len(first_bytes) > 0, f"直链探测失败 status={http_status} bytes={len(first_bytes)}"
    link_summary = redact_url_summary(direct_url)
    ctx.write_evidence(
        "upload-direct-link-summary.json",
        json.dumps({"urlSummary": link_summary, "probeHttpStatus": http_status, "probeBytes": len(first_bytes)}, ensure_ascii=False, indent=2),
    )
    return (
        f"2MiB 与 110MiB（跨 100MiB 分片）上传 completed，云端 size 精确相等；耗时 {elapsed:.1f}s，"
        f"平均有效速度 {avg_speed / (1024 * 1024):.2f} MiB/s；直链非空且 HTTP 探测 {http_status}，脱敏摘要={link_summary}"
    )


# ---------------- A05 download management ---------------- #

def _fixture_48mb(ctx: E2EContext) -> dict:
    if "big48" not in ctx.fixtures:
        ctx.fixtures["big48"] = ctx.server.add_file(
            f"/e2e-48mb-{ctx.run_id}.bin", 48 * 1024 * 1024, seed=48001, throttle_kbps=4096
        )
    ctx.a05_fixture = ctx.fixtures["big48"]
    return ctx.fixtures["big48"]


def step_A05a(ctx: E2EContext) -> str:
    fixture = _fixture_48mb(ctx)
    ctx.invoke("set_download_dir", {"path": str(ctx.dir_a)})
    cur_dir = ctx.invoke("get_download_dir")
    assert norm_path(cur_dir) == norm_path(str(ctx.dir_a)), f"set_download_dir 后默认目录不符: {cur_dir}"

    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.tid("download-manager-page").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    badge = ctx.tid("engine-status-badge")
    ctx.wait_until(lambda: badge.get_attribute("data-status") == "running" or badge.get_attribute("data-engine-state") == "running", 15, "引擎徽章为运行中")

    gid = local_ui_add_url_download(ctx, fixture["url"], ctx.dir_a, fixture["name"])
    ctx.a05_gid = gid

    row = ctx.download_row(gid).first
    fields = ["download-task-name", "download-task-size", "download-task-progress", "download-task-speed", "download-task-status"]
    field_texts = {}
    for fid in fields:
        txt = row.locator(f'[data-testid="{fid}"]').inner_text(timeout=ctx.ui_timeout_ms).strip()
        assert txt, f"{fid} 单元格文本为空"
        field_texts[fid] = txt

    samples = []
    ui_percents = []
    for _ in range(3):
        t = ctx.download_by_gid(gid)
        assert t is not None, "任务在采样期间消失"
        badge_state = badge.get_attribute("data-status") or badge.get_attribute("data-engine-state")
        assert badge_state == "running", f"下载采样期间引擎徽章非 running: {badge_state}"
        prog_text = row.locator('[data-testid="download-task-progress"]').inner_text(timeout=3000)
        m = re.search(r"(\d+)\s*%", prog_text)
        assert m, f"UI 进度单元格无百分比读数: {prog_text!r}"
        ui_percents.append(int(m.group(1)))
        samples.append({"status": t["status"], "completedBytes": t["completedBytes"], "progress": t["progress"], "speedBps": t["speedBps"]})
        ctx.get_page().wait_for_timeout(1500)
    ctx.screenshot("downloads-active.png")

    assert all(s["status"] == "active" for s in samples), f"三次采样未全部 active: {samples}"
    assert samples[-1]["completedBytes"] > samples[0]["completedBytes"], f"completedBytes 未增长: {samples}"
    assert ui_percents == sorted(ui_percents) and ui_percents[-1] > ui_percents[0], f"UI 进度百分比未增长: {ui_percents}"
    return (
        f"手动 URL UI 入队 gid={gid}；五要素单元格非空；3 次采样(间隔1.5s)均 active，"
        f"completedBytes {samples[0]['completedBytes']}→{samples[-1]['completedBytes']}，speedBps={samples[-1]['speedBps']}"
    )


def _ensure_active_48mb_task(ctx: E2EContext) -> str:
    if ctx.a05_gid:
        task = ctx.download_by_gid(ctx.a05_gid)
        if task and task.get("status") in ("active", "waiting"):
            return ctx.a05_gid
    # Independent fallback if A05a failed or fixture already finished.
    fx = ctx.server.add_file(f"/e2e-48mb-retry-{ctx.run_id}-{int(time.time())}.bin", 48 * 1024 * 1024, seed=48111, throttle_kbps=4096)
    ctx.a05_fixture = fx
    ctx.invoke("set_download_dir", {"path": str(ctx.dir_a)})
    res = ctx.invoke("add_url_downloads", {"urls": [fx["url"]], "dir": str(ctx.dir_a)})
    gids = res.get("gids") or []
    assert len(gids) == 1, f"补充 48MB 任务创建失败: {res}"
    gid = gids[0]
    ctx.test_gids.add(gid)
    ctx.a05_gid = gid
    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.download_row(gid).first.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    ctx.warn("A05a 原任务不可暂停，A05b 使用新建限速 48MB 任务独立测试")
    return gid


def _partial_file_snapshot(ctx: E2EContext, gid: str) -> dict:
    task = ctx.download_by_gid(gid)
    assert task is not None
    folder = Path(task["dir"])
    out_file = folder / task["out"]
    file_size = out_file.stat().st_size if out_file.exists() else 0
    return {"completedBytes": int(task["completedBytes"]), "diskBytes": file_size, "outExists": out_file.exists()}


def step_A05b(ctx: E2EContext) -> str:
    gid = _ensure_active_48mb_task(ctx)
    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    row = ctx.download_row(gid).first
    pause_btn = row.locator('[data-testid="download-task-pause-btn"]').first
    ctx.click(pause_btn, "download-task-pause-btn")

    def paused_ui_and_backend():
        t = ctx.download_by_gid(gid)
        st_el = ctx.download_row(gid).locator('[data-testid="download-task-status"]').first
        ui_ok = (st_el.get_attribute("data-status") == "paused") or ("已暂停" in st_el.inner_text(timeout=2000))
        return (t is not None and t.get("status") == "paused" and ui_ok)

    ctx.wait_until(paused_ui_and_backend, 20, "UI 与后端状态均变为已暂停")
    ctx.screenshot("download-paused.png")
    before = _partial_file_snapshot(ctx, gid)
    ctx.get_page().wait_for_timeout(2500)
    after = _partial_file_snapshot(ctx, gid)
    delta_completed = abs(after["completedBytes"] - before["completedBytes"])
    delta_disk = abs(after["diskBytes"] - before["diskBytes"])
    assert delta_completed <= 64 * 1024, f"暂停后 completedBytes 变化过大: {before} -> {after}"
    assert delta_disk <= 64 * 1024, f"暂停后本地文件大小未稳定: {before} -> {after}"

    resume_btn = ctx.download_row(gid).locator('[data-testid="download-task-resume-btn"]').first
    ctx.click(resume_btn, "download-task-resume-btn")
    ctx.wait_until(
        lambda: (t := ctx.download_by_gid(gid)) is not None and t.get("status") in ("active", "waiting"),
        15,
        "点击恢复后状态回到下载中/排队中",
    )
    task = ctx.wait_download(gid, ("complete",), 120)
    local_file = local_task_file(ctx, task)
    actual_sha = sha256_file(local_file)
    assert local_file.stat().st_size == task["totalBytes"], f"完成文件大小不符: {local_file.stat().st_size} != {task['totalBytes']}"
    expected_fx = ctx.a05_fixture or _fixture_48mb(ctx)
    assert actual_sha == expected_fx["sha256"], "恢复下载完成后 SHA256 与源文件不一致"
    ctx.screenshot("download-complete-after-resume.png")
    return (
        f"暂停后 2.5s 内 completedBytes 增量={delta_completed}B、磁盘增量={delta_disk}B（≤64KiB）；"
        f"恢复后 status=complete，文件 {local_file.name} SHA256 与源一致"
    )


def step_A05c(ctx: E2EContext) -> str:
    assert ctx.server is not None
    fx = ctx.server.add_file(f"/e2e-remove-{ctx.run_id}.bin", 3 * 1024 * 1024, seed=5123, throttle_kbps=0)
    keep_dir = ctx.run_tmp / "keep-on-remove"
    keep_dir.mkdir(parents=True, exist_ok=True)
    ctx.invoke("set_download_dir", {"path": str(keep_dir)})
    gid = local_ui_add_url_download(ctx, fx["url"], keep_dir, fx["name"])
    task = ctx.wait_download(gid, ("complete",), 60)
    local_file = local_task_file(ctx, task)
    sha_before = sha256_file(local_file)

    ctx.download_row(gid).locator('[data-testid="download-task-delete-btn"]').first.click(timeout=ctx.ui_timeout_ms)
    dialog = ctx.get_page().locator('[role="dialog"]:visible').first
    dialog.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    dlg_text = dialog.inner_text(timeout=5000)
    assert "不会删除已下载" in dlg_text, f"删除确认框缺少安全文案「不会删除已下载」: {dlg_text[:120]}"
    ctx.screenshot("download-remove-confirm.png")
    ctx.click(ctx.tid("download-remove-confirm-btn"), "download-remove-confirm-btn")

    ctx.wait_until(lambda: ctx.download_row(gid).count() == 0 or not ctx.download_row(gid).first.is_visible(), 15, "确认后 UI 行消失")
    ctx.wait_until(lambda: ctx.download_by_gid(gid) is None or ctx.download_by_gid(gid).get("status") == "removed", 15, "后端移除下载记录")
    assert local_file.exists(), f"移除下载任务后本地文件被删除: {local_file}"
    assert sha256_file(local_file) == sha_before, "移除任务后本地文件内容改变"
    return f"确认框含「不会删除已下载」；任务记录移除后本地文件仍存在且 SHA256 未变（{local_file.name}）"


def step_A05d(ctx: E2EContext) -> str:
    if ctx.args.skip_destructive:
        raise SkipStep("已指定 --skip-destructive，未创建专属上传文件，云盘自有测试文件下载标 operator skip", kind="operator")
    listing = ctx.invoke("list_dir", {"path": ctx.remote_root_path})
    candidates = [it for it in listing["items"] if not it.get("isDir")]
    assert candidates, "专属云端目录内没有 A04 上传的文件可用于云盘下载"
    item = sorted(candidates, key=lambda x: int(x["size"]))[0]
    res = ctx.invoke("add_cloud_downloads", {"items": [item], "dir": str(ctx.cloud_dl_dir)}, timeout_s=60)
    gids = res.get("gids") or []
    assert len(gids) == 1, f"add_cloud_downloads 未返回唯一 gid: {res.get('failed')}"
    gid = gids[0]
    ctx.test_gids.add(gid)

    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.download_row(gid).first.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    ctx.wait_until(lambda: ctx.download_by_gid(gid) and ctx.download_by_gid(gid).get("sourceKind") == "cloud", 10, "下载任务 sourceKind=cloud")
    task = ctx.wait_download(gid, ("complete",), 180)
    local_file = local_task_file(ctx, task)
    assert int(task["totalBytes"]) == int(item["size"]) == local_file.stat().st_size, (
        f"云盘下载大小不一致: task={task['totalBytes']} cloud={item['size']} local={local_file.stat().st_size}"
    )
    assert ctx.download_row(gid).locator('[data-testid="download-task-status"]').get_attribute("data-status") == "complete"
    ctx.screenshot("cloud-download-complete.png")
    return f"云端自有文件 {item['name']} 进入统一下载管理页（sourceKind=cloud）并 complete，本地大小 {local_file.stat().st_size} 一致"


def _http_range_probe(url: str, byte_count: int = 4 * 1024 * 1024) -> dict:
    opener = no_proxy_opener()
    req = urllib.request.Request(url, headers={"Range": f"bytes=0-{byte_count - 1}"})
    with opener.open(req, timeout=40) as resp:
        status = resp.status
        content_range = resp.headers.get("Content-Range", "")
        data = resp.read(byte_count)
    assert status == 206, f"Range 请求预期 HTTP 206，实际 {status}"
    assert len(data) == byte_count, f"Range 返回字节数 {len(data)} != {byte_count}"
    assert content_range.startswith(f"bytes 0-{byte_count - 1}/"), f"Content-Range 不符: {content_range}"
    return {"status": status, "contentRange": content_range, "bytesRead": len(data)}


def step_A05e(ctx: E2EContext) -> str:
    # Strictly read-only with respect to cloud metadata: never rename/remove /test/test-1gb.bin.
    try:
        test_dir = ctx.invoke("list_dir", {"path": "/test"}, timeout_s=45)
        cloud_item = next(
            (it for it in test_dir["items"] if it.get("name") == "test-1gb.bin" and not it.get("isDir")),
            None,
        )
    except IpcError as exc:
        raise SkipStep(f"服务端权限边界：无法读取 /test 目录（{exc.message[:100]}），未检查 1GB 基准文件", kind="boundary") from None
    if not cloud_item:
        raise SkipStep("云端不存在 /test/test-1gb.bin，按已知环境条件跳过（未检查，不伪造通过）", kind="boundary")

    cloud_size = int(cloud_item["size"])
    big_dir = ctx.big_dir
    big_dir.mkdir(parents=True, exist_ok=True)
    res = ctx.invoke("add_cloud_downloads", {"remotePaths": ["/test/test-1gb.bin"], "dir": str(big_dir)}, timeout_s=60)
    gids = res.get("gids") or []
    assert len(gids) == 1, f"1GB 下载任务未成功入队: {res}"
    gid = gids[0]
    ctx.test_gids.add(gid)

    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.download_row(gid).first.wait_for(state="visible", timeout=ctx.ui_timeout_ms)

    start = time.monotonic()
    samples: list[dict] = []
    screenshot_taken = False
    early_growth_note = "任务在 30s 前已完成（带宽充足）"
    early_checked = False
    completed_task = None
    while time.monotonic() - start < ctx.t(480):
        try:
            task = ctx.download_by_gid(gid)
        except IpcError:
            ctx.get_page().wait_for_timeout(2000)
            continue
        if task:
            samples.append({"completedBytes": int(task["completedBytes"]), "speedBps": int(task.get("speedBps") or 0), "atSec": round(time.monotonic() - start, 1)})
            if not screenshot_taken and task["completedBytes"] > 0:
                ctx.screenshot("1gb-downloading.png")
                screenshot_taken = True
            if task["status"] == "complete":
                completed_task = task
                break
            if task["status"] == "error":
                raise AssertionError(f"1GB 下载任务进入 error: {task.get('errorMessage')}")
        elapsed_now = time.monotonic() - start
        if not early_checked and elapsed_now >= 30:
            recent_base = next((s for s in samples if s["atSec"] >= elapsed_now - 15), samples[0])
            last_sample = samples[-1]
            span = max(last_sample["atSec"] - recent_base["atSec"], 1.0)
            avg_bytes_per_sec = (last_sample["completedBytes"] - recent_base["completedBytes"]) / span
            max_speed = max((s["speedBps"] for s in samples), default=0)
            assert last_sample["completedBytes"] > recent_base["completedBytes"] or max_speed > 0, (
                f"前 30s 内 1GB 下载无字节增长且无速度读数: samples={samples[:4]}...{samples[-2:]}"
            )
            ctx.screenshot("1gb-downloading-30s.png")
            early_growth_note = (
                f"前 {elapsed_now:.0f}s 观测字节 {recent_base['completedBytes']}→{last_sample['completedBytes']}，"
                f"区间平均速度 {avg_bytes_per_sec / (1024 * 1024):.2f} MiB/s，最大读数速度 {max_speed / (1024 * 1024):.2f} MiB/s"
            )
            early_checked = True
        ctx.get_page().wait_for_timeout(5000)

    if completed_task is None:
        last_task = ctx.download_by_gid(gid)
        if last_task and last_task.get("status") == "complete":
            completed_task = last_task

    if completed_task is None:
        # Bandwidth timeout path required by contract: verify Range 206 independently and mark skip honestly.
        fresh_url = ctx.invoke("get_download_url", {"remotePath": "/test/test-1gb.bin"}, timeout_s=45)
        range_info = _http_range_probe(fresh_url)
        partial_task = ctx.download_by_gid(gid) or {}
        partial_bytes = int(partial_task.get("completedBytes") or 0)
        elapsed_obs = max(time.monotonic() - start, 1.0)
        avg_mbps = partial_bytes / elapsed_obs / (1024 * 1024)
        ctx.screenshot("1gb-download-timeout-partial.png")
        # Remove the unfinished aria2 record so background engine is not left saturating bandwidth.
        ctx.invoke("remove_download", {"gid": gid, "deleteFiles": False})
        local_files = [p for p in big_dir.iterdir() if p.is_file()]
        local_sizes = {p.name: p.stat().st_size for p in local_files}
        raise SkipStep(
            f"带宽窗口内 480s 未完成：已下载 {partial_bytes}/{cloud_size} 字节（均速约 {avg_mbps:.2f} MiB/s，本地临时目录观测 {local_sizes}）；"
            f"{early_growth_note}；补充只读 HTTP Range 206 4MiB 验证通过（Content-Range={range_info['contentRange']}）；"
            f"任务记录已移除，本地部分文件保留在 {big_dir}；/test/test-1gb.bin 全程只读未改名未删除",
            kind="bandwidth",
        )

    assert int(completed_task["totalBytes"]) == cloud_size, f"1GB totalBytes {completed_task['totalBytes']} != 云端 size {cloud_size}"
    downloaded_file = local_task_file(ctx, completed_task)
    assert downloaded_file.stat().st_size == cloud_size, f"1GB 本地落盘大小 {downloaded_file.stat().st_size} != {cloud_size}"
    ctx.screenshot("1gb-download-complete.png")
    elapsed = time.monotonic() - start
    return f"{early_growth_note}；/test/test-1gb.bin 在 {elapsed:.1f}s 内完整下载完成，totalBytes 与本地文件大小均等于云端 {cloud_size}；云端文件未改动"


# ---------------- A06 settings and hot concurrency ---------------- #

def step_A06a(ctx: E2EContext) -> str:
    original = ctx.invoke("get_transfer_settings")
    if ctx.backup_settings is None:
        ctx.backup_settings = dict(original)
    toasts, _ = ui_save_valid_settings(ctx, download=1, upload=3)
    cur = ctx.invoke("get_transfer_settings")
    assert cur["downloadConcurrency"] == 1 and cur["uploadConcurrency"] == 3, f"get_transfer_settings 未返回 1/3: {cur}"
    disk = assert_disk_concurrency(ctx, 1, 3)
    ctx.screenshot("settings-saved.png")
    ctx.screenshot("08-settings-saved.png")
    ctx.write_evidence("settings-persist-check.json", json.dumps(disk, ensure_ascii=False, indent=2))
    return f"UI 设置 1/3 后弹窗关闭且成功 Toast={toasts!r}；settings.json 与 get_transfer_settings 均为 downloadConcurrency=1/uploadConcurrency=3"


def step_A06b(ctx: E2EContext) -> str:
    assert ctx.server is not None
    dir_hot = ctx.run_tmp / "hot-concurrency"
    dir_hot.mkdir(parents=True, exist_ok=True)
    # Persist dir and downloadConcurrency=1 via the real UI first.
    ui_save_valid_settings(ctx, download=1, default_dir=str(dir_hot))
    assert ctx.invoke("get_transfer_settings")["downloadConcurrency"] == 1

    fixtures = [
        ctx.server.add_file(f"/e2e-conc-{i}-{ctx.run_id}.bin", 16 * 1024 * 1024, seed=6000 + i, throttle_kbps=2048)
        for i in range(3)
    ]
    urls = [f["url"] for f in fixtures]
    res = ctx.invoke("add_url_downloads", {"urls": urls, "dir": str(dir_hot)}, timeout_s=45)
    gids = list(res.get("gids") or [])
    assert len(gids) == 3, f"3 个并发测试 URL 入队数量不足: {res}"
    ctx.test_gids.update(gids)

    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.get_page().wait_for_timeout(3000)

    tasks_at_1 = {t["gid"]: t for t in ctx.list_downloads() if t["gid"] in set(gids)}
    statuses_1 = [tasks_at_1[g]["status"] for g in gids]
    assert sum(1 for s in statuses_1 if s == "active") == 1, f"并发=1 时 active 数应为 1，实际 statuses={statuses_1}"
    assert sum(1 for s in statuses_1 if s == "waiting") == 2, f"并发=1 时其余应为 waiting，实际 {statuses_1}"
    ctx.screenshot("concurrency-1-hot.png")

    # Increase to 3 via UI -> waiting tasks must fill slots without manual resume.
    ui_save_valid_settings(ctx, download=3)
    ctx.get_page().wait_for_timeout(3000)
    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    tasks_at_3 = {t["gid"]: t for t in ctx.list_downloads() if t["gid"] in set(gids)}
    statuses_3 = [tasks_at_3[g]["status"] for g in gids]
    active_3 = sum(1 for s in statuses_3 if s == "active")
    assert active_3 >= 2, f"并发改 3 并等 3s 后 active 数应 >=2，实际 statuses={statuses_3}"
    ctx.screenshot("concurrency-3-hot.png")

    # Clean task records via remove_download (local files kept in owned temp dir for audit).
    cleanup_errors = []
    for gid in gids:
        try:
            ctx.invoke("remove_download", {"gid": gid, "deleteFiles": False})
        except Exception as exc:
            cleanup_errors.append(str(exc))
    assert not cleanup_errors, f"临时并发任务清理失败: {cleanup_errors}"
    for gid in gids:
        ctx.test_gids.discard(gid)
    return f"并发=1 时 3 个 16MiB/2MBps 任务 statuses={statuses_1}；UI 改并发=3 后 statuses={statuses_3}（active={active_3}>=2，无需手动恢复），任务记录已清理"


def step_A06c(ctx: E2EContext) -> str:
    assert ctx.server is not None
    dir_b = ctx.dir_b
    dir_b.mkdir(parents=True, exist_ok=True)
    ui_save_valid_settings(ctx, default_dir=str(dir_b))
    msg_info = ctx.last_green_msg_info or {}
    cur_dir = ctx.invoke("get_download_dir")
    assert norm_path(cur_dir) == norm_path(str(dir_b)), f"get_download_dir 未等于 dirB: {cur_dir} != {dir_b}"

    fx = ctx.server.add_file(f"/e2e-default-dir-{ctx.run_id}.bin", 2 * 1024 * 1024, seed=6063, throttle_kbps=0)
    res = ctx.invoke("add_url_downloads", {"urls": [fx["url"]], "dir": None}, timeout_s=30)
    gids = res.get("gids") or []
    assert len(gids) == 1, f"dir=None 下载入队失败: {res}"
    gid = gids[0]
    ctx.test_gids.add(gid)
    task = ctx.wait_download(gid, ("complete",), 60)
    assert norm_path(task["dir"]) == norm_path(str(dir_b)), f"后端任务 dir={task['dir']} 未落在 dirB"
    local_file = local_task_file(ctx, task)
    assert local_file.parent.resolve() == dir_b.resolve(), f"文件实际父目录 {local_file.parent} != {dir_b}"
    assert local_file.stat().st_size == fx["size"]
    ctx.screenshot("default-dir-dirb-downloaded.png")
    return f"UI 校验路径提示绿色可写（color={msg_info['color']}）且保存后 get_download_dir={cur_dir}；dir=null 任务实际落盘 {local_file}"


def step_A06d(ctx: E2EContext) -> str:
    ctx.dir_b.mkdir(parents=True, exist_ok=True)
    ctx.invoke("set_download_dir", {"path": str(ctx.dir_b)})
    current_dir = ctx.invoke("get_download_dir")
    assert norm_path(current_dir) == norm_path(str(ctx.dir_b)), f"A06d 前置基线默认目录应为 dirB: {current_dir}"
    existing_file = ctx.upload_src / f"upload-small-{ctx.run_id}.bin"
    if not existing_file.exists():
        # Create a plain existing file without relying on A04 execution.
        existing_file.write_bytes(b"not a directory")
    cases = [
        ("relative", "not-an-abs-dir"),
        ("illegal-or-reserved", str(existing_file.parent / "bad<dir>name")),
        ("existing-plain-file", str(existing_file)),
    ]
    details = []
    open_settings_ui(ctx)
    for idx, (label, bad_path) in enumerate(cases, 1):
        val_res = ctx.invoke("validate_download_dir", {"path": bad_path}, timeout_s=30)
        assert val_res.get("valid") is False, f"{label} 无效路径 validate_download_dir 返回 valid!=false: {val_res}"

        path_input = ctx.tid("default-download-path-input")
        ctx.fill(path_input, bad_path, f"invalid path {label}")
        ctx.click(ctx.tid("save-settings-btn"), f"save invalid {label}")

        def rejected_visibly():
            if not path_input.is_visible():
                return False
            info = path_msg_style(ctx)
            return bool(info["text"] and "正在检查" not in info["text"] and _color_is_red(info) and info["text"] not in (
                "路径有效且可写", ""
            ))

        ctx.wait_until(rejected_visibly, 12, f"{label} 保存失败后弹窗未关且出现红字提示")
        info = path_msg_style(ctx)
        after_dir = ctx.invoke("get_download_dir")
        assert norm_path(after_dir) == norm_path(current_dir), f"无效路径污染了原下载目录: {after_dir} != {current_dir}"
        details.append({"case": label, "input": bad_path, "uiMessage": info["text"], "color": info["color"]})
        if idx == 3 or label == "existing-plain-file":
            ctx.screenshot("settings-invalid-path.png")
        else:
            ctx.screenshot(f"settings-invalid-{idx}.png")

    # Restore user backup via real UI (concurrency and valid default dir), preserving speed limits.
    # Reset dirty modal form draft via reload (backend settings were asserted unchanged).
    ctx.get_page().reload(wait_until="domcontentloaded", timeout=30000)
    ctx.tid("settings-entry-btn").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    backup = ctx.backup_settings or ctx.invoke("get_transfer_settings")
    original_dl = int(backup["downloadConcurrency"])
    original_ul = int(backup["uploadConcurrency"])
    original_dir = backup["defaultDownloadDir"] or current_dir
    ui_save_valid_settings(ctx, download=original_dl, upload=original_ul, default_dir=original_dir)
    cur = ctx.invoke("get_transfer_settings")
    assert cur["downloadConcurrency"] == original_dl and cur["uploadConcurrency"] == original_ul
    assert_disk_concurrency(ctx, original_dl, original_ul)
    ctx.settings_restored_via_ui = True
    return "三类无效路径（相对路径、含<>非法字符路径、已存在普通文件路径）均被拒绝：弹窗保持打开、红字提示、get_download_dir 未污染；已通过 UI 恢复原设置"


# ---------------- A07 aria2 crash injection and recovery ---------------- #

def _find_owned_aria2_for_kill(ctx: E2EContext) -> dict:
    # Refresh before choosing; never use stale PID.
    candidates = ctx.tracker.owned_candidates()
    if ctx.app_pid:
        rows = snapshot_processes()
        alive_desc = process_descendants(ctx.app_pid, rows)
        strict = [c for c in candidates if c["pid"] in alive_desc]
        if strict:
            return strict[-1]
    assert candidates, f"未找到归属本次应用的 aria2c 子进程（app_pid={ctx.app_pid}）"
    return candidates[-1]


def step_A07(ctx: E2EContext) -> str:
    if ctx.args.skip_destructive:
        raise SkipStep("已指定 --skip-destructive，跳过 aria2 进程强杀故障注入", kind="operator")

    ctx.click(ctx.tid("nav-downloads"), "nav-downloads")
    ctx.tid("download-manager-page").wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    target = _find_owned_aria2_for_kill(ctx)
    kill_pid = int(target["pid"])
    # Immediate re-validation of PID identity in a fresh snapshot.
    now_aria = aria2_pids()
    assert kill_pid in now_aria, f"目标 aria2 PID {kill_pid} 在强杀前已退出，拒绝误杀复用 PID"
    owned_now = {c["pid"] for c in ctx.tracker.owned_candidates()}
    assert kill_pid in owned_now, f"PID {kill_pid} 已不属于本次应用 aria2 候选，拒绝强杀"

    terminate_process_tree_leaf(kill_pid)
    ctx.wait_until(lambda: kill_pid not in aria2_pids(), 5, f"aria2 进程 {kill_pid} 确实被杀死")
    ctx.get_page().wait_for_timeout(500)

    timeline: list[str] = []
    recovery_mode = None
    new_pids_seen: list[int] = []

    def has_new_running_engine() -> bool:
        # Never accept the stale pre-kill "running" status: aria2 polls every ~1s, so
        # true restart is proven by a NEW owned aria2c PID (different from killed PID)
        # together with backend state=running and UI badge=running.
        st = ctx.invoke("get_download_engine_status", timeout_s=5)
        state = st.get("state")
        fresh_pids = sorted({int(c["pid"]) for c in ctx.tracker.owned_candidates() if int(c["pid"]) != kill_pid})
        badge = ctx.tid("engine-status-badge")
        ui_running = badge.get_attribute("data-status") == "running" or badge.get_attribute("data-engine-state") == "running"
        if fresh_pids:
            new_pids_seen.append(fresh_pids[0])
        return state == "running" and ui_running and bool(fresh_pids)

    t0 = time.monotonic()
    # Auto-restart observation window: up to 10s total grace.
    while time.monotonic() - t0 < ctx.t(10):
        try:
            st = ctx.invoke("get_download_engine_status", timeout_s=5)
            state = st.get("state")
            pids_now = sorted({int(c["pid"]) for c in ctx.tracker.owned_candidates() if int(c["pid"]) != kill_pid})
            timeline.append(f"{time.monotonic() - t0:.1f}s:{state},new_pids={pids_now}")
        except IpcError as exc:
            timeline.append(f"{time.monotonic() - t0:.1f}s:ipc-error({exc.message[:30]})")
        if has_new_running_engine():
            recovery_mode = "自动恢复"
            break
        ctx.get_page().wait_for_timeout(500)

    if recovery_mode is None:
        banner = ctx.tid("aria2-error-banner")
        if banner.count() > 0 and banner.is_visible():
            ctx.screenshot("aria2-error-banner.png")
            btn = banner.locator('[data-testid="banner-restart-engine-btn"]').first
        else:
            ctx.screenshot("aria2-restart-before-click.png")
            btn = ctx.tid("restart-engine-btn").first
        ctx.click(btn, "重启 aria2 引擎按钮")
        recovery_mode = "点击重启恢复"

        def back_running():
            st = ctx.invoke("get_download_engine_status", timeout_s=5)
            badge = ctx.tid("engine-status-badge")
            ui_ok = badge.get_attribute("data-status") == "running" or badge.get_attribute("data-engine-state") == "running"
            fresh_pids = [int(c["pid"]) for c in ctx.tracker.owned_candidates() if int(c["pid"]) != kill_pid]
            if fresh_pids:
                new_pids_seen.append(fresh_pids[0])
            return st.get("state") == "running" and ui_ok and bool(fresh_pids)

        ctx.wait_until(back_running, 35, "重启后新 aria2 进程（PID 非旧被杀值）与 UI 徽章均恢复 running")

    # Confirm the new engine process stays alive and responds before enqueueing work.
    ctx.wait_until(
        lambda: len([c for c in ctx.tracker.owned_candidates() if int(c["pid"]) != kill_pid]) > 0
        and ctx.invoke("get_download_engine_status", timeout_s=5).get("state") == "running",
        15,
        "恢复后新 aria2 进程稳定运行且 RPC 状态 running",
        interval=1.0,
    )

    # Verify engine can actually add and complete a new task after recovery.
    assert ctx.server is not None
    fx = ctx.server.add_file(f"/e2e-after-recovery-{ctx.run_id}.bin", 2 * 1024 * 1024, seed=7071, throttle_kbps=0)
    rec_dir = ctx.run_tmp / "after-recovery"
    rec_dir.mkdir(parents=True, exist_ok=True)
    res = ctx.invoke("add_url_downloads", {"urls": [fx["url"]], "dir": str(rec_dir)}, timeout_s=30)
    gids = res.get("gids") or []
    assert len(gids) == 1, f"恢复后添加下载任务失败: {res}"
    gid = gids[0]
    ctx.test_gids.add(gid)
    task = ctx.wait_download(gid, ("complete",), 45)
    assert local_task_file(ctx, task).exists()
    ctx.invoke("remove_download", {"gid": gid, "deleteFiles": False})
    ctx.test_gids.discard(gid)
    ctx.screenshot("aria2-engine-recovered.png")
    return f"强杀本次应用 aria2 PID={kill_pid} 后走「{recovery_mode}」以新 PID={sorted(set(new_pids_seen))[:4]} 恢复 running，且恢复后真实新增下载任务并完成；状态时间线={timeline[:16]}"


# ---------------- A08 secret hygiene ---------------- #

def _read_legacy_auth_from_memory() -> tuple[str, list[bytes]]:
    raw = json.loads(LEGACY_CONFIG_PATH.read_text(encoding="utf-8"))
    hits = find_key_paths(raw, "authorization")
    auth = next((v for _, v in hits if isinstance(v, str) and v.strip()), "")
    assert auth, "~/.cmcc139.json 未找到非空 authorization"
    stripped = auth.strip()
    b64 = stripped[6:].strip() if stripped.lower().startswith("basic ") else stripped
    decoded = base64.b64decode(b64 + "=" * (-len(b64) % 4))
    parts = decoded.split(b":", 2)
    token_bytes = parts[2] if len(parts) >= 3 else decoded
    needles = {
        auth.encode("utf-8"),
        stripped.encode("utf-8"),
        b64.encode("ascii"),
        decoded,
        token_bytes,
    }
    return auth, [n for n in needles if len(n) >= 8]


def step_A08(ctx: E2EContext) -> str:
    paths = ctx.invoke("get_app_paths")
    sec_info = ctx.invoke("get_security_info")
    credential_path = Path(paths["credentialPath"])
    assert str(credential_path) == str(sec_info.get("credentialPath")), "AppPaths 与 SecurityInfo 的 credentialPath 不一致"
    credential_bytes = credential_path.read_bytes()
    assert len(credential_bytes) > 0, "credential.bin 为空（预期非空 DPAPI 密文）"

    legacy_auth, needles = _read_legacy_auth_from_memory()
    for secret_str in (legacy_auth, legacy_auth.strip(), legacy_auth.strip().removeprefix("Basic ").removeprefix("basic ")):
        if secret_str:
            ctx.secrets.append(secret_str)
    for needle in needles:
        assert needle not in credential_bytes, "credential.bin 中发现未加密的 authorization/token 字节（非 DPAPI 保护）"

    responses = {
        "get_status": ctx.invoke("get_status"),
        "get_app_paths": paths,
        "get_security_info": sec_info,
        "list_downloads": ctx.list_downloads(),
    }
    serialized = json.dumps(responses, ensure_ascii=False)
    for needle in needles:
        try:
            text_form = needle.decode("utf-8")
        except UnicodeDecodeError:
            continue
        if len(text_form) >= 8:
            assert text_form not in serialized, "IPC 返回值泄露了 authorization/token 明文"

    rpc_keys = []
    for name, payload in responses.items():
        for kp, _ in find_key_paths(payload, "rpcSecret") + find_key_paths(payload, "rpc-secret"):
            rpc_keys.append(f"{name}:{kp}")
        for kp, _ in find_key_paths(payload, "authorization"):
            rpc_keys.append(f"{name}:{kp}")
    assert not rpc_keys, f"IPC 返回结构包含禁止字段: {rpc_keys}"

    # Compare against actual aria2 RPC secret learned from process command line (kept in memory).
    candidates = ctx.tracker.owned_candidates()
    for item in candidates:
        sec = extract_rpc_secret(item["cmd"])
        if sec and len(sec) >= 6:
            assert sec not in serialized, "IPC 返回值泄露了 aria2 rpcSecret"

    assert legacy_fingerprint() == ctx.legacy_fp, "~/.cmcc139.json mtime/size/SHA256 发生变化"
    ctx.screenshot("security-credential-check.png")
    return (
        f"credential.bin 非空（{len(credential_bytes)}B）且不含 authorization/解码明文/token 字节；"
        f"get_status/get_app_paths/get_security_info/list_downloads 均无 authorization/rpcSecret 字段或值泄露；旧配置哈希未变"
    )


# ---------------- A09 desktop interactions and cleanup ---------------- #

def _theme_menu_select(ctx: E2EContext, mode: str) -> None:
    # DESIGN.md assigns no fixed data-testid to the theme icon button; use its contracted
    # top-toolbar title prefix, then ARIA role/name for the menu option (non-fuzzy).
    btn = ctx.get_page().locator('[data-testid="top-toolbar"] button[title^="主题"]').first
    ctx.click(btn, "主题切换按钮")
    label = "深色" if mode == "dark" else "浅色"
    page = ctx.get_page()
    opt = page.get_by_role("menuitemradio", name=label, exact=True)
    if opt.count() == 0:
        opt = page.locator('[role="menu"]').get_by_text(label, exact=True)
    ctx.click(opt.first, f"主题选项 {label}")


def step_A09a(ctx: E2EContext) -> str:
    page = ctx.get_page()
    origin_theme = page.evaluate("() => localStorage.getItem('139pannext.theme') || 'system'")
    origin_bg = page.evaluate("() => getComputedStyle(document.body).backgroundColor")

    _theme_menu_select(ctx, "dark")
    ctx.wait_until(
        lambda: page.evaluate("() => document.documentElement.dataset.theme") == "dark",
        8,
        "html[data-theme]=dark",
    )
    dark_bg = page.evaluate("() => getComputedStyle(document.body).backgroundColor")
    dark_ls = page.evaluate("() => localStorage.getItem('139pannext.theme')")
    assert dark_ls == "dark", f"深色主题未持久化 localStorage 139pannext.theme: {dark_ls}"
    ctx.screenshot("theme-dark.png")

    _theme_menu_select(ctx, "light")
    ctx.wait_until(
        lambda: page.evaluate("() => document.documentElement.dataset.theme") == "light",
        8,
        "html[data-theme]=light",
    )
    light_bg = page.evaluate("() => getComputedStyle(document.body).backgroundColor")
    light_ls = page.evaluate("() => localStorage.getItem('139pannext.theme')")
    assert light_ls == "light", f"浅色主题未持久化 localStorage 139pannext.theme: {light_ls}"
    ctx.screenshot("theme-light.png")
    assert dark_bg != light_bg, f"深浅主题 body 背景色未改变: dark={dark_bg} light={light_bg}"

    # Best-effort restore original explicit light/dark; system can stay light after verification (reported).
    restored = origin_theme if origin_theme in ("dark", "light") else "light"
    if restored != "light":
        _theme_menu_select(ctx, restored)
    return f"真实 UI 切换深色/浅色成功（origin={origin_theme}），data-theme 与背景色均改变（dark={dark_bg}, light={light_bg}, originBg={origin_bg}），已恢复={restored}"


def step_A09b(ctx: E2EContext) -> str:
    if ctx.args.skip_destructive:
        raise SkipStep("已指定 --skip-destructive，跳过依赖专属云端测试文件的文件交互", kind="operator")
    listing = ctx.invoke("list_dir", {"path": ctx.remote_root_path})
    remote_items = listing["items"]
    assert len(remote_items) >= 2, f"专属测试目录少于 2 项，无法测多选（当前 {len(remote_items)} 项）"

    ctx.ensure_root_folder_ui()
    # 面包屑先于列表刷新：进入目录后给列表一次加载窗口，避免把加载中的空表误判成缺文件。
    # 仅等待云端列表中确实存在的名称，不做任何模糊路径或替代目标匹配。
    wanted_names = [it["name"] for it in remote_items[:2]]
    ctx.wait_until(
        lambda: all(
            ctx.file_row(name).count() > 0 and ctx.file_row(name).first.is_visible()
            for name in wanted_names
        ),
        15,
        "当前 UI 目录出现云端测试项 " + "、".join(wanted_names),
    )
    ctx.screenshot("09-files-before-interactions.png")

    # 1) Search filters visible rows, clear restores.
    target = remote_items[0]["name"]
    total_before = page_visible_file_names(ctx)
    ctx.fill(ctx.tid("search-input"), target, "search-input")
    ctx.wait_until(
        lambda: (lambda names: len(names) >= 1 and len(names) < len(total_before) and all(target.lower() in n.lower() for n in names))(page_visible_file_names(ctx)),
        10,
        "搜索输入后只显示匹配行",
    )
    clear_btn = ctx.tid("search-clear-btn")
    if clear_btn.count() > 0 and clear_btn.is_visible():
        ctx.click(clear_btn, "search-clear-btn")
    else:
        ctx.fill(ctx.tid("search-input"), "", "clear search input")
    ctx.wait_until(lambda: len(page_visible_file_names(ctx)) == len(total_before), 10, "清空搜索恢复行数")

    # 2) Multi-select two checkboxes -> batch-bar shows 2.
    for it in remote_items[:2]:
        row = ctx.file_row(it["name"]).first
        row.hover(timeout=ctx.ui_timeout_ms)
        cb = row.locator('[data-testid="file-select-checkbox"]').first
        ctx.click(cb, f"勾选 {it['name']}")
    ctx.wait_until(
        lambda: ctx.tid("batch-bar").is_visible() and re.search(r"已选\s*2\s*项", ctx.tid("batch-bar").inner_text(timeout=2000)),
        10,
        "选中 2 项出现批量操作条",
    )
    ctx.screenshot("batch-selected-two.png")

    # 3) Context menu opens inside viewport and closes on Esc.
    first_row = ctx.file_row(remote_items[0]["name"]).first
    first_row.click(button="right", timeout=ctx.ui_timeout_ms)
    menu = ctx.tid("context-menu").first
    menu.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    box = menu.bounding_box()
    viewport = ctx.get_page().evaluate("() => ({ w: window.innerWidth, h: window.innerHeight })")
    assert box and box["x"] >= -1 and box["y"] >= -1 and box["x"] + box["width"] <= viewport["w"] + 1 and box["y"] + box["height"] <= viewport["h"] + 1, (
        f"右键菜单超出视口: box={box} viewport={viewport}"
    )
    ctx.screenshot("context-menu-open.png")
    ctx.get_page().keyboard.press("Escape")
    ctx.wait_until(lambda: not ctx.tid("context-menu").first.is_visible(), 5, "Esc 关闭右键菜单")

    # Clear selection by Escape so batch bar does not obscure dialog interactions.
    ctx.get_page().keyboard.press("Escape")

    # 4) Multi-select again -> batch delete dialog -> cancel -> items still exist.
    for it in remote_items[:2]:
        row = ctx.file_row(it["name"]).first
        row.hover(timeout=ctx.ui_timeout_ms)
        cb = row.locator('[data-testid="file-select-checkbox"]').first
        is_checked = cb.evaluate("el => el.tagName === 'INPUT' ? el.checked : el.getAttribute('aria-checked') === 'true'") or row.get_attribute("aria-selected") == "true"
        if not is_checked:
            ctx.click(cb, f"二次勾选 {it['name']}")
    ctx.click(ctx.tid("batch-delete-btn"), "batch-delete-btn")
    dlg = ctx.tid("delete-dialog").first
    dlg.wait_for(state="visible", timeout=ctx.ui_timeout_ms)
    dlg_text = dlg.inner_text(timeout=5000)
    assert ("回收站" in dlg_text and ("2 项" in dlg_text or remote_items[0]["name"] in dlg_text)), (
        f"删除确认框缺少对象/回收站说明: {dlg_text[:160]}"
    )
    ctx.screenshot("delete-confirm-cancel.png")
    cancel_btn = ctx.get_page().locator('[data-testid="modal-cancel-btn"]:visible').first
    ctx.click(cancel_btn, "modal-cancel-btn")
    ctx.wait_until(lambda: not ctx.tid("delete-dialog").first.is_visible(), 8, "取消后删除确认框关闭")

    after_list = ctx.invoke("list_dir", {"path": ctx.remote_root_path})
    after_names = {it["name"] for it in after_list["items"]}
    assert remote_items[0]["name"] in after_names and remote_items[1]["name"] in after_names, "取消删除后云端文件消失"
    return "搜索过滤/清空、双选出现批量条、右键菜单位于视口内且 Esc 可关、删除二次确认显示对象与回收站文案且取消后云端数据未变"


def page_visible_file_names(ctx: E2EContext) -> list[str]:
    return ctx.get_page().locator('[data-testid="file-row"]:visible').evaluate_all(
        "els => els.map(e => e.getAttribute('data-name') || '').filter(Boolean)"
    )


def step_CLEAN(ctx: E2EContext) -> str:
    notes: list[str] = []
    errors: list[str] = []

    # 1) Remove tracked download task records only (never user baseline tasks, never local files).
    for gid in sorted(set(ctx.test_gids)):
        try:
            if gid not in ctx.baseline_download_gids:
                ctx.invoke("remove_download", {"gid": gid, "deleteFiles": False}, timeout_s=15)
        except Exception as exc:
            notes.append(f"移除测试下载任务 {gid} 警告: {redact_text(exc, ctx.secrets)}")
        ctx.test_gids.discard(gid)

    # 2) Restore transfer settings from original backup as safety net if A06 failed mid-way.
    if ctx.backup_settings is not None and not ctx.settings_restored_via_ui:
        try:
            ctx.invoke("set_transfer_settings", {"settings": dict(ctx.backup_settings)}, timeout_s=30)
            notes.append("全局清理已用 get_transfer_settings 备份兜底恢复传输设置")
        except Exception as exc:
            errors.append(f"恢复传输设置失败: {redact_text(exc, ctx.secrets)}")
    elif ctx.backup_settings is not None:
        # Even if UI restore ran, verify exact persisted values once more.
        try:
            cur = ctx.invoke("get_transfer_settings")
            assert int(cur["downloadConcurrency"]) == int(ctx.backup_settings["downloadConcurrency"]), "下载并发未恢复原备份"
            assert int(cur["uploadConcurrency"]) == int(ctx.backup_settings["uploadConcurrency"]), "上传并发未恢复原备份"
        except Exception as exc:
            errors.append(f"恢复后设置复核失败: {redact_text(exc, ctx.secrets)}")

    # 3) Move ONLY our own run-prefixed root folder(s) to recycle bin and verify absent in '/'.
    if ctx.flags.get("logged_in") or _safe_status_logged_in(ctx):
        try:
            ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"}, timeout_s=30)
            root_items = ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"}).get("items", [])
            own_targets = [
                "/" + it["name"]
                for it in root_items
                if str(it.get("name", "")).startswith(ctx.run_prefix)
            ]
            # Hard safety guard: every removal must be this run's exact cloud root, never /test or others.
            for p in own_targets:
                assert p.startswith("/" + ctx.run_prefix), f"安全护栏拒绝清理非本轮路径: {p}"
            if own_targets:
                batch = ctx.invoke("remove_items", {"paths": own_targets}, timeout_s=60)
                notes.append(f"remove_items 移入回收站结果 total={batch.get('total')} succeeded={batch.get('succeeded')} failedCount={len(batch.get('failed') or [])}")

            def root_clean():
                listing = ctx.invoke("list_dir", {"path": "/", "domain": "personal_new"}, timeout_s=30)
                return not any(str(it.get("name", "")).startswith(ctx.run_prefix) for it in listing.get("items", []))

            # Non-empty folders trashed via batchTrash can be removed asynchronously
            # by CMCC servers (observed disappearing after >30s). Verify up to 120s.
            ctx.wait_until(root_clean, 120, f"/ 下无本轮前缀 {ctx.run_prefix} 目录残留（窗口120s，兼容非空目录异步回收）", interval=2.0)
            ctx.remote_root_created = False
            notes.append(f"已核验 / 下无本轮测试目录前缀 {ctx.run_prefix} 残留；其它历史 run 目录（若有）未触碰")
        except Exception as exc:
            errors.append(f"云端自有测试目录清理/复核失败: {redact_text(exc, ctx.secrets)}")
    else:
        notes.append("未登录，未创建或无需清理云端目录（已跳过云端删除调用）")

    ctx.write_evidence(
        "cleanup-summary.json",
        json.dumps(
            {
                "runPrefix": ctx.run_prefix,
                "notes": notes,
                "errors": errors,
                "localTempDirRetainedForOuterAudit": str(ctx.run_tmp),
            },
            ensure_ascii=False,
            indent=2,
        ),
    )
    if errors:
        raise AssertionError("；".join(errors))
    return "；".join(notes)


def _safe_status_logged_in(ctx: E2EContext) -> bool:
    try:
        return bool(ctx.invoke("get_status", timeout_s=10).get("loggedIn"))
    except Exception:
        return False


# --------------------------------------------------------------------------- #
# App launch, CDP connect, graceful shutdown, runner and report
# --------------------------------------------------------------------------- #

def pick_free_cdp_port() -> int:
    ports = list(range(9222, 9334))
    random.shuffle(ports)
    for port in ports:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            try:
                s.bind(("127.0.0.1", port))
                return port
            except OSError:
                continue
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def cdp_http_json(port: int, path: str, timeout: float = 2.0):
    opener = no_proxy_opener()
    with opener.open(f"http://127.0.0.1:{port}{path}", timeout=timeout) as resp:
        raw = resp.read()
    return json.loads(raw.decode("utf-8")) if raw else None


def launch_and_connect(ctx: E2EContext):
    env = os.environ.copy()
    env["NO_PROXY"] = "127.0.0.1,localhost"
    env["no_proxy"] = "127.0.0.1,localhost"

    if ctx.args.exe:
        exe = Path(ctx.args.exe).resolve()
        if not exe.is_file():
            raise FileNotFoundError(f"--exe 不存在: {exe}")
        ctx.cdp_port = ctx.args.cdp_port or pick_free_cdp_port()
        extra = f"--remote-debugging-port={ctx.cdp_port}"
        prior_args = env.get("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "").strip()
        env["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (prior_args + " " + extra).strip() if extra not in prior_args else prior_args
        ctx.tracker.baseline_aria2 = aria2_pids()
        log_path = ctx.evidence_dir / "app-stderr.log"
        ctx._app_log_fp = open(log_path, "wb")
        ctx.app_stderr_path = log_path
        try:
            ctx.proc = subprocess.Popen(
                [str(exe)],
                cwd=str(exe.parent),
                env=env,
                stdout=ctx._app_log_fp,
                stderr=ctx._app_log_fp,
            )
        except Exception:
            ctx._app_log_fp.close()
            ctx._app_log_fp = None
            raise
        ctx.app_pid = ctx.proc.pid
        ctx.tracker.app_pid = ctx.app_pid

        deadline = time.monotonic() + 60
        last_err = None
        while time.monotonic() < deadline:
            if ctx.proc.poll() is not None:
                raise AssertionError(f"应用进程启动后提前退出，returncode={ctx.proc.returncode}")
            try:
                version = cdp_http_json(ctx.cdp_port, "/json/version", timeout=1.5)
                if version:
                    break
            except Exception as exc:
                last_err = str(exc)
            time.sleep(0.4)
        else:
            raise AssertionError(f"60s 内 CDP 端口不可达（已用 ProxyHandler({{}}) 绕过代理）: {last_err}")
        ctx.playwright = sync_playwright().start()
        ctx.browser = ctx.playwright.chromium.connect_over_cdp(
            f"http://127.0.0.1:{ctx.cdp_port}", timeout=30000
        )
        ctx.page = ctx._find_main_page(timeout_s=45)
    else:
        port = int(ctx.args.attach)
        if not (1 <= port <= 65535):
            raise ValueError(f"--attach 端口非法: {port}")
        ctx.cdp_port = port
        ctx.app_pid = find_tauri_app_pid()
        ctx.tracker.app_pid = ctx.app_pid
        # Verify endpoint reachable through explicit no-proxy opener before Playwright connects.
        cdp_http_json(port, "/json/version", timeout=5)
        ctx.playwright = sync_playwright().start()
        ctx.browser = ctx.playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{port}", timeout=30000)
        ctx.page = ctx._find_main_page(timeout_s=30)

    try:
        ctx.page.set_default_timeout(ctx.ui_timeout_ms)
        ctx.baseline_download_gids = {t["gid"] for t in ctx.invoke("list_downloads", timeout_s=15)}
    except Exception:
        ctx.baseline_download_gids = set()


def close_launched_app(ctx: E2EContext) -> dict:
    info: dict = {"closedByGracefulCdp": False, "terminatedFallback": False, "appExited": True}
    proc = ctx.proc
    if proc is None:
        return info
    if proc.poll() is None:
        # Try closing the page target via CDP /json/close first so Rust Drop/window-close cleanup runs.
        try:
            targets = cdp_http_json(ctx.cdp_port, "/json/list", timeout=2) or []
            page_targets = [t for t in targets if t.get("type") == "page" and t.get("id")]
            for t in page_targets:
                try:
                    no_proxy_opener().open(f"http://127.0.0.1:{ctx.cdp_port}/json/close/{t['id']}", timeout=2).read()
                except Exception:
                    pass
        except Exception:
            pass
        try:
            proc.wait(timeout=8)
            info["closedByGracefulCdp"] = True
        except subprocess.TimeoutExpired:
            info["terminatedFallback"] = True
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=10)
    info["appExited"] = proc.poll() is not None
    info["returnCode"] = proc.returncode
    log_fp = getattr(ctx, "_app_log_fp", None)
    if log_fp is not None:
        try:
            log_fp.close()
        except Exception:
            pass
        ctx._app_log_fp = None
    stderr_path = getattr(ctx, "app_stderr_path", None)
    if stderr_path is not None and Path(stderr_path).is_file():
        try:
            tail = Path(stderr_path).read_bytes()[-6000:].decode("utf-8", errors="replace")
            info["stderrTail"] = redact_text(tail, getattr(ctx, "secrets", set()))
        except Exception:
            pass
    return info


def shutdown_playwright(ctx: E2EContext) -> None:
    # Never call browser.close() in --attach mode: that would close the user's app.
    try:
        if ctx.playwright is not None:
            ctx.playwright.stop()
    except Exception:
        pass
    ctx.playwright = None


def write_report(ctx: E2EContext, report: dict) -> None:
    path = ctx.evidence_dir / "report.json"
    temp = ctx.evidence_dir / "report.json.tmp"
    temp.write_text(
        redact_text(json.dumps(report, ensure_ascii=False, indent=2), ctx.secrets),
        encoding="utf-8",
    )
    os.replace(temp, path)


def build_steps() -> list[tuple[str, str, object, bool]]:
    # (id, Chinese display name, callable, requiresLogin)
    return [
        ("A01", "启动与初始态/导航/emoji与渐变检查/DPAPI模式", step_A01, False),
        ("A02", "UI 从旧版配置一键导入登录与容量检查", step_A02, False),
        ("A03", "云端专属目录浏览/CRUD/面包屑/分享空态/personal权限边界", step_A03, True),
        ("A04", "2MiB 与 110MiB 分片上传/云端大小核对/下载直链", step_A04, True),
        ("A05a", "下载管理手动 URL 添加与五要素/活动进度增长", step_A05a, False),
        ("A05b", "下载暂停真停与恢复后 SHA256 一致", step_A05b, False),
        ("A05c", "删除下载任务默认保留本地文件（UI确认框）", step_A05c, False),
        ("A05d", "云盘文件下载进入 aria2 统一列表并完成", step_A05d, True),
        ("A05e", "1GB 基准文件 /test/test-1gb.bin 只读下载专项", step_A05e, True),
        ("A06a", "UI 设置下载/上传并发并持久化 settings.json", step_A06a, False),
        ("A06b", "下载并发热生效证明（1并发排队→3并发自动补位）", step_A06b, False),
        ("A06c", "默认下载路径 dirB UI 校验生效与 dir=null 落盘", step_A06c, False),
        ("A06d", "三类无效路径拒绝保存/红字提示/不污染原设置与恢复", step_A06d, False),
        ("A07", "aria2 子进程强杀故障注入与自动/按钮恢复", step_A07, False),
        ("A08", "DPAPI 凭据密文无泄漏/IPC 无 token 与 rpcSecret/旧配置未改", step_A08, False),
        ("A09a", "深浅主题 UI 切换与背景变化", step_A09a, False),
        ("A09b", "搜索/双选批量条/右键菜单/删除确认取消不删数据", step_A09b, True),
    ]


def execute_step(ctx: E2EContext, step_id: str, name: str, fn, requires_login: bool) -> dict:
    ctx.current_evidence = []
    ctx.current_warnings = []
    started = time.monotonic()
    status = "pass"
    error = None
    notes = ""
    skip_kind = None

    if requires_login and not ctx.flags.get("logged_in"):
        status = "skip"
        skip_kind = "prerequisite"
        notes = f"前置登录未通过，按依赖关系跳过：{ctx.flags.get('cloud_blocked_reason') or 'A02 未确认 loggedIn=true'}（不冒充 pass）"
    else:
        try:
            result = fn(ctx)
            notes = str(result or "")
        except SkipStep as exc:
            status = "skip"
            skip_kind = exc.kind
            notes = redact_text(str(exc), ctx.secrets)
        except Exception as exc:
            status = "fail"
            error = redact_text(f"{type(exc).__name__}: {exc}", ctx.secrets)
            ctx.screenshot(f"fail-{step_id}.png")
            try:
                snap = ctx.get_page().evaluate(
                    """() => ({
                      bodyText: (document.body ? document.body.innerText : '').slice(0, 6000),
                      testids: Array.from(document.querySelectorAll('[data-testid]')).slice(0, 350).map(el => ({
                        testid: el.getAttribute('data-testid'),
                        tag: el.tagName,
                        visible: !!(el.offsetWidth || el.offsetHeight || el.getClientRects().length),
                        text: (el.innerText || '').slice(0, 80),
                        status: el.getAttribute('data-status'),
                        name: el.getAttribute('data-name'),
                        gid: el.getAttribute('data-gid'),
                        disabled: !!el.disabled
                      }))
                    })"""
                )
                ctx.write_evidence(f"fail-{step_id}-dom.json", json.dumps(snap, ensure_ascii=False, indent=2))
            except Exception as snap_exc:
                ctx.warn(f"DOM 快照写入失败: {snap_exc}")

    item = {
        "id": step_id,
        "name": name,
        "status": status,
        "durationMs": int((time.monotonic() - started) * 1000),
        "evidence": list(ctx.current_evidence),
        "error": error,
    }
    if notes:
        item["notes"] = redact_text(notes, ctx.secrets)
    if ctx.current_warnings:
        item["warnings"] = list(ctx.current_warnings)
    if skip_kind:
        item["skipKind"] = skip_kind
    return item


def print_summary(report: dict, exit_code: int) -> None:
    print("\n================ 139PanNext 真实窗口 E2E 汇总 ================")
    print(f"{'ID':<9} {'状态':<6} {'耗时(s)':>8}  名称")
    label = {"pass": "通过", "fail": "失败", "skip": "跳过"}
    for st in report.get("steps", []):
        dur = st["durationMs"] / 1000.0
        print(f"{st['id']:<9} {label.get(st['status'], st['status']):<6} {dur:>8.1f}  {st['name']}")
        if st.get("error"):
            print(f"    失败原因: {st['error'][:300]}")
        elif st["status"] == "skip" and st.get("notes"):
            print(f"    跳过原因: {st['notes'][:260]}")
    summary = report["summary"]
    print(f"\n通过 {summary['pass']} / 失败 {summary['fail']} / 跳过 {summary['skip']}（共 {summary['total']} 步）")
    print(f"report.json: {Path(report['evidenceDir']) / 'report.json'}")
    print(f"本地测试临时目录（保留供外层审计，未批量删非本轮文件）: {report.get('localTempDir')}")
    print(f"最终退出码: {exit_code}")


def run(args: argparse.Namespace) -> int:
    if sys.stdout.encoding and sys.stdout.encoding.lower() != "utf-8":
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if sys.stderr.encoding and sys.stderr.encoding.lower() != "utf-8":
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")

    project = Path(args.project_root).resolve() if args.project_root else PROJECT_ROOT
    if args.evidence_dir:
        evidence_dir = Path(args.evidence_dir).resolve()
    else:
        evidence_dir = project / "evidence" / f"e2e-{datetime.now().strftime('%Y%m%d-%H%M%S')}"
    evidence_dir.mkdir(parents=True, exist_ok=True)

    legacy_fp = legacy_fingerprint()
    ctx = E2EContext(args, evidence_dir, legacy_fp)
    report: dict = {
        "suite": "139PanNext real Tauri WebView2 E2E",
        "startedAt": datetime.now().isoformat(timespec="seconds"),
        "finishedAt": None,
        "mode": "exe" if args.exe else "attach",
        "target": args.exe if args.exe else f"http://127.0.0.1:{args.attach}",
        "evidenceDir": str(evidence_dir),
        "localTempDir": str(ctx.run_tmp),
        "skipDestructive": bool(args.skip_destructive),
        "strictNoSkip": bool(args.strict_no_skip),
        "legacyConfigUnchangedStart": True,
        "steps": [],
        "postChecks": {},
    }

    fatal_error = None
    app_close_info = None
    server_stopped = False
    try:
        ctx.server = LocalContentServer().start()
        launch_and_connect(ctx)
        try:
            ctx.backup_settings = dict(ctx.invoke("get_transfer_settings", timeout_s=20))
        except Exception as exc:
            ctx.warn(f"启动初期读取 get_transfer_settings 备份失败（A06a 会重试）: {exc}")

        for step_id, name, fn, req_login in build_steps():
            result = execute_step(ctx, step_id, name, fn, req_login)
            report["steps"].append(result)
            write_report(ctx, report)
            # Fail fast for subsequent login-dependent work via requires_login gate, while
            # unrelated local settings/download steps continue independently.
            if step_id == "A02" and result["status"] != "pass":
                ctx.flags["cloud_blocked_reason"] = result.get("error") or "A02 未通过"

        # Mandatory cloud/local/settings cleanup BEFORE closing the app so IPC works.
        clean_result = execute_step(ctx, "CLEAN", "最终清理：自有测试云端目录回收核验/测试下载记录移除/设置兜底恢复", step_CLEAN, False)
        report["steps"].append(clean_result)
        write_report(ctx, report)

    except Exception as exc:
        fatal_error = redact_text(f"{type(exc).__name__}: {exc}", ctx.secrets)
        report["fatalError"] = fatal_error
        # Attempt best-effort cleanup even on harness-level failure.
        if ctx.browser is not None:
            try:
                clean_result = execute_step(ctx, "CLEAN", "异常后尽力清理自有云端测试目录与设置", step_CLEAN, False)
                report["steps"].append(clean_result)
            except Exception:
                pass
    finally:
        # Close only apps we launched. --attach leaves the user's app running.
        if ctx.launched_by_script:
            try:
                app_close_info = close_launched_app(ctx)
            except Exception as exc:
                app_close_info = {"appExited": False, "error": redact_text(exc, ctx.secrets)}
        # Stop fixture server after aria2 tasks were removed / app closed.
        if ctx.server is not None:
            try:
                ctx.server.shutdown()
                server_stopped = True
            except Exception as exc:
                ctx.warn(f"本地 fixture 服务器关闭异常: {exc}")

        legacy_after = legacy_fingerprint()
        legacy_ok = legacy_after == ctx.legacy_fp
        report["legacyConfigUnchangedEnd"] = legacy_ok

        # New aria2 PIDs created since baseline must all exit with our app.
        aria2_post = {}
        if ctx.launched_by_script:
            def residual_aria2():
                rows = snapshot_processes()
                diff_pids = {p["pid"] for p in rows if p["name"].lower() == "aria2c.exe" and p["pid"] not in ctx.tracker.baseline_aria2}
                child_pids = {
                    p["pid"] for p in rows
                    if p["name"].lower() == "aria2c.exe" and ctx.app_pid and p["ppid"] == ctx.app_pid
                }
                return diff_pids | child_pids

            current_new = residual_aria2()
            # Poll briefly for OS child teardown to complete after main process exit.
            deadline = time.monotonic() + 5
            while current_new and time.monotonic() < deadline:
                time.sleep(0.5)
                current_new = residual_aria2()
            aria2_post = {
                "checked": True,
                "baselineCount": len(ctx.tracker.baseline_aria2),
                "residualNewPids": sorted(current_new),
                "allNewAria2Exited": len(current_new) == 0,
            }
        else:
            aria2_post = {
                "checked": False,
                "reason": "--attach 模式应用由外部保持运行，引擎进程应继续存活；测试任务记录已在 CLEAN 移除",
            }

        report["postChecks"] = {
            "appClose": app_close_info or {"mode": "attach-kept-running"},
            "aria2ProcessCleanup": aria2_post,
            "localFixtureServerStopped": server_stopped,
            "legacyConfigUnchanged": legacy_ok,
        }
        summary = {
            "total": len(report["steps"]),
            "pass": sum(1 for s in report["steps"] if s["status"] == "pass"),
            "fail": sum(1 for s in report["steps"] if s["status"] == "fail"),
            "skip": sum(1 for s in report["steps"] if s["status"] == "skip"),
        }
        report["summary"] = summary
        report["finishedAt"] = datetime.now().isoformat(timespec="seconds")

        post_failed = (
            not legacy_ok
            or (ctx.launched_by_script and (not (app_close_info or {}).get("appExited") or not aria2_post.get("allNewAria2Exited")))
        )
        # 没有任何实际通过步骤（如前置失败导致 0 步/全跳过）不算通过；
        # --strict-no-skip 进一步要求 skip == 0（CI/交付复核场景使用）。
        exit_code = 1 if (
            summary["fail"] > 0
            or fatal_error
            or post_failed
            or summary["pass"] == 0
            or (args.strict_no_skip and summary["skip"] > 0)
        ) else 0
        report["exitCode"] = exit_code
        write_report(ctx, report)
        shutdown_playwright(ctx)
        print_summary(report, exit_code)
    return exit_code


def run_offline_self_check() -> int:
    """Pure offline check: imports, step table, local HTTP (GET/206/416), no CDP/cloud."""
    from concurrent.futures import ThreadPoolExecutor
    from local_http import LocalContentServer

    errors: list[str] = []
    steps = build_steps()
    ids = [s[0] for s in steps]
    if len(ids) != len(set(ids)) or len(steps) != 17 or not callable(step_CLEAN):
        errors.append(f"步骤表异常: {ids}")

    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    http_result: dict = {}
    try:
        with LocalContentServer() as server:
            fx_a = server.add_file("/selfcheck-a.bin", 1024 * 1024, seed=901)
            fx_b = server.add_file("/selfcheck-b.bin", 512 * 1024, seed=902)
            server.start()
            body_a = opener.open(fx_a["url"], timeout=5).read()
            if len(body_a) != fx_a["size"] or hashlib.sha256(body_a).hexdigest() != fx_a["sha256"]:
                errors.append("本地 HTTP GET 全量长度/SHA256 不一致")
            req = urllib.request.Request(fx_b["url"], headers={"Range": "bytes=0-99"})
            with opener.open(req, timeout=5) as resp:
                r_body = resp.read()
                if resp.status != 206 or len(r_body) != 100 or r_body != opener.open(fx_b["url"], timeout=5).read(100):
                    errors.append(f"Range 206 响应异常: status={resp.status} len={len(r_body)}")
            try:
                opener.open(urllib.request.Request(fx_a["url"], headers={"Range": "bytes=99999999-"}), timeout=5)
                errors.append("越界 Range 未返回 416")
            except urllib.error.HTTPError as exc:
                if exc.code != 416:
                    errors.append(f"越界 Range 返回 {exc.code} 而非 416")
            with ThreadPoolExecutor(max_workers=8) as pool:
                urls = [fx_a["url"], fx_b["url"]] * 4
                chunks = list(pool.map(lambda u: opener.open(u, timeout=5).read(), urls))
            for i, chunk in enumerate(chunks):
                expected_fx = fx_a if i % 2 == 0 else fx_b
                if len(chunk) != expected_fx["size"] or hashlib.sha256(chunk).hexdigest() != expected_fx["sha256"]:
                    errors.append("并发请求内容串数据或不一致")
                    break
            http_result = {"get200": len(body_a), "range206Bytes": len(r_body), "range416": not any("416" in e for e in errors), "concurrencyClients": 4}
    except Exception as exc:
        errors.append(f"本地 HTTP 自检异常: {type(exc).__name__}: {exc}")

    script_text = Path(__file__).read_text(encoding="utf-8")
    result = {
        "timestamp": datetime.now().isoformat(timespec="seconds"),
        "mode": "offline-self-check (no WebView2/CDP/cloud)",
        "stepCount": len(steps),
        "stepIds": ids,
        "localHttp": http_result,
        "status": "PASS" if not errors else "FAIL",
        "errors": errors,
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if not errors else 1


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="139PanNext 真实 Tauri 桌面窗口 E2E（Playwright connect_over_cdp 驱动真实 WebView2）",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--exe", help="由脚本拉起真实桌面 exe 并在结束时关闭")
    mode.add_argument("--attach", type=int, help="连接已运行的 Tauri WebView2 CDP 端口（结束不关闭应用）")
    mode.add_argument("--self-check", action="store_true", help="纯离线自检（步骤表+本地HTTP GET/206/416/并发），不启动浏览器不连云盘")
    parser.add_argument("--evidence-dir", help="证据输出目录（默认 <project>/evidence/e2e-<timestamp>）")
    parser.add_argument("--skip-destructive", action="store_true", help="跳过 A03/A04/A09b 云端测试写入交互及 A07 进程强杀（报告标 operator skip）")
    parser.add_argument("--strict-no-skip", action="store_true", help="严格模式：存在任何跳过步骤时退出码非 0（交付/CI 复核用）")
    parser.add_argument("--timeout-scale", type=float, default=1.0, help="长等待超时倍率（默认 1.0）")
    parser.add_argument("--ui-timeout-ms", type=int, default=10000, help="常规 UI 定位/点击默认超时毫秒")
    parser.add_argument("--cdp-port", type=int, help="--exe 模式指定 CDP 端口（默认在 9222-9333 自动选空闲端口）")
    parser.add_argument("--project-root", help="项目根目录（默认按脚本位置推导）")
    return parser.parse_args(argv)


def main() -> int:
    args = parse_args()
    if getattr(args, "self_check", False):
        return run_offline_self_check()
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())

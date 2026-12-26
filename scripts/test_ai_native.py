#!/usr/bin/env python3
"""139PanNext AI 原生能力全量回归（仅 Python 标准库，离线本地 HTTP 夹具）。

用法:
  python scripts/test_ai_native.py [--cli <pannext-cli.exe>] [--mcp <pannext-mcp.exe>]
                                   [--report <report.json>]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import uuid
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

RESULTS: list[dict] = []
EXPECTED_OPS = 49
PAYLOAD = bytes((i * 31 + 7) % 256 for i in range(512 * 1024))
PAYLOAD_SHA256 = hashlib.sha256(PAYLOAD).hexdigest()


def check(name: str, cond: bool, detail: str = "") -> None:
    RESULTS.append({"name": name, "ok": bool(cond), "detail": detail})
    if not cond:
        print(f"  FAIL {name}: {detail}")


def cli_env(data_dir: str) -> dict:
    env = os.environ.copy()
    env["PANNEXT_DATA_DIR"] = data_dir
    env["MSYS_NO_PATHCONV"] = "1"
    return env


def run_cli(exe: str, data_dir: str, args: list[str], timeout: int = 120) -> dict:
    cmd = [exe, "--data-dir", data_dir] + args
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       timeout=timeout, env=cli_env(data_dir))
    body = None
    try:
        body = json.loads(p.stdout)
    except Exception:
        pass
    return {"code": p.returncode, "body": body, "stdout": p.stdout, "stderr": p.stderr}


class McpSession:
    def __init__(self, exe: str, data_dir: str):
        self.proc = subprocess.Popen(
            [exe, "--data-dir", data_dir],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding="utf-8", errors="replace", env=cli_env(data_dir),
        )
        self.lines: queue.Queue[str] = queue.Queue()
        self._thread = threading.Thread(target=self._reader, daemon=True)
        self._thread.start()
        self._id = 0

    def _reader(self):
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            self.lines.put(line.strip())
        self.lines.put("")

    def send(self, obj: dict) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(obj, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def send_raw(self, line: str) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()

    def recv(self, timeout: float = 10) -> dict | None:
        try:
            line = self.lines.get(timeout=timeout)
        except queue.Empty:
            raise TimeoutError("MCP 响应超时")
        return json.loads(line) if line else None

    def call(self, method: str, params: dict | None = None, req_id: int | None = None, timeout: float = 10) -> dict | None:
        self._id += 1
        self.send({"jsonrpc": "2.0", "id": req_id if req_id is not None else self._id,
                   "method": method, **({"params": params} if params is not None else {})})
        return self.recv(timeout)

    def notify(self, method: str, params: dict | None = None) -> None:
        self.send({"jsonrpc": "2.0", "method": method, **({"params": params} if params is not None else {})})

    def tool(self, name: str, arguments: dict | None = None, timeout: float = 10) -> dict:
        resp = self.call("tools/call", {"name": name, "arguments": arguments or {}}, timeout=timeout)
        if resp is None or "result" not in resp:
            return {"isError": True, "payload": {"error": {"code": "ERR_MCP_PROTOCOL", "message": str(resp)}}}
        result = resp["result"]
        text = result["content"][0]["text"]
        return {"isError": result.get("isError", False), "payload": json.loads(text)}


class FixtureHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _serve(self, head_only: bool = False) -> None:
        if "slow" in self.path:
            time.sleep(0.05)
        total = len(PAYLOAD)
        rng = self.headers.get("Range", "")
        m = re.match(r"bytes=(\d+)-(\d*)", rng)
        if m:
            start = int(m.group(1))
            end = min(int(m.group(2)) if m.group(2) else total - 1, total - 1)
            if start >= total or start > end:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{total}")
                self.end_headers()
                return
            chunk = PAYLOAD[start:end + 1]
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
            self.send_header("Content-Length", str(len(chunk)))
        else:
            chunk = PAYLOAD
            self.send_response(200)
            self.send_header("Content-Length", str(total))
        self.send_header("Accept-Ranges", "bytes")
        self.end_headers()
        if not head_only:
            step = 64 * 1024
            try:
                for i in range(0, len(chunk), step):
                    self.wfile.write(chunk[i:i + step])
                    if "slow" in self.path:
                        time.sleep(0.08)
            except (ConnectionError, OSError):
                pass  # aria2 暂停/移除时主动断开连接属预期

    def do_HEAD(self):
        self._serve(True)

    def do_GET(self):
        self._serve(False)


def start_fixture():
    srv = ThreadingHTTPServer(("127.0.0.1", 0), FixtureHandler)
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    return srv, f"http://127.0.0.1:{srv.server_address[1]}/test.bin", f"http://127.0.0.1:{srv.server_address[1]}/slow.bin"


def main() -> int:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    with open(os.path.join(root, "package.json"), encoding="utf-8") as f:
        expected_version = json.load(f)["version"]
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", default=os.path.join(root, "src-tauri", "target", "debug", "pannext-cli.exe"))
    ap.add_argument("--mcp", default=os.path.join(root, "src-tauri", "target", "debug", "pannext-mcp.exe"))
    ap.add_argument("--report", default="")
    args = ap.parse_args()

    data_dir = os.path.join(root, ".tmp", "pannext-ai-full-" + uuid.uuid4().hex[:8])
    os.makedirs(data_dir, exist_ok=True)
    download_dir = os.path.join(data_dir, "downloads")
    os.makedirs(download_dir, exist_ok=True)
    srv, fast_url, slow_url = start_fixture()
    print(f"数据隔离目录: {data_dir}")
    print(f"本地 HTTP 夹具: {fast_url}")

    try:
        # ── A. CLI 基础 ──────────────────────────────────────────────────
        print("[A] CLI 帮助 / 版本 / 能力清单")
        for flag in ["--help", "-h", "help"]:
            r = run_cli(args.cli, data_dir, [flag])
            check(f"CLI {flag}", r["code"] == 0 and "pannext-cli" in r["stdout"], r["stderr"][:200])
        for flag in ["--version", "-V", "version"]:
            r = run_cli(args.cli, data_dir, [flag])
            check(f"CLI {flag}", r["code"] == 0 and r["stdout"].strip() == expected_version, r["stdout"])
        ops = run_cli(args.cli, data_dir, ["ops", "--compact"])
        check("CLI ops JSON 信封", ops["code"] == 0 and ops["body"]["ok"] is True and ops["body"]["op"] == "ops")
        catalog = ops["body"]["data"]
        names = [o["name"] for o in catalog]
        check(f"能力总数 {EXPECTED_OPS}", len(catalog) == EXPECTED_OPS, f"实际 {len(catalog)}")
        check("能力名唯一", len(set(names)) == len(names))
        check("全部带 inputSchema", all(o["inputSchema"]["type"] == "object" and
                                        o["inputSchema"]["additionalProperties"] is False for o in catalog))
        schema_by_name = {o["name"]: o["inputSchema"] for o in catalog}
        required_by_name = {o["name"]: o["inputSchema"]["required"] for o in catalog}

        # ── B. 能力目录逐项帮助与必填校验 ────────────────────────────────
        print(f"[B] {len(catalog)} 项能力逐项 help 与必填参数校验")
        for name in names:
            h = run_cli(args.cli, data_dir, ["help", name])
            check(f"help {name}", h["code"] == 0 and name in h["stdout"], h["stderr"][:120])
            if required_by_name[name]:
                r = run_cli(args.cli, data_dir, [name, "--compact"])
                ok = r["code"] == 6 and r["body"] and r["body"]["error"]["code"] == "ERR_PARAM"
                check(f"缺必填 {name}", ok, f"code={r['code']} out={r['stdout'][:120]}")

        # ── C. 参数与错误码矩阵 ──────────────────────────────────────────
        print("[C] 参数校验与退出码矩阵")
        error_cases = [
            ("未知能力", ["no_such_op", "--compact"], 3, "ERR_UNKNOWN_OP"),
            ("未知参数", ["get_status", "--bogus", "1", "--compact"], 2, "ERR_USAGE"),
            ("类型错误", ["set_transfer_settings", "--settings", "not-json", "--compact"], 2, "ERR_USAGE"),
            ("非法 format", ["--format", "xml", "get_status"], 2, "ERR_USAGE"),
            ("选项缺值", ["--format"], 2, "ERR_USAGE"),
            ("非法 timeout", ["--timeout", "abc", "get_status"], 2, "ERR_USAGE"),
            ("非法 --json", ["get_status", "--json", "{bad", "--compact"], 2, "ERR_USAGE"),
            ("非法存储域", ["list_dir", "--domain", "invalid", "--compact"], 6, "ERR_SETTINGS_INVALID"),
            ("未登录配额", ["get_quota", "--compact"], 4, "ERR_AUTH"),
            ("空授权登录", ["login_with_authorization", "--authorization", "", "--compact"], 4, "ERR_AUTH"),
            ("未知 gid 重试下载", ["retry_download", "--gid", "NOPE", "--compact"], 5, "ERR_NOT_FOUND"),
            ("空下载源", ["add_cloud_downloads", "--compact"], 6, "ERR_PARAM"),
        ]
        for label, argv, want_code, want_err in error_cases:
            r = run_cli(args.cli, data_dir, argv)
            body = r["body"] or {}
            check(f"错误码 {label}", r["code"] == want_code and body.get("error", {}).get("code") == want_err,
                  f"code={r['code']} err={body.get('error')}")

        # ── D. CLI 离线功能 ──────────────────────────────────────────────
        print("[D] CLI 离线功能与持久化")
        for op in ["get_status", "app_version", "get_app_paths", "get_security_info",
                   "get_transfer_settings", "get_download_dir", "get_download_engine_status",
                   "list_downloads", "list_transfers", "clear_completed_transfers", "logout"]:
            r = run_cli(args.cli, data_dir, [op, "--compact"])
            check(f"CLI 只读/无副作用 {op}", r["code"] == 0 and r["body"]["ok"] is True, r["stdout"][:200])
        r = run_cli(args.cli, data_dir, ["refresh_session", "--compact"])
        check("CLI 未登录 refresh_session 返回 ERR_AUTH", r["code"] == 4 and
              r["body"]["error"]["code"] == "ERR_AUTH", r["stdout"][:200])

        sec = run_cli(args.cli, data_dir, ["get_security_info", "--compact"])["body"]["data"]
        check("安全信息为 DPAPI", sec["storageMode"] == "dpapi" and "credential.bin" in sec["credentialPath"])

        r = run_cli(args.cli, data_dir, ["set_transfer_settings", "--json",
                                        '{"settings":{"downloadConcurrency":8,"uploadConcurrency":3}}', "--compact"])
        check("部分字段更新并发", r["code"] == 0 and r["body"]["data"]["downloadConcurrency"] == 8, r["stdout"][:200])
        st = run_cli(args.cli, data_dir, ["get_transfer_settings", "--compact"])["body"]["data"]
        check("设置并发持久化", st["downloadConcurrency"] == 8 and st["uploadConcurrency"] == 3, str(st))

        v = run_cli(args.cli, data_dir, ["validate_download_dir", "--path", download_dir, "--compact"])["body"]["data"]
        check("校验有效下载目录", v["valid"] is True and v["writable"] is True, str(v))
        blocker = os.path.join(data_dir, "blocker.txt")
        open(blocker, "w", encoding="utf-8").write("x")
        v = run_cli(args.cli, data_dir, ["validate_download_dir", "--path", blocker, "--compact"])["body"]["data"]
        check("校验非文件夹路径", v["valid"] is False, str(v))
        v = run_cli(args.cli, data_dir, ["validate_download_dir", "--path", "C:\\bad<dir>", "--compact"])["body"]["data"]
        check("校验非法字符路径", v["valid"] is False, str(v))
        r = run_cli(args.cli, data_dir, ["set_download_dir", "--path", download_dir, "--compact"])
        check("设置下载目录", r["code"] == 0 and run_cli(args.cli, data_dir, ["get_download_dir", "--compact"])["body"]["data"] == download_dir)
        r = run_cli(args.cli, data_dir, ["set_download_dir", "--path", blocker, "--compact"])
        check("拒绝无效下载目录", r["code"] == 6 and r["body"]["error"]["code"].startswith("ERR_PATH"), r["stdout"][:200])

        r = run_cli(args.cli, data_dir, ["enqueue_upload", "--localPaths", os.path.join(data_dir, "missing.txt"),
                                        "--remoteDir", "/", "--compact"])
        check("上传不存在本地文件报错", r["code"] != 0, r["stdout"][:200])
        r = run_cli(args.cli, data_dir, ["add_url_downloads", "--urls", "ftp://example.com/a", "--compact"])
        check("拒绝非 HTTP 直链", r["code"] == 11 and r["body"]["error"]["code"] == "ERR_TASK_START_FAILED", r["stdout"][:200])
        r = run_cli(args.cli, data_dir, ["get_download_url", "--compact"])
        check("get_download_url 缺参提示", r["code"] != 0 and r["body"]["error"]["code"] == "ERR_API", r["stdout"][:200])
        r = run_cli(args.cli, data_dir, ["--format", "text", "app_version"])
        check("text 输出格式", r["code"] == 0 and r["stdout"].strip() == expected_version)

        # ── E. CLI 真实下载端到端 ───────────────────────────────────────
        print("[E] CLI 真实下载（本地 HTTP 夹具，默认 wait=true）")
        target = os.path.join(download_dir, "test.bin")
        r = run_cli(args.cli, data_dir, ["add_url_downloads", "--urls", fast_url, "--dir", download_dir,
                                        "--timeout", "30000", "--compact"], timeout=60)
        d = r["body"]["data"] if r["body"] and r["body"]["ok"] else {}
        check("CLI 下载调用成功", r["code"] == 0 and d.get("timedOut") is False, r["stdout"][:300])
        check("CLI 下载状态 complete", d.get("tasks") and d["tasks"][0]["status"] == "complete", str(d.get("tasks"))[:300])
        check("CLI 下载文件 SHA256 一致", os.path.isfile(target) and
              hashlib.sha256(open(target, "rb").read()).hexdigest() == PAYLOAD_SHA256)
        gid = (d.get("gids") or [""])[0]
        if gid:
            r = run_cli(args.cli, data_dir, ["remove_download", "--gid", gid, "--compact"])
            check("CLI remove_download 报引擎未连接（独立进程）", r["code"] == 10 and
                  r["body"]["error"]["code"] == "ERR_ARIA2_CONNECT", r["stdout"][:200])
            check("契约：CLI 退出不删已下载文件", os.path.isfile(target))

        # ── F. MCP 协议与全量工具调用 ──────────────────────────────────────
        print(f"[F] MCP 协议帧与 {len(catalog)} 项工具调用")
        mcp = McpSession(args.mcp, data_dir)
        try:
            init = mcp.call("initialize", {"protocolVersion": "2024-11-05"})
            check("MCP initialize", init and init["result"]["protocolVersion"] == "2024-11-05" and
                  init["result"]["serverInfo"]["name"] == "139pannext")
            mcp.notify("notifications/initialized")
            check("MCP ping", mcp.call("ping")["result"] == {})
            tl = mcp.call("tools/list")["result"]["tools"]
            check("MCP tools/list 数量与一致", len(tl) == EXPECTED_OPS and [t["name"] for t in tl] == names)
            check("MCP 工具描述含分组", all("[" in t["description"] and
                                        ("只读" in t["description"] or "写操作" in t["description"]) for t in tl))
            check("MCP resources/list", mcp.call("resources/list")["result"] == {"resources": []})
            check("MCP prompts/list", mcp.call("prompts/list")["result"] == {"prompts": []})

            mcp.send({"jsonrpc": "2.0", "id": 900, "method": "unknown/method"})
            check("MCP -32601 未知方法", mcp.recv()["error"]["code"] == -32601)
            mcp.send_raw("not-json")
            check("MCP -32700 解析错误", mcp.recv()["error"]["code"] == -32700)
            mcp.send({"id": 901, "method": "ping"})
            check("MCP -32600 非法请求", mcp.recv()["error"]["code"] == -32600)
            r = mcp.call("tools/call", {"name": "no_such_tool", "arguments": {}})
            check("MCP -32602 未知工具", r["error"]["code"] == -32602)
            r = mcp.call("tools/call", {"name": "get_status", "arguments": []})
            check("MCP -32602 参数非对象", r["error"]["code"] == -32602)

            ok_status = mcp.tool("get_status")
            check("MCP tools/call 成功", ok_status["isError"] is False and ok_status["payload"]["loggedIn"] is False)
            partial = mcp.tool("set_transfer_settings", {"settings": {"downloadConcurrency": 6}})
            check("MCP 部分字段更新设置", partial["isError"] is False and
                  partial["payload"]["downloadConcurrency"] == 6 and
                  partial["payload"]["uploadConcurrency"] == 3, str(partial)[:200])
            fail_quota = mcp.tool("get_quota")
            check("MCP 业务错误 isError=true", fail_quota["isError"] is True and
                  fail_quota["payload"]["error"]["code"] == "ERR_AUTH")

            for name in names:
                res = mcp.tool(name, {})
                if required_by_name[name]:
                    check(f"MCP 工具缺必填 {name}", res["isError"] is True and
                          res["payload"]["error"]["code"] == "ERR_PARAM", str(res)[:200])
                else:
                    valid_resp = (not res["isError"] and isinstance(res["payload"], (dict, list, str))) or (
                        res["isError"] and res["payload"].get("op") == name and
                        isinstance(res["payload"].get("error", {}).get("code"), str))
                    check(f"MCP 工具空参结构化响应 {name}", valid_resp, str(res)[:200])
            expected_unauth = {
                "get_quota": "ERR_AUTH",
                "refresh_session": "ERR_AUTH",
                "get_download_url": "ERR_API",
                "add_cloud_downloads": "ERR_PARAM",
            }
            for name, code in expected_unauth.items():
                res = mcp.tool(name, {})
                check(f"MCP 未登录/缺 Conditional 参数 {name}", res["isError"] is True and
                      res["payload"]["error"]["code"] == code, str(res)[:200])

            # ── G. MCP 有状态下载生命周期 ───────────────────────────────
            print("[G] MCP 有状态下载生命周期（暂停/恢复/完成/移除/引擎重启）")
            dl2 = os.path.join(download_dir, "slow.bin")
            add = mcp.tool("add_url_downloads", {"urls": [slow_url], "dir": download_dir, "wait": False}, timeout=20)
            gids = add["payload"].get("gids") if isinstance(add.get("payload"), dict) else None
            gid2 = gids[0] if add["isError"] is False and isinstance(gids, list) and len(gids) == 1 else None
            check("MCP 添加下载 wait=false", gid2 is not None, str(add)[:250])
            if gid2 is None:
                # 失败必须计 FAIL 而不是让 KeyError 中断整个套件；依赖 gid 的后续步骤不执行。
                check("MCP 下载生命周期后续步骤（暂停/恢复/完成/移除/重启）", False,
                      "add_url_downloads 未返回唯一 gid，后续步骤未执行，已计 FAIL")
            else:
                time.sleep(0.4)
                paused = mcp.tool("pause_download", {"gid": gid2})
                check("MCP pause_download", paused["isError"] is False, str(paused)[:200])
                resumed = mcp.tool("resume_download", {"gid": gid2})
                check("MCP resume_download", resumed["isError"] is False, str(resumed)[:200])
                deadline = time.time() + 30
                status = None
                while time.time() < deadline:
                    lst = mcp.tool("list_downloads")
                    status = next((t for t in lst["payload"] if t["gid"] == gid2), None)
                    if status and status["status"] in ("complete", "error"):
                        break
                    time.sleep(0.3)
                check("MCP 下载完成", status and status["status"] == "complete", str(status)[:250])
                check("MCP 下载文件 SHA256", os.path.isfile(dl2) and
                      hashlib.sha256(open(dl2, "rb").read()).hexdigest() == PAYLOAD_SHA256)
                check("MCP pause_all_downloads", mcp.tool("pause_all_downloads")["isError"] is False)
                check("MCP resume_all_downloads", mcp.tool("resume_all_downloads")["isError"] is False)
                check("MCP remove_download", mcp.tool("remove_download", {"gid": gid2})["isError"] is False)
                check("契约：MCP 移除不删本地文件", os.path.isfile(dl2))
                check("MCP retry_download 未知 gid", mcp.tool("retry_download", {"gid": "NOPE"})["payload"]["error"]["code"] == "ERR_NOT_FOUND")
                eng = mcp.tool("restart_aria2_engine", timeout=30)
                check("MCP restart_aria2_engine", eng["isError"] is False and eng["payload"]["state"] == "running", str(eng)[:250])
                check("MCP get_download_engine_status", mcp.tool("get_download_engine_status")["payload"]["state"] == "running")
                check("MCP get_download_dir", mcp.tool("get_download_dir")["payload"] == download_dir)
        finally:
            mcp.proc.stdin.close()
            try:
                mcp.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                mcp.proc.kill()
            check("MCP 进程正常退出", mcp.proc.returncode == 0, f"returncode={mcp.proc.returncode}")

        # ── H. Skill 一致性 ──────────────────────────────────────────────
        print("[H] Skill 文档与安装副本")
        skill_path = os.path.join(root, "skills", "pannext", "SKILL.md")
        installed = os.path.expanduser("~/.workbuddy/skills/pannext/SKILL.md")
        skill = open(skill_path, encoding="utf-8").read()
        check("Skill frontmatter 完整", "name: pannext" in skill[:200] and "description:" in skill[:400])
        mentioned = set(re.findall(r"\b([a-z]+(?:_[a-z]+)+)\b", skill)) & set(names)
        check("Skill 提及能力均在目录", len(mentioned) >= 30, f"仅匹配 {len(mentioned)} 项")
        # 安装副本是本机 WorkBuddy 的可选分发产物，离线/CI 中可能不存在；
        # 仅当其存在时校验内容一致，避免与核心 CLI/MCP 能力测试无关的假红。
        if os.path.isfile(installed):
            check("Skill 安装副本一致", open(installed, encoding="utf-8").read() == skill)
        else:
            print("  [skip] Skill 安装副本不存在（本机未安装 WorkBuddy Skill）")

    finally:
        srv.shutdown()
        shutil.rmtree(data_dir, ignore_errors=True)

    passed = sum(1 for r in RESULTS if r["ok"])
    failed = len(RESULTS) - passed
    print(f"\n=== 结果: {passed}/{len(RESULTS)} PASS, {failed} FAIL ===")
    if failed:
        for r in RESULTS:
            if not r["ok"]:
                print(f"  - {r['name']}: {r['detail']}")
    if args.report:
        with open(args.report, "w", encoding="utf-8") as f:
            json.dump({"passed": passed, "failed": failed, "total": len(RESULTS), "cases": RESULTS},
                      f, ensure_ascii=False, indent=2)
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())

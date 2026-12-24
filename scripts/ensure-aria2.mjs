#!/usr/bin/env node
/**
 * Ensure official aria2c sidecar binary is present and SHA-256 verified.
 * Source: https://github.com/aria2/aria2/releases/tag/release-1.37.0 (official release only)
 * Binary is gitignored; this script restores it deterministically before dev/build.
 */
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");
const REL_VER = "release-1.37.0";
const ZIP_NAME = "aria2-1.37.0-win-64bit-build1.zip";
const ZIP_URL = `https://github.com/aria2/aria2/releases/download/${REL_VER}/${ZIP_NAME}`;
const ZIP_SHA256 = "67d015301eef0b612191212d564c5bb0a14b5b9c4796b76454276a4d28d9b288";
const EXE_SHA256 = "be2099c214f63a3cb4954b09a0becd6e2e34660b886d4c898d260febfe9d70c2";

const targetTriple = "x86_64-pc-windows-msvc";
const outDir = path.join(rootDir, "src-tauri", "binaries");
const outFile = path.join(outDir, `aria2c-${targetTriple}.exe`);

function sha256(filePath) {
  return createHash("sha256").update(fs.readFileSync(filePath)).digest("hex");
}

fs.mkdirSync(outDir, { recursive: true });

if (fs.existsSync(outFile) && sha256(outFile) === EXE_SHA256) {
  console.log(`[ensure-aria2] OK: ${path.relative(rootDir, outFile)} (1.37.0, sha256 verified)`);
  process.exit(0);
}

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "pannext-aria2-"));
try {
  const zipPath = path.join(tmpDir, ZIP_NAME);
  console.log(`[ensure-aria2] Downloading official ${ZIP_NAME} ...`);
  const dl = spawnSync("curl", ["-fSL", "--retry", "3", "--connect-timeout", "20", "-o", zipPath, ZIP_URL], {
    stdio: "inherit",
  });
  if (dl.status !== 0) {
    throw new Error(`下载 aria2 失败 (curl exit ${dl.status})，请检查网络或代理后重试`);
  }
  const zipHash = sha256(zipPath);
  if (zipHash !== ZIP_SHA256) {
    throw new Error(`aria2 压缩包 SHA-256 校验不符: ${zipHash} (期望 ${ZIP_SHA256})`);
  }

  const extractDir = path.join(tmpDir, "unzipped");
  fs.mkdirSync(extractDir, { recursive: true });
  // Prefer Python stdlib zipfile; fallback to Windows bsdtar (tar.exe).
  const pyCode = "import zipfile,sys;z=zipfile.ZipFile(sys.argv[1]);n=[x for x in z.namelist() if x.endswith('aria2c.exe')][0];open(sys.argv[2],'wb').write(z.read(n))";
  const rawOut = path.join(tmpDir, "aria2c.exe");
  let ex = spawnSync("python", ["-c", pyCode, zipPath, rawOut], { stdio: "pipe" });
  if (ex.status !== 0) {
    ex = spawnSync("tar", ["-xf", zipPath, "-C", extractDir, `${ZIP_NAME.replace(".zip", "")}/aria2c.exe`], { stdio: "inherit" });
    const nested = path.join(extractDir, ZIP_NAME.replace(".zip", ""), "aria2c.exe");
    if (ex.status !== 0 || !fs.existsSync(nested)) {
      throw new Error("解压 aria2c.exe 失败（需要系统自带 tar 或 python）");
    }
    fs.copyFileSync(nested, rawOut);
  }

  if (sha256(rawOut) !== EXE_SHA256) {
    throw new Error("aria2c.exe 二进制 SHA-256 校验不符，拒绝使用");
  }
  fs.copyFileSync(rawOut, outFile);
  console.log(`[ensure-aria2] Installed & verified ${path.relative(rootDir, outFile)}`);
} finally {
  fs.rmSync(tmpDir, { recursive: true, force: true });
}

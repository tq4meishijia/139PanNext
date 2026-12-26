#!/usr/bin/env node
/**
 * Build the trusted release overlay from CI environment variables.
 * Only the public key is written to disk. Signing private key stays in the
 * Tauri CLI's own TAURI_SIGNING_PRIVATE_KEY environment variable and is never
 * accepted by this script, written to a file, or printed.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { inspectUpdaterConfig } from './updater-release-config.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
let out = path.join(root, 'src-tauri', 'target', 'release-config', 'tauri.updater.json');
if (process.argv.includes('--out')) {
  const index = process.argv.indexOf('--out');
  if (!process.argv[index + 1]) throw new Error('--out 需要文件路径');
  out = path.resolve(process.argv[index + 1]);
}

const pubkey = process.env.PAN_UPDATER_PUBKEY?.trim() ?? '';
const endpointList = (process.env.PAN_UPDATER_ENDPOINTS ?? '')
  .split(',')
  .map((value) => value.trim())
  .filter(Boolean);
const updater = {
  pubkey,
  endpoints: endpointList,
  requireSignedVersion: true,
  allowDowngrades: false,
  windows: { installMode: 'passive' },
};
const checked = inspectUpdaterConfig(updater);
if (checked.status !== 'configured') {
  throw new Error(`受信任发布配置无效（${checked.errors.join('；') || checked.status}）`);
}
const overlay = {
  bundle: { createUpdaterArtifacts: true },
  plugins: { updater },
};
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, `${JSON.stringify(overlay, null, 2)}\n`, 'utf8');
console.log(`[updater-prepare] 已写入受信任发布覆盖配置：${out}`);
console.log(`[updater-prepare] endpoints=${endpointList.length}，签名开关=true，安装模式=passive；未写入任何私钥`);

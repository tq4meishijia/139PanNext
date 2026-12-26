#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { buildManifest } from './updater-release-config.mjs';

function parse(argv) {
  const out = { target: 'windows-x86_64' };
  for (let i = 0; i < argv.length; i += 1) {
    const key = argv[i];
    if (!key.startsWith('--') || !argv[i + 1]) throw new Error(`无效参数：${key}`);
    out[key.slice(2)] = argv[++i];
  }
  for (const required of ['version', 'url', 'signature-file', 'notes-file', 'out']) {
    if (!out[required]) throw new Error(`缺少 --${required}`);
  }
  return out;
}

try {
  const args = parse(process.argv.slice(2));
  const signature = fs.readFileSync(path.resolve(args['signature-file']), 'utf8');
  const notes = fs.readFileSync(path.resolve(args['notes-file']), 'utf8');
  const manifest = buildManifest({
    version: args.version,
    url: args.url,
    signature,
    notes,
    date: args['published-at'],
    target: args.target,
  });
  const out = path.resolve(args.out);
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8');
  console.log(`[updater-manifest] 已生成 v${manifest.version} (${Object.keys(manifest.platforms).join(', ')}) → ${out}`);
  console.log('[updater-manifest] 检查：URL 为 HTTPS、签名非空、纯文本 notes；未访问网络、未修改 tauri.conf.json');
} catch (error) {
  console.error(`[updater-manifest] ERROR: ${error.message}`);
  process.exitCode = 1;
}

#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  inspectUpdaterConfig,
  inspectVersionSync,
  mergeConfig,
} from './updater-release-config.mjs';

const rootDefault = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
function parseArgs(argv) {
  const out = { root: rootDefault, release: false, allowUnconfigured: false, config: null };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--release') out.release = true;
    else if (arg === '--allow-unconfigured') out.allowUnconfigured = true;
    else if (arg === '--root' || arg === '--config') {
      if (!argv[i + 1]) throw new Error(`${arg} 需要路径`);
      out[arg.slice(2)] = path.resolve(argv[++i]);
    } else throw new Error(`未知参数：${arg}`);
  }
  return out;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const read = (rel) => fs.readFileSync(path.join(args.root, rel), 'utf8');
  const packageJson = JSON.parse(read('package.json'));
  const packageLock = JSON.parse(read('package-lock.json'));
  const baseConfig = JSON.parse(read('src-tauri/tauri.conf.json'));
  const overlay = args.config ? JSON.parse(fs.readFileSync(args.config, 'utf8')) : null;
  const tauriConfig = overlay ? mergeConfig(baseConfig, overlay) : baseConfig;
  const versions = inspectVersionSync({
    packageJson,
    packageLock,
    tauriConfig,
    cargoToml: read('src-tauri/Cargo.toml'),
    cargoLock: read('src-tauri/Cargo.lock'),
  });
  const updater = inspectUpdaterConfig(tauriConfig.plugins?.updater);
  const errors = [...versions, ...updater.errors];

  if (updater.status === 'not-configured') {
    if (args.release) errors.push('发布模式要求受信任的更新公钥与 HTTPS endpoints，当前未配置');
    else if (!args.allowUnconfigured) errors.push('当前构建未配置更新服务；本地开发校验请显式加 --allow-unconfigured');
  }
  const bundle = {
    createUpdaterArtifacts: tauriConfig.bundle?.createUpdaterArtifacts,
    target: tauriConfig.bundle?.targets,
    nsis: tauriConfig.bundle?.windows?.nsis?.installMode,
  };
  if (args.release) {
    if (bundle.createUpdaterArtifacts !== true) errors.push('发布覆盖配置必须启用 bundle.createUpdaterArtifacts=true');
    if (!Array.isArray(bundle.target) || !bundle.target.includes('nsis')) errors.push('发布目标必须包含 nsis');
  }
  console.log(`[updater-release] 版本 ${packageJson.version}；更新配置 ${updater.status}`);
  console.log(`[updater-release] updaterArtifacts=${String(bundle.createUpdaterArtifacts)} targets=${JSON.stringify(bundle.target)}`);
  if (errors.length) {
    for (const error of errors) console.error(`[updater-release] ERROR: ${error}`);
    process.exitCode = 1;
    return;
  }
  console.log('[updater-release] 校验通过（未构建、未联网、未读取签名私钥）');
}

try {
  main();
} catch (error) {
  console.error(`[updater-release] ERROR: ${error.message}`);
  process.exitCode = 1;
}

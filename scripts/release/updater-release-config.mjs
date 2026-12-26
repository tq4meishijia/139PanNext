/**
 * Shared, side-effect-free release checks for the desktop updater.
 * Node built-ins only. Never reads or logs signing private keys.
 */

const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?$/;

export function isPlainObject(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function mergeConfig(base, override) {
  if (!isPlainObject(base) || !isPlainObject(override)) {
    throw new Error('配置合并要求两个输入都是 JSON 对象');
  }
  const out = { ...base };
  for (const [key, value] of Object.entries(override)) {
    out[key] =
      isPlainObject(value) && isPlainObject(base[key])
        ? mergeConfig(base[key], value)
        : value;
  }
  return out;
}

export function inspectUpdaterConfig(updater) {
  const errors = [];
  if (!isPlainObject(updater)) {
    return { status: 'invalid', errors: ['缺少 plugins.updater 配置对象'] };
  }

  if (updater.requireSignedVersion !== true) {
    errors.push('requireSignedVersion 必须显式为 true');
  }
  if (updater.allowDowngrades === true) {
    errors.push('allowDowngrades 不得为 true');
  }
  for (const field of [
    'dangerousInsecureTransportProtocol',
    'dangerousAcceptInvalidCerts',
    'dangerousAcceptInvalidHostnames',
  ]) {
    if (updater[field] === true) errors.push(`${field} 不得为 true`);
  }
  if (updater.windows && updater.windows.installMode === 'quiet') {
    errors.push('Windows installMode 不得为 quiet（禁止静默安装）');
  }

  const pubkey = typeof updater.pubkey === 'string' ? updater.pubkey.trim() : '';
  const endpoints = updater.endpoints;
  if (!Array.isArray(endpoints) && endpoints !== undefined) {
    errors.push('endpoints 必须是 HTTPS 地址数组');
  }
  const list = Array.isArray(endpoints) ? endpoints : [];
  if (pubkey === '' && list.length === 0) {
    if (errors.length === 0) return { status: 'not-configured', errors: [] };
    return { status: 'invalid', errors };
  }
  if (pubkey === '' || list.length === 0) {
    errors.push('更新地址与签名公钥必须同时配置');
  }

  if (pubkey !== '') {
    if (/secret key|PRIVATE KEY/i.test(pubkey)) {
      errors.push('pubkey 位置疑似包含私钥，拒绝继续');
    } else {
      const decodedRaw = Buffer.from(pubkey, 'base64').toString('utf8');
      const decoded = decodedRaw.trim();
      if (
        Buffer.from(decodedRaw, 'utf8').toString('base64') !== pubkey.replace(/\s+/g, '') ||
        !/^untrusted comment: minisign public key: [0-9A-F]+\r?\nRW[A-Za-z0-9+/=]+$/.test(decoded)
      ) {
        errors.push('pubkey 不是 Tauri signer generate 产出的 Base64 编码 minisign 公钥');
      }
    }
  }

  if (list.length === 0) {
    errors.push('endpoints 不能为空');
  }
  for (const endpoint of list) {
    if (typeof endpoint !== 'string' || endpoint.trim() === '') {
      errors.push('endpoints 中存在空值或非字符串地址');
      continue;
    }
    try {
      const url = new URL(endpoint);
      if (url.protocol !== 'https:' || !url.hostname) {
        errors.push(`更新地址必须使用 HTTPS 且包含主机名：${endpoint}`);
      }
      if (url.username || url.password) {
        errors.push('更新地址不得内嵌账号、密码或令牌');
      }
    } catch {
      errors.push(`更新地址无法解析：${endpoint}`);
    }
  }
  return { status: errors.length ? 'invalid' : 'configured', errors };
}

/** Return version-sync errors, or [] when npm/app/Cargo/lock agree. */
export function inspectVersionSync({
  packageJson,
  packageLock,
  tauriConfig,
  cargoToml,
  cargoLock,
}) {
  const errors = [];
  const pkg = packageJson?.version;
  const conf = tauriConfig?.version;
  const cargoPackage = /^\[package\]\s*\nname\s*=\s*"([^"]+)"\s*\nversion\s*=\s*"([^"]+)"/m.exec(cargoToml);
  const cargoName = cargoPackage?.[1];
  const cargoVersion = cargoPackage?.[2];
  const escapedName = String(cargoName ?? '').replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const lockVersion = cargoLock
    ? new RegExp(`^\\[\\[package\\]\\]\\s*\\nname = "${escapedName}"\\s*\\nversion = "([^"]+)"`, 'm').exec(cargoLock)?.[1]
    : undefined;
  for (const [label, version] of [
    ['package.json', pkg],
    ['tauri.conf.json', conf],
    ['src-tauri/Cargo.toml', cargoVersion],
    ['src-tauri/Cargo.lock', lockVersion],
  ]) {
    if (!version) errors.push(`${label} 未找到版本号`);
    else if (version !== pkg) errors.push(`${label} 版本 ${version} 与 package.json ${pkg} 不一致`);
  }
  if (typeof pkg === 'string' && !SEMVER.test(pkg)) errors.push(`版本号不符合 SemVer：${pkg}`);
  if (packageLock) {
    for (const [label, version] of [
      ['package-lock.json version', packageLock.version],
      ['package-lock.json packages[""].version', packageLock.packages?.['']?.version],
    ]) {
      if (version !== pkg) errors.push(`${label} ${version ?? '(缺失)'} 与 package.json ${pkg} 不一致`);
    }
  }
  return errors;
}

export function publishDate(value) {
  if (!value) return new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) throw new Error(`无效的发布日期：${value}`);
  return parsed.toISOString().replace(/\.\d{3}Z$/, 'Z');
}

export function buildManifest({ version, notes, date, signature, url, target = 'windows-x86_64' }) {
  if (!SEMVER.test(version ?? '')) throw new Error('version 必须是裸 SemVer（例如 0.2.1），不带 v 前缀');
  if (target !== 'windows-x86_64') throw new Error('当前 NSIS 发布仅支持 windows-x86_64 平台键');
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error('安装包 url 无法解析');
  }
  if (parsed.protocol !== 'https:' || !parsed.hostname) throw new Error('安装包 url 必须使用 HTTPS');
  if (parsed.username || parsed.password) throw new Error('安装包 url 不得内嵌账号或令牌');
  const sig = signature?.trim();
  if (!sig) throw new Error('缺少签名：.sig 文件内容不能为空');
  const decoded = Buffer.from(sig, 'base64').toString('utf8');
  if (!/untrusted comment:[^\n]*\n/.test(decoded) || !decoded.includes('trusted comment:')) {
    throw new Error('签名不是 Tauri signer sign / tauri build 产出的 Base64 minisign 签名');
  }
  return {
    version,
    notes: notes ?? '',
    pub_date: publishDate(date),
    platforms: {
      [target]: { signature: sig, url: parsed.href },
    },
  };
}

import test from 'node:test';
import assert from 'node:assert/strict';
import {
  buildManifest,
  inspectUpdaterConfig,
  inspectVersionSync,
  mergeConfig,
} from './updater-release-config.mjs';

// Synthetic format-only fixtures, never usable as a signing key or signature.
const publicKey = Buffer.from(
  'untrusted comment: minisign public key: 0123456789ABCDEF\nRW' + 'A'.repeat(54) + '\n',
  'utf8',
).toString('base64');
const signature = Buffer.from(
  'untrusted comment: signature from tauri secret key\nRW' + 'A'.repeat(86) +
    '\ntrusted comment: timestamp:1\tfile:dummy.exe\n' + 'A'.repeat(86) + '\n',
  'utf8',
).toString('base64');
const configured = {
  pubkey: publicKey,
  endpoints: ['https://updates.example.com/latest.json'],
  requireSignedVersion: true,
  allowDowngrades: false,
  windows: { installMode: 'passive' },
};

test('current production-shaped empty updater config is honestly not configured', () => {
  assert.deepEqual(
    inspectUpdaterConfig({ pubkey: '', endpoints: [], requireSignedVersion: true, allowDowngrades: false }),
    { status: 'not-configured', errors: [] },
  );
});

test('trusted complete config passes while partial/insecure/unsafe variants fail', () => {
  assert.equal(inspectUpdaterConfig(configured).status, 'configured');
  for (const broken of [
    { ...configured, endpoints: [] },
    { ...configured, pubkey: '' },
    { ...configured, endpoints: ['http://updates.example.com/latest.json'] },
    { ...configured, endpoints: ['https://user:token@updates.example.com/latest.json'] },
    { ...configured, requireSignedVersion: false },
    { ...configured, allowDowngrades: true },
    { ...configured, dangerousInsecureTransportProtocol: true },
    { ...configured, dangerousAcceptInvalidCerts: true },
    { ...configured, windows: { installMode: 'quiet' } },
    { ...configured, pubkey: 'not-a-key' },
    { ...configured, pubkey: 'secret key material must never be placed here' },
  ]) {
    assert.equal(inspectUpdaterConfig(broken).status, 'invalid');
  }
});

test('overlay merge preserves unrelated config and replaces updater fields wholesale', () => {
  const base = { productName: 'app', plugins: { updater: { pubkey: '', endpoints: [] } } };
  const merged = mergeConfig(base, {
    bundle: { createUpdaterArtifacts: true },
    plugins: { updater: configured },
  });
  assert.equal(merged.productName, 'app');
  assert.equal(merged.bundle.createUpdaterArtifacts, true);
  assert.deepEqual(merged.plugins.updater, configured);
  assert.equal(base.plugins.updater.pubkey, '');
});

test('npm, lockfile, app config and Cargo version locations must agree and be SemVer', () => {
  const packageJson = { version: '0.2.0' };
  const packageLock = { version: '0.2.0', packages: { '': { version: '0.2.0' } } };
  const tauriConfig = { version: '0.2.0' };
  const cargoToml = '[package]\nname = "139PanNext"\nversion = "0.2.0"\n';
  const cargoLock = '[[package]]\nname = "other"\nversion = "9.9.9"\n\n[[package]]\nname = "139PanNext"\nversion = "0.2.0"\n';
  assert.deepEqual(inspectVersionSync({ packageJson, packageLock, tauriConfig, cargoToml, cargoLock }), []);
  assert.ok(inspectVersionSync({ packageJson, packageLock, tauriConfig: { version: '0.2.1' }, cargoToml, cargoLock }).length > 0);
  assert.ok(inspectVersionSync({ packageJson, packageLock, tauriConfig, cargoToml: cargoToml.replace('0.2.0', '0.3.0'), cargoLock }).length > 0);
  assert.ok(inspectVersionSync({ packageJson, packageLock, tauriConfig, cargoToml, cargoLock: cargoLock.replace('version = "0.2.0"', 'version = "0.2.1"').replace('[[package]]\nname = "other"\nversion = "9.9.9"', '[[package]]\nname = "other"\nversion = "0.2.0"').replace('version = "0.2.1"\n\n', 'version = "9.9.9"\n\n') }).length > 0);
  assert.ok(inspectVersionSync({ packageJson, packageLock: { ...packageLock, version: '0.2.1' }, tauriConfig, cargoToml, cargoLock }).length > 0);
  assert.ok(inspectVersionSync({ packageJson, packageLock: { ...packageLock, packages: { '': { version: '0.2.1' } } }, tauriConfig, cargoToml, cargoLock }).length > 0);
  assert.ok(inspectVersionSync({ packageJson: { version: 'v0.2' }, packageLock: { version: 'v0.2', packages: { '': { version: 'v0.2' } } }, tauriConfig: { version: 'v0.2' }, cargoToml: cargoToml.replace('0.2.0', 'v0.2'), cargoLock: cargoLock.replace('version = "0.2.0"', 'version = "v0.2"') }).length > 0);
});

test('manifest has only Tauri fields, preserves plain notes, and uses windows-x86_64', () => {
  const manifest = buildManifest({
    version: '0.2.1',
    notes: '<script>alert(1)</script> 普通文本 & 换行\n第二行',
    date: '2026-12-26T00:00:00Z',
    signature,
    url: 'https://updates.example.com/0.2.1/app.exe',
  });
  assert.deepEqual(Object.keys(manifest), ['version', 'notes', 'pub_date', 'platforms']);
  assert.equal(manifest.notes, '<script>alert(1)</script> 普通文本 & 换行\n第二行');
  assert.deepEqual(Object.keys(manifest.platforms), ['windows-x86_64']);
  assert.equal(manifest.platforms['windows-x86_64'].signature, signature.trim());
  assert.equal(manifest.pub_date, '2026-12-26T00:00:00Z');
});

test('manifest rejects insecure URLs, credentials, wrong platform/version and blank signature', () => {
  const input = {
    version: '0.2.1',
    notes: '',
    date: '2026-12-26T00:00:00Z',
    signature,
    url: 'https://updates.example.com/0.2.1/app.exe',
  };
  for (const broken of [
    { ...input, url: 'http://updates.example.com/0.2.1/app.exe' },
    { ...input, url: 'https://user:token@updates.example.com/0.2.1/app.exe' },
    { ...input, url: 'file:///C:/app.exe' },
    { ...input, target: 'windows-x64' },
    { ...input, version: 'v0.2.1' },
    { ...input, version: '0.2' },
    { ...input, signature: '   ' },
    { ...input, signature: 'not-a-signature' },
    { ...input, date: 'not-a-date' },
  ]) {
    assert.throws(() => buildManifest(broken));
  }
});

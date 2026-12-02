#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const profile = process.argv[2] ?? 'release';
if (profile !== 'dev' && profile !== 'release') {
  console.error(`usage: prepare-sidecar.mjs [dev|release]`);
  process.exit(2);
}

const demoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const hostManifest = path.join(demoRoot, 'host', 'Cargo.toml');
const hostTriple = execFileSync('rustc', ['--print', 'host-tuple'], { encoding: 'utf8' }).trim();
const targetTriple = process.env.TARGET_TRIPLE ?? process.env.TAURI_ENV_TARGET_TRIPLE ?? hostTriple;
const exe = targetTriple.includes('windows') ? '.exe' : '';
const profileDir = profile === 'dev' ? 'debug' : 'release';

const universal = targetTriple === 'universal-apple-darwin';
const buildTriples = universal
  ? ['aarch64-apple-darwin', 'x86_64-apple-darwin']
  : [targetTriple];

const cargoArgs = ['build', '--manifest-path', hostManifest, '--bin', 'rust-glass-host'];
if (profile === 'release') cargoArgs.push('--release');
for (const triple of buildTriples) {
  const args = [...cargoArgs];
  if (universal || triple !== hostTriple) args.push('--target', triple);
  execFileSync('cargo', args, { cwd: demoRoot, stdio: 'inherit' });
}

const metadata = JSON.parse(execFileSync(
  'cargo',
  ['metadata', '--no-deps', '--format-version', '1', '--manifest-path', hostManifest],
  { cwd: demoRoot, encoding: 'utf8' },
));
let targetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(demoRoot, process.env.CARGO_TARGET_DIR)
  : metadata.target_directory;
if (!universal && targetTriple !== hostTriple) targetDir = path.join(targetDir, targetTriple);

const destinationDir = path.join(demoRoot, 'src-tauri', 'binaries');
const destination = path.join(destinationDir, `rust-glass-host-${targetTriple}${exe}`);
mkdirSync(destinationDir, { recursive: true });
if (universal) {
  const inputs = [];
  for (const triple of buildTriples) {
    const source = path.join(targetDir, triple, profileDir, `rust-glass-host${exe}`);
    const archDestination = path.join(destinationDir, `rust-glass-host-${triple}${exe}`);
    copyFileSync(source, archDestination);
    chmodSync(archDestination, 0o755);
    console.log(`sidecar: ${path.relative(demoRoot, archDestination)}`);
    inputs.push(archDestination);
  }
  execFileSync('lipo', ['-create', '-output', destination, ...inputs], { stdio: 'inherit' });
  chmodSync(destination, 0o755);
} else {
  const source = path.join(targetDir, profileDir, `rust-glass-host${exe}`);
  copyFileSync(source, destination);
  if (process.platform !== 'win32') chmodSync(destination, 0o755);
}
console.log(`sidecar: ${path.relative(demoRoot, destination)}`);

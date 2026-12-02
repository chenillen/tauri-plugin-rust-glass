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

const cargoArgs = ['build', '--manifest-path', hostManifest, '--bin', 'rust-glass-host'];
if (profile === 'release') cargoArgs.push('--release');
if (targetTriple !== hostTriple) cargoArgs.push('--target', targetTriple);
execFileSync('cargo', cargoArgs, { cwd: demoRoot, stdio: 'inherit' });

const metadata = JSON.parse(execFileSync(
  'cargo',
  ['metadata', '--no-deps', '--format-version', '1', '--manifest-path', hostManifest],
  { cwd: demoRoot, encoding: 'utf8' },
));
let targetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(demoRoot, process.env.CARGO_TARGET_DIR)
  : metadata.target_directory;
if (targetTriple !== hostTriple) targetDir = path.join(targetDir, targetTriple);

const source = path.join(targetDir, profileDir, `rust-glass-host${exe}`);
const destinationDir = path.join(demoRoot, 'src-tauri', 'binaries');
const destination = path.join(destinationDir, `rust-glass-host-${targetTriple}${exe}`);
mkdirSync(destinationDir, { recursive: true });
copyFileSync(source, destination);
if (process.platform !== 'win32') chmodSync(destination, 0o755);
console.log(`sidecar: ${path.relative(demoRoot, destination)}`);

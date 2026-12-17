// 构建 quick-cli。
//
// Tauri 会自动把 Cargo 包里的附加 bin 一起打包（见 `default-run`），
// 不需要再复制到 `src-tauri/binaries` 或配置 `externalBin`。
//
// 用法：
//   node scripts/prepare-cli.mjs            # debug，供 tauri dev 使用
//   node scripts/prepare-cli.mjs --release  # release，供 tauri build 使用

import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import './ensure-dist.mjs';

const release = process.argv.includes('--release');
const manifest = join('src-tauri', 'Cargo.toml');

const args = ['build', '--manifest-path', manifest, '--bin', 'quick-cli'];
if (release) args.push('--release');
console.log(`[quick-cli] cargo ${args.join(' ')}`);
execFileSync('cargo', args, { stdio: 'inherit' });
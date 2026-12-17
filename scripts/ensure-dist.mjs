// 确保前端产物目录存在。
//
// Tauri 的 `generate_context!()` 在编译期检查 `frontendDist` 路径是否存在，
// 即使只构建 quick-cli 或运行 cargo test 也会触发检查；开发模式 / 校验流程
// 不需要真实的前端产物，创建一个空目录即可，正式构建会再写入实际文件。

import { mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

mkdirSync(fileURLToPath(new URL('../dist', import.meta.url)), { recursive: true });

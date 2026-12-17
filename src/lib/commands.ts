/**
 * 终端命令宏的纯数据逻辑
 *
 * 与后端 `command_macros::validate_custom_commands` 保持同一套规则，
 * 前端校验只负责把错误就近展示给用户，最终以设置保存时的后端校验为准。
 */

import type { CustomCommand } from './clipboard';

/** 与后端一致的单条上限 */
export const MAX_CUSTOM_COMMANDS = 50;
/** 与后端一致的字段上限（名称按字符，模板按 UTF-8 字节） */
export const MAX_COMMAND_NAME_LENGTH = 96;
export const MAX_COMMAND_TEMPLATE_BYTES = 4096;

/**
 * 连续 token 最大字节数（合法 token 只有 ASCII，字节数等于长度）
 */
const MAX_TOKEN_LENGTH = 32;

/** Windows 保留设备名不能作为入口文件名 */
const WINDOWS_RESERVED_NAMES = new Set([
  'CON',
  'PRN',
  'AUX',
  'NUL',
  'COM1',
  'COM2',
  'COM3',
  'COM4',
  'COM5',
  'COM6',
  'COM7',
  'COM8',
  'COM9',
  'LPT1',
  'LPT2',
  'LPT3',
  'LPT4',
  'LPT5',
  'LPT6',
  'LPT7',
  'LPT8',
  'LPT9',
]);

/** 名称规范化：去掉首尾空白并把词间空白压成单个空格 */
export function normalizeCommandName(raw: string): string {
  return raw.trim().split(/\s+/).filter(Boolean).join(' ');
}

/** UTF-8 字节数，与 Rust `String::len` 对齐（后端模板上限按字节计） */
export function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (const char of value) {
    const code = char.codePointAt(0) ?? 0;
    if (code <= 0x7f) bytes += 1;
    else if (code <= 0x7ff) bytes += 2;
    else if (code <= 0xffff) bytes += 3;
    else bytes += 4;
  }
  return bytes;
}

/**
 * 校验一条命令草稿。
 *
 * `excludeIndex` 是这条草稿在现有列表中的位置（新增时为 `null`），
 * 用于重名/首词大小写比对时跳过自己。
 *
 * @returns 错误文案；通过校验返回 `null`
 */
export function validateCustomCommand(
  commands: CustomCommand[],
  draft: CustomCommand,
  excludeIndex: number | null,
): string | null {
  const name = draft.name.trim();
  if (!name) return '请输入命令名称';
  if (name.length > MAX_COMMAND_NAME_LENGTH) return '命令名称过长';

  const tokens = name.split(/\s+/);
  if (tokens.length > 3) return '名称最多包含 3 个词，如 g c';

  const tokenPattern = /^[A-Za-z0-9][A-Za-z0-9_-]*$/;
  if (tokens.some((token) => token.length > MAX_TOKEN_LENGTH || !tokenPattern.test(token))) {
    return '每个词只能包含字母、数字、_ 或 -，且以字母或数字开头';
  }
  const firstToken = tokens[0] ?? '';
  const upperFirst = firstToken.toUpperCase();
  if (upperFirst === 'QUICK-CLI') {
    return 'quick-cli 是保留名称';
  }
  if (WINDOWS_RESERVED_NAMES.has(upperFirst)) {
    return 'CON、NUL 等 Windows 设备名不能作为命令名';
  }

  const normalized = tokens.join(' ').toLowerCase();
  const others = commands.filter((_, index) => index !== excludeIndex);

  const duplicate = others.some(
    (command) => normalizeCommandName(command.name).toLowerCase() === normalized,
  );
  if (duplicate) return '命令名称重复';

  const caseConflict = others.some((command) => {
    const otherFirst = normalizeCommandName(command.name).split(' ')[0] ?? '';
    return (
      otherFirst.toLowerCase() === firstToken.toLowerCase() && otherFirst !== firstToken
    );
  });
  if (caseConflict) return '同一入口的命令首词大小写需一致';

  if (!draft.template.trim()) return '请输入要执行的命令';
  if (draft.template.includes('\0')) return '命令内容不能包含空字符';
  if (utf8ByteLength(draft.template) > MAX_COMMAND_TEMPLATE_BYTES) {
    return '命令内容过长';
  }
  return null;
}

/**
 * 把草稿写回列表，返回新数组（不修改入参）。
 *
 * `index` 为 `null` 表示追加；越界索引视作非法调用，原样返回。
 */
export function upsertCustomCommand(
  commands: CustomCommand[],
  draft: CustomCommand,
  index: number | null,
): CustomCommand[] {
  if (index === null) return [...commands, draft];
  if (index < 0 || index >= commands.length) return commands;
  return commands.map((command, current) => (current === index ? draft : command));
}

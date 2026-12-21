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

/** shell / 解释器名不能作为入口（会劫持系统命令，Windows 下 sh 还会递归） */
const RESERVED_ENTRY_NAMES = new Set([
  'SH',
  'BASH',
  'ZSH',
  'FISH',
  'DASH',
  'CMD',
  'POWERSHELL',
  'PWSH',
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
 * 校验名称规则、冲突与模板，不含 shell 保留名。
 *
 * 单独拆出是因为整表校验要允许旧版本已存在的 `sh` 等条目；
 * shell 保留名只拦「新增 / 改名」。
 */
function validateCommandFields(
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
 * 校验一条命令草稿。
 *
 * `excludeIndex` 是这条草稿在现有列表中的位置（新增时为 `null`），
 * 用于重名/首词大小写比对时跳过自己。
 *
 * shell / 解释器名只在新增或改名时拒绝；编辑已有同名命令保留兼容，
 * 避免旧版本配置的 `sh` 之类命令无法保存。
 *
 * @returns 错误文案；通过校验返回 `null`
 */
export function validateCustomCommand(
  commands: CustomCommand[],
  draft: CustomCommand,
  excludeIndex: number | null,
): string | null {
  const reason = validateCommandFields(commands, draft, excludeIndex);
  if (reason) return reason;

  const tokens = draft.name.trim().split(/\s+/);
  const upperFirst = (tokens[0] ?? '').toUpperCase();
  if (!RESERVED_ENTRY_NAMES.has(upperFirst)) return null;

  const normalized = tokens.join(' ').toLowerCase();
  const editingSameName =
    excludeIndex !== null &&
    excludeIndex >= 0 &&
    excludeIndex < commands.length &&
    normalizeCommandName(commands[excludeIndex]!.name).toLowerCase() === normalized;
  return editingSameName ? null : 'sh、bash 等 shell 入口不能作为命令名';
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

/**
 * 校验整份命令列表；错误文案带命令名，便于导入预览定位。
 *
 * 与后端 `validate_custom_commands` 一致，但**不检查 shell 保留名**：
 * 本地旧配置可能已存在这类命令，导入的条目已由后端解析阶段拦截。
 */
export function validateCustomCommandList(commands: CustomCommand[]): string | null {
  if (commands.length > MAX_CUSTOM_COMMANDS) {
    return `自定义命令最多 ${MAX_CUSTOM_COMMANDS} 条`;
  }
  for (let index = 0; index < commands.length; index += 1) {
    const command = commands[index]!;
    const reason = validateCommandFields(commands, command, index);
    if (reason) {
      const label = normalizeCommandName(command.name) || '未命名';
      return `命令「${label}」：${reason}`;
    }
  }
  return null;
}

/** 导入合并策略 */
export type ImportStrategy = 'keepLocal' | 'overwrite' | 'replaceAll';

/** 导入预览里单条命令相对本地的状态 */
export type ImportRowStatus = 'new' | 'conflict' | 'identical';

/** 导入预览的一行 */
export interface ImportRow {
  command: CustomCommand;
  status: ImportRowStatus;
}

/** 合并结果：预览行、最终列表与计数 */
export interface ImportMergeResult {
  rows: ImportRow[];
  commands: CustomCommand[];
  /** 本地没有、追加进来的条数 */
  added: number;
  /** `overwrite` 下被导入内容替换的条数 */
  replaced: number;
  /** 同名冲突但保留本地的条数 */
  kept: number;
  /** 同名且模板完全一致的条数 */
  identical: number;
  /** 合并后的总条数 */
  total: number;
}

/** 名称比较键：与重名判定一致（去首尾、折叠空白、忽略大小写） */
function commandKey(command: CustomCommand): string {
  return normalizeCommandName(command.name).toLowerCase();
}

/** 逐条比较导入内容与本地命令，供预览展示 */
export function previewImportedCommands(
  local: CustomCommand[],
  incoming: CustomCommand[],
): ImportRow[] {
  const localByName = new Map(local.map((command) => [commandKey(command), command]));
  return incoming.map((command) => {
    const existing = localByName.get(commandKey(command));
    if (!existing) return { command, status: 'new' as const };
    return {
      command,
      status: (existing.template === command.template ? 'identical' : 'conflict') as ImportRowStatus,
    };
  });
}

/**
 * 按策略合并导入命令（不修改入参）。
 *
 * - `keepLocal`：只追加本地没有的命令，同名冲突保留本地（默认，最安全）
 * - `overwrite`：同名冲突用导入内容原位替换，其余追加
 * - `replaceAll`：完全以导入列表为准
 *
 * 模板相同视为无变化，任何策略下都不改动本地那条。
 */
export function mergeImportedCommands(
  local: CustomCommand[],
  incoming: CustomCommand[],
  strategy: ImportStrategy,
): ImportMergeResult {
  const rows = previewImportedCommands(local, incoming);

  if (strategy === 'replaceAll') {
    const commands = incoming.map((command) => ({ ...command }));
    return {
      rows,
      commands,
      added: rows.filter((row) => row.status === 'new').length,
      replaced: rows.filter((row) => row.status === 'conflict').length,
      kept: 0,
      identical: rows.filter((row) => row.status === 'identical').length,
      total: commands.length,
    };
  }

  const localIndex = new Map(local.map((command, index) => [commandKey(command), index]));
  const commands = [...local];
  let added = 0;
  let replaced = 0;
  let kept = 0;
  let identical = 0;

  for (const { command, status } of rows) {
    if (status === 'new') {
      commands.push({ ...command });
      added += 1;
      continue;
    }
    if (status === 'identical') {
      identical += 1;
      continue;
    }
    if (strategy === 'overwrite') {
      const index = localIndex.get(commandKey(command));
      if (index !== undefined) {
        commands[index] = { ...command };
        replaced += 1;
      }
      continue;
    }
    kept += 1;
  }

  return {
    rows,
    commands,
    added,
    replaced,
    kept,
    identical,
    total: commands.length,
  };
}

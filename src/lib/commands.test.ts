import { describe, expect, it } from 'vitest';
import {
  MAX_COMMAND_TEMPLATE_BYTES,
  mergeImportedCommands,
  normalizeCommandName,
  previewImportedCommands,
  upsertCustomCommand,
  utf8ByteLength,
  validateCustomCommand,
  validateCustomCommandList,
} from './commands';
import type { CustomCommand } from './clipboard';

const EXISTING: CustomCommand[] = [
  { name: 'g c', template: 'git add . && git commit -m "${1:-feat}"' },
  { name: 'g p', template: 'git push' },
];

describe('normalizeCommandName', () => {
  it('压掉首尾与词间多余空白', () => {
    expect(normalizeCommandName('  g   c  ')).toBe('g c');
  });

  it('全是空白时得到空串', () => {
    expect(normalizeCommandName('   ')).toBe('');
  });
});

describe('utf8ByteLength', () => {
  it('按 UTF-8 字节计长', () => {
    expect(utf8ByteLength('abc')).toBe(3);
    expect(utf8ByteLength('中')).toBe(3);
    expect(utf8ByteLength('é')).toBe(2);
    expect(utf8ByteLength('😀')).toBe(4);
  });
});

describe('validateCustomCommand', () => {
  it('合法草稿通过校验', () => {
    expect(
      validateCustomCommand(EXISTING, { name: 'g m', template: 'git merge "$1"' }, null),
    ).toBeNull();
  });

  it('名称为空时拒绝', () => {
    expect(validateCustomCommand([], { name: '  ', template: 'ls' }, null)).toBe(
      '请输入命令名称',
    );
  });

  it('超过 3 个词时拒绝', () => {
    expect(
      validateCustomCommand([], { name: 'a b c d', template: 'ls' }, null),
    ).toBe('名称最多包含 3 个词，如 g c');
  });

  it('词里含非法字符时拒绝', () => {
    expect(
      validateCustomCommand([], { name: 'g .c', template: 'ls' }, null),
    ).toBe('每个词只能包含字母、数字、_ 或 -，且以字母或数字开头');
  });

  it('保留名称 quick-cli 被拒绝（忽略大小写）', () => {
    expect(
      validateCustomCommand([], { name: 'Quick-CLI', template: 'ls' }, null),
    ).toBe('quick-cli 是保留名称');
  });

  it('Windows 保留设备名被拒绝', () => {
    expect(validateCustomCommand([], { name: 'con', template: 'ls' }, null)).toBe(
      'CON、NUL 等 Windows 设备名不能作为命令名',
    );
    expect(
      validateCustomCommand([], { name: 'lpt1 x', template: 'ls' }, null),
    ).toBe('CON、NUL 等 Windows 设备名不能作为命令名');
  });

  it('shell / 解释器入口被拒绝', () => {
    for (const name of ['sh', 'Bash', 'cmd', 'powershell', 'pwsh']) {
      expect(validateCustomCommand([], { name, template: 'ls' }, null)).toBe(
        'sh、bash 等 shell 入口不能作为命令名',
      );
    }
  });

  it('旧版本已有的 shell 命令可继续编辑，改名仍被拒绝', () => {
    const legacy: CustomCommand[] = [
      { name: 'sh', template: 'ls' },
      { name: 'g c', template: 'git status' },
    ];
    expect(validateCustomCommand(legacy, legacy[0]!, 0)).toBeNull();
    expect(validateCustomCommand(legacy, { name: 'bash', template: 'ls' }, 0)).toBe(
      'sh、bash 等 shell 入口不能作为命令名',
    );
    expect(
      validateCustomCommand(legacy, { name: 'sh c', template: 'ls' }, null),
    ).toBe('sh、bash 等 shell 入口不能作为命令名');
  });

  it('与已有命令重名时拒绝（忽略大小写与多余空白）', () => {
    expect(
      validateCustomCommand(EXISTING, { name: ' G  C ', template: 'ls' }, null),
    ).toBe('命令名称重复');
  });

  it('编辑自己时不算重名', () => {
    expect(
      validateCustomCommand(EXISTING, { name: 'g c', template: 'git status' }, 0),
    ).toBeNull();
  });

  it('同一入口首词大小写不一致时拒绝', () => {
    expect(
      validateCustomCommand(EXISTING, { name: 'G m', template: 'ls' }, null),
    ).toBe('同一入口的命令首词大小写需一致');
  });

  it('模板为空时拒绝', () => {
    expect(
      validateCustomCommand([], { name: 'g c', template: '   ' }, null),
    ).toBe('请输入要执行的命令');
  });

  it('模板超长时拒绝（按 UTF-8 字节计）', () => {
    // 1366 个汉字 = 4098 字节，字符数只有 1366，但后端按字节拒绝
    expect(
      validateCustomCommand(
        [],
        { name: 'g c', template: '中'.repeat(1366) },
        null,
      ),
    ).toBe('命令内容过长');
    expect(
      validateCustomCommand(
        [],
        { name: 'g c', template: '中'.repeat(1365) },
        null,
      ),
    ).toBeNull();
    expect(
      validateCustomCommand(
        [],
        { name: 'g c', template: 'x'.repeat(MAX_COMMAND_TEMPLATE_BYTES + 1) },
        null,
      ),
    ).toBe('命令内容过长');
  });

  it('模板包含空字符时拒绝', () => {
    expect(
      validateCustomCommand([], { name: 'g c', template: 'ls\0' }, null),
    ).toBe('命令内容不能包含空字符');
  });
});

describe('upsertCustomCommand', () => {
  it('新增时追加到末尾且不修改原数组', () => {
    const draft: CustomCommand = { name: 'g m', template: 'git merge "$1"' };
    const next = upsertCustomCommand(EXISTING, draft, null);

    expect(next).toHaveLength(3);
    expect(next[2]).toEqual(draft);
    expect(EXISTING).toHaveLength(2);
  });

  it('编辑时原位替换且保持顺序', () => {
    const draft: CustomCommand = { name: 'g c', template: 'git status' };
    const next = upsertCustomCommand(EXISTING, draft, 0);

    expect(next.map((command) => command.name)).toEqual(['g c', 'g p']);
    expect(next[0]).toEqual(draft);
    expect(EXISTING[0]!.template).toBe('git add . && git commit -m "${1:-feat}"');
  });

  it('索引越界时原样返回', () => {
    const draft: CustomCommand = { name: 'g x', template: 'ls' };
    expect(upsertCustomCommand(EXISTING, draft, 9)).toBe(EXISTING);
  });
});

describe('validateCustomCommandList', () => {
  it('合法列表通过', () => {
    expect(validateCustomCommandList(EXISTING)).toBeNull();
  });

  it('超过 50 条时拒绝', () => {
    const full = Array.from({ length: 51 }, (_, index) => ({
      name: `g${index}`,
      template: 'git status',
    }));
    expect(validateCustomCommandList(full)).toBe('自定义命令最多 50 条');
  });

  it('重复名称带出命令名，便于预览定位', () => {
    expect(
      validateCustomCommandList([
        { name: 'g c', template: 'ls' },
        { name: 'G C', template: 'ls' },
      ]),
    ).toBe('命令「g c」：命令名称重复');
  });

  it('旧配置里的 shell 命令不阻塞整表校验', () => {
    expect(
      validateCustomCommandList([
        { name: 'sh', template: 'ls' },
        { name: 'g c', template: 'git status' },
      ]),
    ).toBeNull();
  });

  it('合并后与本地首词大小写冲突时拒绝', () => {
    expect(
      validateCustomCommandList([
        { name: 'g p', template: 'ls' },
        { name: 'G c', template: 'ls' },
      ]),
    ).toBe('命令「g p」：同一入口的命令首词大小写需一致');
  });
});

describe('previewImportedCommands', () => {
  it('区分新增、冲突与无变化（忽略大小写与空白）', () => {
    const rows = previewImportedCommands(EXISTING, [
      { name: ' G  C ', template: 'git status' },
      { name: 'g p', template: 'git push' },
      { name: 'g m', template: 'git merge "$1"' },
    ]);

    expect(rows.map((row) => row.status)).toEqual(['conflict', 'identical', 'new']);
    expect(rows[0]!.command.name).toBe(' G  C ');
  });

  it('本地为空时全部是新增', () => {
    const rows = previewImportedCommands([], EXISTING);
    expect(rows.every((row) => row.status === 'new')).toBe(true);
  });
});

describe('mergeImportedCommands', () => {
  const incoming: CustomCommand[] = [
    { name: 'g c', template: 'git status' },
    { name: 'g p', template: 'git push' },
    { name: 'g m', template: 'git merge "$1"' },
  ];

  it('keepLocal 只追加新命令，冲突保留本地', () => {
    const result = mergeImportedCommands(EXISTING, incoming, 'keepLocal');

    expect(result.commands.map((command) => command.name)).toEqual(['g c', 'g p', 'g m']);
    expect(result.commands[0]!.template).toBe(EXISTING[0]!.template);
    expect(result.commands[2]!.template).toBe('git merge "$1"');
    expect(result).toMatchObject({ added: 1, replaced: 0, kept: 1, identical: 1, total: 3 });
  });

  it('overwrite 原位替换同名冲突且保持顺序', () => {
    const result = mergeImportedCommands(EXISTING, incoming, 'overwrite');

    expect(result.commands.map((command) => command.name)).toEqual(['g c', 'g p', 'g m']);
    expect(result.commands[0]!.template).toBe('git status');
    expect(result).toMatchObject({ added: 1, replaced: 1, kept: 0, identical: 1, total: 3 });
  });

  it('replaceAll 完全以导入列表为准', () => {
    const result = mergeImportedCommands(EXISTING, incoming, 'replaceAll');

    expect(result.commands).toEqual(incoming);
    expect(result.total).toBe(3);
    expect(result).toMatchObject({ added: 1, replaced: 1, kept: 0, identical: 1 });
  });

  it('导入列表为空时合并策略不变，replaceAll 清空', () => {
    for (const strategy of ['keepLocal', 'overwrite'] as const) {
      const result = mergeImportedCommands(EXISTING, [], strategy);
      expect(result.commands).toEqual(EXISTING);
      expect(result.total).toBe(EXISTING.length);
    }
    // UI 会禁用空文件导入；纯函数保持 replaceAll 的字面语义
    const replaced = mergeImportedCommands(EXISTING, [], 'replaceAll');
    expect(replaced.commands).toEqual([]);
    expect(replaced.total).toBe(0);
  });

  it('不修改本地与导入入参', () => {
    const local = [{ name: 'g c', template: 'git status' }];
    const imported = [{ name: 'g c', template: 'git stash' }];
    const result = mergeImportedCommands(local, imported, 'overwrite');

    expect(local[0]!.template).toBe('git status');
    expect(imported[0]!.template).toBe('git stash');
    expect(result.commands[0]!.template).toBe('git stash');
    expect(result.commands[0]).not.toBe(imported[0]);
  });
});

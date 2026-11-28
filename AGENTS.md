## Shell 命令

优先通过 `rtk` 执行 Shell 命令；不支持的命令或需要原始输出时使用 `rtk proxy`。若 RTK 不可用，说明后使用原生命令。

## 测试约束

- 测试、冒烟验证及样书检查禁止导入 Apple Books，禁止调用 `open -a Books` 或在实际转换命令中使用 `--books`。
- 所有测试中的 EPUB 转换命令必须显式传入 `--no-books`，包括 `--dry-run`，避免用户配置 `books = true` 触发导入。
- 测试产物只保存在项目 `target/` 或临时目录；使用 EPUB 结构检查、图片检查及 EPUBCheck 验证。
- 后续如需验证 Books 导入逻辑，只能模拟调用，不能操作真实书库。

## 代码结构检查

- 修改 Rust 代码后运行 [`deslop-please`](https://github.com/deterministic-machines/deslop-please)，检查模块结构是否变差。
- `deslop-please` 报出的错误要从设计上修复，不要靠机械搬移代码来消除报错。
    - `module-cycle` 和 `tangle`：先想清楚每个模块属于哪一层抽象，再决定依赖方向。
    - `field-leak` 和 `shallow-module`：先弄清这些字段或函数为什么存在、被怎样使用，能否收到一个窄接口后面；整体修复，不要一处一处补。
    - 画图说明修改前后的结构，帮助用户理解。

# 代码工具生态的做法调研 — 2026-11-29

配套 `docs/assessments/SURFACE-MAP-2026-11-28.md`（ARCHMELD 自身暴露面）与 `SURFACE-PRACTICES-2026-11-28.md`（agent 产品侧）。本篇换一个生态位：ARCHMELD 不是 agent，而是代码证据工具。同类是语言服务器、索引器、静态分析器、codemod 与 CLI 检查工具。它们怎么分"计算"与"落盘"、怎么约束写入、怎么给 CI 信号，比 agent 产品更有参考价值。

方法：官方规范、厂商文档、仓库源码优先；每条附 URL。标 `[直读]` 的由本机直接抓取，标 `[引用]` 的由检索代理依据官方来源整理，标 `[未验证]` 的只有二手描述。

## 结论

1. **同类工具的共同形态是"计算 / 落盘"分离。** 语言服务器返回 `WorkspaceEdit`，由客户端应用；SCIP 索引器只产出 `.scip` 工件，上传是另一步；CodeQL 产出数据库与 SARIF；Semgrep 默认只扫描，`--autofix` 才写。工具负责"描述变化"，写盘由编辑器、发布步骤或用户完成。
2. **只读是默认，写入是显式 flag 或独立 verb。** `gopls` 无 flag 时打印文件内容、`-w` 才写；`prettier` 默认 stdout、`--write` 才落盘；`semgrep --autofix` 明确警告可能丢数据；`cargo fix` 还要求仓库是干净的。
3. **只读模式是注册过滤，不是注释。** filesystem MCP 的 `--read-only` 把写工具从 `tools/list` 移除，调用返回 unknown tool；GitHub MCP 的 `--read-only` 优先于显式 `--tools`；Serena 用 `can_edit()` 类标记统一摘除编辑工具。反过来，Git MCP 默认 14 个工具全暴露、无只读模式，是明确的反例。
4. **根在进程启动时由操作者绑定，模型不能加宽。** filesystem 的允许目录 + `--confine-roots`、Repomix 的 `--sandbox`、gopls 的 `--workspace` 都是这个模型；Serena 的 `activate_project` 允许模型在运行中换根，是反例。
5. **只读不是沙箱，真正的边界是凭证、角色或进程隔离。** Serena 文档直言 `read_only` 拦不住 REPL 里的代码；Postgres 的只读事务可以用 `ROLLBACK; DROP ...` 逃逸；GitHub MCP 的 `--read-only` 只过滤工具，token 本身仍能写。这一点与 agent 侧调研一致。

## 一、同类工具怎么划分

| 工具 | 写源码？ | 默认 | 谁执行写入 | 对外（MCP/远程） |
|---|---|---|---|---|
| LSP server（clangd/rust-analyzer/gopls） | 否，返回 `WorkspaceEdit`/`TextEdit[]` | 计算 | 编辑器客户端 | gopls 有 MCP，全部只读 |
| SCIP 索引器 | 否 | 产出 `.scip` | 上传/服务另一步 | 经 Sourcegraph |
| Sourcegraph Batch Changes | 是，仅 publish 步 | preview → apply → publish | Sourcegraph / code host | MCP 只读 |
| Glean / Kythe | 否 | index → facts/DB | 无 | 无 |
| CodeQL | 否 | 数据库 + SARIF | 开发者接受 Autofix | GitHub MCP 只改 alert 状态 |
| Semgrep | 仅 `--autofix` | 只扫描 | Semgrep CLI，用户显式要求 | MCP 无 autofix 工具 |
| Zoekt / OpenGrok / Joern | 否 | 索引工件 | 无 | 无 |
| CodeGraph（上游） | 否 | 只读证据 | 只写自己的索引 | 42 工具，core profile 8 |
| Serena | 是（编辑工具） | 读写，只读需按项目开启 | server | 28 默认工具 |
| Repomix | 写 `.claude/skills`（仅 `generate_skill`） | 宽读 | server | 6 工具 |
| filesystem MCP | 是 | 读写，`--read-only` 可关 | server | 16 工具 |
| Git MCP | 是 | 全写，无只读模式 | server | 14 工具 |

## 二、逐类要点

### 2.1 语言服务器：编辑是数据，应用是客户端的事

- LSP 的 `textDocument/rename` 是"请服务器计算一个 workspace 变更，以便客户端执行重命名"，返回 `WorkspaceEdit | null`；非法新名字返回结构化 `ResponseError`，不产生副作用。`textDocument/prepareRename` 让客户端在提交前先验证 `[引用]` https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_rename 。
- `workspace/applyEdit` 明确是 server→client 请求，受客户端能力 `workspace.applyEdit` 约束，返回 `ApplyWorkspaceEditResult { applied, failureReason, failedChange }`。命令也不绕过它：`workspace/executeCommand` 通常只是构造 `WorkspaceEdit` 再发 `applyEdit` `[引用]`。
- 确认是可选元数据：`ChangeAnnotation.needsConfirmation` 只有客户端声明 `honorsChangeAnnotations` 才生效；协议不强制确认。失败处理由客户端能力声明：`abort | transactional | textOnlyTransactional | undo` `[引用]`。
- clangd 自身不写文件，所有修复、格式化、重命名都是 edit；批量场景用 `clangd-indexer` 产出 `.idx`，`clangd --check` 以退出码 3 表示检查失败 `[引用]`。clang-tidy 的 `-fix` 也是显式 opt-in，`--export-fixes` 先生成 YAML 再由 `clang-apply-replacements` 应用——"工具计算、另一工具应用"的典型 `[引用]` https://clang.llvm.org/extra/clang-tidy/ 。
- rust-analyzer 的格式化把源码从 stdin 喂给 rustfmt、从 stdout 取回，再转成 edit，从不带 `--write` `[引用]`。
- gopls CLI 默认"只打印编辑后的内容"，`-w` 写盘、`-d` 输出 diff、`-l` 列文件；源码注释里甚至留着"应该把默认改成 `-diff`"的 TODO `[引用]` https://github.com/golang/tools/blob/master/gopls/internal/cmd/cmd.go 。
- **gopls 的 MCP server 全部工具 `ReadOnlyHint: true`，包括 `go_rename_symbol`——它返回重命名所需的 edits，由 agent/客户端去应用** `[直读]` https://raw.githubusercontent.com/golang/tools/master/gopls/internal/mcp/mcp.go 。这是与 ARCHMELD 最接近的形态：分析走 MCP，写盘不在工具里。

### 2.2 索引器：工件是接口，上传是另一步

- SCIP 是格式加批量索引器，索引器只产出 `.scip`；`src code-intel upload -file` 是独立命令，用仓库读权限验证身份（GitHub `public_repo`、GitLab `read_api`）`[引用]` https://sourcegraph.com/docs/cli/references/code-intel/upload 。
- Sourcegraph Batch Changes 是三段式：run/preview（生成可审阅的 spec，不发布）→ apply（保存）→ publish（写 code host）。只有 publish 需要仓库写权限；没有写权限仍可 "run the spec and review the result" `[引用]` https://sourcegraph.com/docs/batch-changes 。
- Glean 存事实、Kythe 存图，索引器与查询服务分离，源码只读。Kythe 的设计原则是 **"better to emit incomplete data than to emit incorrect data"**，工具不应因数据不完整而放弃 `[引用]` https://kythe.io/docs/kythe-overview.html 。这与 ARCHMELD 的 candidate/declared/resolved 分级和"unknown 显式表示"是同一原则。
- CodeQL 的 `database create` 生成含源码归档的数据库，`database analyze` 输出 SARIF；Autofix 建议必须由开发者逐条审阅接受。合并门禁是 "Code scanning results" required check，不是扫描器的退出码 `[引用]`。
- Zoekt 产出 shard 文件；OpenGrok 写自己的 Lucene data root；Joern 把 CPG 存进项目目录。都不改源码 `[引用]`。
- 共同点：**索引是快照键控的只读工件；服务层不回写。**

### 2.3 MCP server：注册过滤与根绑定

- filesystem MCP：16 个工具，10 读 6 写；`--read-only` 只注册 `readOnlyHint: true` 的工具，"a call to it fails as an unknown tool"；`--read-only-dir` 让写工具保留但对受保护目录拒绝写入（含 `move_file` 两侧、`copy_file` 目标）；保护在启动时固定，Roots 不能解除 `[直读]` https://raw.githubusercontent.com/modelcontextprotocol/servers/main/src/filesystem/README.md 。
- GitHub MCP：默认 toolsets 含写工具；`--read-only` 或 `GITHUB_READ_ONLY=1` 时 "write tools are skipped ... even if explicitly requested via `--tools`" `[直读]` https://raw.githubusercontent.com/github/github-mcp-server/main/README.md 。它的 token 仍是最终权限，read-only 只是过滤。
- Sourcegraph MCP：只读面（`read_file`、`list_files`、`keyword_search`、`go_to_definition`、`find_references` 等），要求 OAuth `mcp` scope 与 `MCP#ACCESS` RBAC，且 "Users can only read data from repositories they are already allowed to access" `[直读]` https://sourcegraph.com/docs/api/mcp 。
- Semgrep MCP：`semgrep_scan` 只接受 workspace 内的绝对路径，"Files outside the workspace are rejected"；内容写入只落在 `tempfile.mkdtemp`；没有 autofix 工具 `[引用]` https://github.com/semgrep/semgrep/blob/develop/cli/src/semgrep/mcp/server.py 。
- Serena：38 个工具（28 默认），用 `ToolMarkerCanEdit` 标记编辑类，`read_only: true` 时由 `without_editing_tools()` 统一摘除；编辑由 server 直接写盘，无审批门。安全文档明确 `read_only` 不是沙箱，REPL 代码仍可改文件 `[引用]` https://github.com/oraios/serena/blob/main/docs/02-usage/070_security.md 。
- Git MCP：14 个工具（8 读 6 写）**全部默认暴露，没有只读模式**；不带 `--repository` 时可读写任何可达仓库；它靠禁用 hooks/diff drivers、拒绝 `-` 开头 revision 等防注入 `[引用]` https://github.com/modelcontextprotocol/servers/blob/main/src/git/README.md 。
- Postgres：归档版只有 `query`，在 READ ONLY 事务里执行；Postgres MCP Pro 文档指出只读事务可被 `ROLLBACK; DROP TABLE users;` 逃逸，因此解析器要拒绝 `commit`/`rollback`，而最稳的仍是只读数据库角色 `[引用]` https://github.com/crystaldba/postgres-mcp#protected-sql-execution 。

### 2.4 CLI：check 与 write 的约定

| 工具 | 默认 | 写 flag | 检查 flag | 退出码 |
|---|---|---|---|---|
| prettier | 打印结果 | `--write` | `--check` | 0/1/2 `[引用]` |
| black | 就地改写 | 默认 | `--check` | 0/1/123 `[引用]` |
| rustfmt | 就地改写 | 默认 | `--check` | 0/1 `[引用]` |
| gofmt | 打印 | `-w` | `-l`/`-d` | **无文档化退出码** `[引用]` |
| eslint | 只读 | `--fix` | 默认 | 0/1/2 `[引用]` |
| ruff check | 只读 | `--fix`（`--unsafe-fixes` 另开） | 默认 | 0/1/2 `[引用]` |
| cargo fix | 只读 | `--fix` | 默认 | 拒绝脏工作树，除非 `--allow-dirty/--allow-staged/--allow-no-vcs` `[引用]` |
| git diff | 只读 | — | `--exit-code`/`--quiet` | 0/1 `[引用]` |
| terraform plan | 只读预览 | `apply` | `plan` | 0/1/2 仅在 `-detailed-exitcode` 时 `[引用]` |
| kubectl diff | 只读 | — | 默认 | 0/1/>1 `[引用]` |
| gh repo delete | 删除 | 默认 | — | 目标未指定时 `--yes` 被忽略 `[引用]` |
| git clean | 删除 | 默认 | `-n` | 默认拒绝，需 `-f` `[引用]` |

三条可直接照搬的：

- **退出码分三层**：0 干净，1 有发现/有差异（检查成功但发现问题），2 工具或配置失败。Semgrep 更细（3 无效目标、4 无效 pattern、7 无效规则…），并把 `semgrep scan` 与 `semgrep ci` 的默认分开——后者默认对 findings 非零 `[引用]` https://docs.semgrep.dev/cli-reference 。
- **反例：`gofmt -l` 没有文档化退出码**，CI 只能解析 stdout；`terraform plan` 默认对"有变更"仍返回 0，必须加 `-detailed-exitcode`，这是一个已知的 CI 陷阱 `[引用]`。
- **写入前检查仓库状态**：`cargo fix` 默认拒绝脏树，覆盖项是三个具名 flag，而不是一个笼统 `--force` `[引用]`。

### 2.5 工具数量

- CodeGraph 42 个工具，但提供 `--profile=core` 只暴露 8 个（search + symbol info + AI context）`[引用]` https://github.com/codegraph-ai/CodeGraph#profile--narrow-the-mcp-tool-surface 。
- gopls MCP 8 个默认，另有 3 个按需开启 `[直读]`。
- filesystem 16 个（读写全功能）；Serena 28 默认 + 10 可选；GitHub MCP 101 个文档条目，靠 toolset 收窄。
- 结论：只读代码证据 server 的默认带在 **8–12** 个工具比较合理；ARCHMELD 的 8 个在带内。

## 三、共识、分歧与反例

共识：

- 计算与落盘分离；写是显式步骤。
- 只读默认；只读是注册过滤，不是提示。
- 根由操作者在启动时绑定，运行中不能加宽。
- 索引是快照键控的只读工件；上传/发布是独立步骤，用不同权限。
- 检查类命令要有三层退出码契约；findings 不是工具错误。

分歧：

- 工具是否自带 MCP：gopls、Semgrep、Sourcegraph 有；clangd、Zoekt、CodeQL 没有。
- 只读是进程 flag（filesystem/GitHub）还是项目设置（Serena）。
- 写盘点：同一二进制（semgrep `--autofix`）还是独立工具（clang-tidy + clang-apply-replacements、Sourcegraph publish）。

反例（不要学）：

- Serena 的 `read_only` 按项目配置、根可被模型切换、REPL 可绕过。
- Git MCP 默认全写且无只读模式。
- Postgres 把只读事务当安全边界。
- rustfmt / black / terraform fmt 的就地改写默认——对格式化工具合理，对证据工具不合适。
- gofmt 没有退出码契约；terraform plan 的详细退出码是 opt-in。
- 把 annotations 当强制。

## 四、对 ARCHMELD 的映射

### 已经对齐

| ARCHMELD 现状 | 对应实践 |
|---|---|
| MCP 8 个只读工具，无编辑/应用工具 | gopls MCP 全只读；Semgrep MCP 无 autofix；filesystem `--read-only` |
| `source` 只按 entity anchor 取字节，不接受任意路径 | Semgrep 的 workspace 内路径校验；filesystem 允许目录 |
| HTTP 用 workspace handle，启动时 `--allow-workspace` 预授权 | filesystem 命令行允许目录；Sourcegraph 仓库权限 |
| prepare → approve → apply → verify → accept，`prepared_digest` + 哈希绑定 | LSP 的 edit-as-data；Sourcegraph preview → apply → publish；Terraform saved plan |
| `index` 产出快照工件，查询只读 | SCIP `.scip`、Zoekt shard、CodeQL 数据库 |
| `gc`/`retention prune` 默认 `dry_run` | K8s server dry-run 先行 |
| candidate ≠ resolved、static ≠ runtime、unknown 显式 | Kythe "incomplete over incorrect" |

### 作为"工具"仍然缺的

| # | 缺口 | 同类先例 | 建议 |
|---|---|---|---|
| T1 | 只读检查命令没有 CI 退出契约：`review-diff` 有变更仍退出 0；`map check` 的 `absent` 也退出 0；`status` 无 `--fail-on-stale` | `git diff --exit-code`、prettier `--check`、semgrep 0/1/2、terraform `-detailed-exitcode` | 增加 `review-diff --exit-code`（0 相同 / 1 有变化 / 2 错误）、`status --fail-on-stale`、`map check` 对 `absent`/`invalid` 非零；把退出码写进 `--help` 和 operator guide |
| T2 | `index` 不检查 state 是否在 workspace 内（只有 `init` 检查） | filesystem/Repomix/gopls 都在启动时绑定根 | `index` 复用 `state_inside_workspace`；或显式记录为允许 |
| T3 | `scenario` 是唯一任意命令执行入口，且 HTTP 可达 | 同类代码情报工具都不执行仓库命令；Sourcegraph 的用户步骤只在 CLI | 保持不进 MCP；CLI 要求 grant 落账；HTTP 默认关闭或需显式 `--enable-scenario` |
| T4 | 单 token 全权；只读无范围 | Sourcegraph MCP 的 `mcp` scope + `MCP#ACCESS`；GitHub read-only 只过滤、token 才是权限 | 只读凭证/`--read-only`；这与 agent 侧的 A1 是同一个改动 |
| T5 | 若未来加 tool profile，只读优先级未定义 | GitHub `--read-only` 优先于 `--tools`；filesystem 从注册表摘除 | 规则写成"read-only 覆盖显式工具选择" |
| T6 | 帮助未按任务分组 | cargo 生命周期分组、gh 资源分组、git porcelain/plumbing | clap `help_heading` 四组 |
| T7 | openapi 合同与现役路由不一致 | API 合同 diff 是常规实践 | 路由/覆盖表一致性测试 |

### 落地顺序（工具优先）

1. **T1 退出码契约**：这是"工具"与"agent 配件"的分界线，CI 直接受益，改动只在 CLI 参数与 `main()` 的判定。
2. **T2 根绑定**：一处检查，几分钟。
3. **T3 scenario 门禁**：把 grant 落账，HTTP 默认关闭。
4. **T4 只读凭证**：与 A1/A2 合并做。
5. **T6 帮助分组**、**T7 合同守卫**：展示与测试层。
6. **T5 profile 规则**：等真的加 profile 时再写。

### 明确不照搬

- 不在 MCP 里加编辑/应用工具；编辑属于客户端或独立步骤。
- 不做 rustfmt/black 式"默认就地改写"；ARCHMELD 的默认必须是只读。
- 不把 `read_only` 做成可按项目切换的运行时设置（Serena 的反例）。
- 不把 `--read-only` 当安全边界；真正的边界是凭证与进程隔离。
- 不引入 `gofmt -l` 式"靠 stdout 判断"的接口。

## 五、来源与核验

| 来源 | 用途 | 状态 |
|---|---|---|
| LSP 3.17 spec（rename / applyEdit / changeAnnotation） | 编辑是数据、客户端应用 | 引用 |
| gopls `internal/mcp/mcp.go` | 全只读 MCP、rename 返回 edits | 直读 |
| GitHub MCP README | `--read-only` 优先级、默认 toolsets | 直读 |
| Sourcegraph MCP docs | `mcp` scope、`MCP#ACCESS`、仓库权限 | 直读 |
| filesystem MCP README | 注册过滤、允许目录、`--read-only-dir`、硬链接 caveat | 直读 |
| clangd / clang-tidy / rust-analyzer / SCIP / Sourcegraph batch changes / Glean / Kythe / CodeQL / Semgrep / Zoekt / OpenGrok / Joern | 计算/落盘分离 | 引用 |
| Serena / Repomix / Git MCP / Postgres MCP Pro | 读写边界与反例 | 引用 |
| prettier / black / rustfmt / gofmt / eslint / ruff / cargo fix / git / terraform / gh / clig.dev | CLI 默认与退出码 | 引用 |

未验证：Serena 的工具计数与 `activate_project` 行为细节来自源码而非文档；CodeGraph 42/27 与 core profile 计数为 README 快照；`terraform fmt -check` 的退出码 3、`gofmt` 的退出码、clippy 的 `--allow-dirty` 透传均只见于源码或未文档化；Repomix `generate_skill` 的写路径未实际执行验证。

## 六、结论

ARCHMELD 的形态更接近 gopls/SCIP，而不是 agent：分析只读、索引是快照工件、写盘是独立步骤、候选边不升级为已解析。这套结构在同类工具里是站得住的。作为一个**工具**，最该补的不是更多权限机制，而是 **CLI 的 CI 契约**：检查命令要能用退出码表达"有变化/过期/未知"，根要在启动时绑定，`scenario` 要有真正的门禁。token 分层仍然要做（A1/A2），但它服务于"工具被别的程序调用"这个场景，优先级排在 CI 语义之后。

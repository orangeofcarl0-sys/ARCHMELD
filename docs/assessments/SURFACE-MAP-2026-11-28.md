# 暴露面结构分析 — 2026-11-28

目的：把 ARCHMELD 当前**实际存在**的工具面按"谁可以自动调用、谁必须人类决定"分层，找出认知负担的来源，并给出低成本收敛建议。本文以 HEAD `493ff6c9` 的实现为准，不引用设计稿。社区同类系统的做法见配套调研 `SURFACE-PRACTICES-2026-11-28.md`。

## 结论

系统已经形成**三段式暴露**，但只写在实现里，没有成文规则：

| 层 | 入口 | 规模 | 能做什么 | 不能做什么 |
|---|---|---|---|---|
| A. Agent 默认面 | `archmeld-mcp`（stdio） | 8 个工具 | 只读查询、brief、review、caps | 写入、批准、执行、导入 |
| B. 本地数据面 | `archmeld`（CLI） | 22 个顶层命令 / 25 个叶子 | 索引、导入证据、报告、备份、场景执行 | **没有 approve / apply / gc / prune** |
| C. 决策面 | `archmeld-serve`（HTTP） | 62 条路由 / 65 个操作 | 提案、审批、apply/verify/accept、gc、retention、scenario | 无 restore / rotate / ledger-migrate |

发布包只含 4 个二进制：`archmeld`、`archmeld-index`、`archmeld-serve`、`archmeld-mcp`（`tooling/package_release.py`）。上游 `codegraph-server`、`codegraph-harness` 仍在 workspace 里可构建，但**不随包发布**，不属于 ARCHMELD 的暴露面。

**唯一被强制执行的"人类确认"边界是 HTTP bearer token**：MCP 在协议层就不提供写/批准工具；CLI 没有批准命令；只有持有 token 的 HTTP 客户端能 approve 和 apply。系统记录"谁声称批准"，不验证"谁"。

## A. Agent 默认面（MCP，8 个只读工具）

`IMPLEMENTED_TOOLS`：`archmeld_status`、`archmeld_brief`、`archmeld_review`、`archmeld_query`、`archmeld_context`、`archmeld_source`、`archmeld_inspect`、`archmeld_capabilities`。

- 所有工具 `readOnlyHint=true`，`write_access=false`，返回内容标记为 `untrusted`，不执行仓库内容。
- 契约 `mcp-tools.json` 声明 17 个工具：7 个只读已实现 + 10 个 `requires_grant_tools`（analyze/architecture/plan/change/change_action/run/verify/import_trace/report/cancel）。调用未暴露的工具返回 `permission_denied`，理由写明"需要外部 grant；只读 MCP 不能自我批准"。
- `approval_exposed=false`；`surface=mcp_stdio_read_only`。
- 可选 `--audit <jsonl>` 把每次调用追加到独立审计文件，协议输出与审计分离；`MAX_LINE` 限制单行请求。
- 结论：**agent 通过 MCP 拿不到任何写路径**，认知负担最低；它唯一需要理解的是 `archmeld_capabilities` 的"声明但不可调用"清单。

## B. 本地数据面（CLI 22 个顶层命令）

分类：R=只读；W=写账本/工作区；X=执行外部进程；S=处理密钥。

| 命令 | 类 | 说明 |
|---|---|---|
| `status` | R | 项目/快照/新鲜度 |
| `review-diff` | R | 静态工作区对比，不执行构建/测试 |
| `review-report list` | R | 报告列表 |
| `review-report delete` | W | 删除报告记录 |
| `report` | W(out) | 只写 `--out` 指定目录的报告包 |
| `verify-report` | R | 逐文件校验报告包 |
| `numeric-check` | W(blob) | 不创建 verification、不改变 ChangeSet，但把被评估 artifact 的精确字节写入账本 CAS |
| `brief` | R | 默认只输出；`--write/--out` 才写 session card，且拒绝覆盖非卡片文件 |
| `map check/status/maintain` | R | 三个子命令都不写 map 文件 |
| `mcp install` | W(cfg) | 默认只打印配置；`--check` 只做真实握手；`--write` 才落盘安装 |
| `index` | W | 新快照 + 注册项目根 |
| `refresh` | W | 新快照 + 精确 diff |
| `trace-import` | W | 导入运行时 trace |
| `evidence import-human` | W | 导入人工声明关系（basis=human） |
| `watch` | W | 轮询 drift 并持久化报告 |
| `scenario` | X/W | 在授权 workspace/sandbox 内执行 argv，记录 run 与 grant 字符串 |
| `init` | W | 索引 + 注册根 + 渲染 MCP 配置 + 写规则块；`--dry-run` 可先看 |
| `ledger-migrate` | W | 复制到空目录，拒绝合并 |
| `backup` / `restore-backup` / `rotate-backup` / `retain-backup` | S/W | passphrase 只从环境变量读，绝不进 argv |
| `verify-backup` | S/R | 校验加密备份 |

要点：

- CLI 里**没有** `apply`、`approve`、`gc`、`retention prune`——决策动作不在数据面。
- `scenario` 是 CLI 上唯一的任意进程执行面。`ExecutionGrant::grant(id, reason)` 只是把 `granted` 置真，**grant 是自述字符串，不是授权记录**；真实边界是 `--workspace` + cwd 必须落在其内 + `--timeout-ms` + sandbox 模式。
- `init` 拒绝把状态目录放进 workspace（`onboard::state_inside_workspace`）；`backup` 拒绝 argv 传密钥；`restore-backup` 拒绝非空目标。`index` 自身没有同样的状态目录检查，只由 `init` 把守，这是两处入口的小不一致。

## C. 决策面（HTTP 62 路由 / 65 操作）

`archmeld-serve`：只绑定 loopback（Host 必须回环），拒绝任何带 `Origin` 的浏览器请求，`/v1/health` 免 token，其余要求 `Authorization: Bearer`。token 默认每进程生成、启动时打印一次；`--no-auth` 可关闭（仅限本机信任场景）。workspace 必须在启动时用 `--allow-workspace` 预授权，请求只用 handle 引用，不能传任意路径。

按意图分组：

- 读取/查询（约 29）：status、query、entity、source、runtime、jobs、events、verifications、lease、drift、retention、capabilities 等。
- 提案/导入（约 11）：claims、investigations、architectures、codeboarding、contracts、plans、changesets 创建、drift 记录、backups、reports、instigator 配置。
- 审批/决策（5）：`claims/{id}/review`、`architectures/{id}/review`、`plans/{id}/approve`、`changesets/{id}/approve`、`changesets/{id}/reject`。
- 变更执行（5）：`changesets/{id}/prepare|apply|recover|verify|accept`。
- 生命周期（3）：projects `open|close|promote`，带 `expected_revision` 乐观并发。
- 运维（6）：`gc`、`retention` 配置、`retention/prune`、`retention/runs`、`backups`、`reports`。
- 执行（2）：`scenarios`、`scenarios/{run_id}/cancel`。

安全默认：`gc` 与 `retention/prune` 的 `dry_run` 都默认 `true`；`reports` 的 `output_name` 限制为安全字符并拒绝 `..`；所有标识符只作引用，不构成授权。

### apply 的人类确认到底确认了什么

`apply_changeset` 要求同时具备：`prepared_digest`、`approval_id`、`actor`、`workspace_handle`、`idempotency_key`；`require_prepared_approval` 再校验该 approval 的 `decision=="approve"`、prepared digest 匹配、文件/契约哈希匹配。任何一项缺失或对不上就拒绝。

但这套机制里：

- `actor` 是字符串，没有身份校验；
- 批准记录与执行请求可以由**同一个 token** 完成；
- 没有"只读 token"或按操作划分的 scope。

所以"需要人类确认"目前是**组织约束**（不要把 token 给 agent），不是系统强制。MCP 侧之所以安全，是因为它根本没有这些工具，而不是因为它识别了人类。

## 认知负担来源（按影响排序）

1. **F1 三段式没有成文规则，`--help` 也没有分组。** 22 个顶层命令平铺，读命令、写账本命令、密钥命令混在一起；新操作者要读实现才知道 `brief` 默认不写、`map maintain` 不写、`scenario` 会执行进程。
2. **F2 两个 `capabilities` 同名不同义。** HTTP `GET /v1/capabilities` 返回的是模型/适配器能力（`provider_capabilities`），MCP `archmeld_capabilities` 返回的是工具面与 grant 需求。同名导致"能力报告"被误读。
3. **F3 合同与实现是两套名字。** `openapi.json` 明确写着"设计契约，不是运行中的服务"，`operation-coverage.json` 状态是 `specification_mapping_not_implemented`；它只有 43 个操作，与现役 65 个操作中 24 个同名同法，且使用 `/v1/changes`、`/v1/context`，而实现是 `/v1/changesets`、无 `/v1/context`（context 走 MCP 工具）。没有"已实现操作"附录，也没有路由守卫测试。
4. **F4 `scenario` 的 grant 是自述。** 文档若写成"需要 grant"会让人以为存在授权校验；实际校验的是 token、workspace allowlist 和 sandbox。
5. **F5 token 全权。** 一个 token 同时能读、能批准、能 apply、能 gc；`--no-auth` 存在但没有显眼的危险标注。
6. **F6 继承的上游工具文档并存。** `docs/tool-calling-guide.md` 描述的是 CodeGraph 的约 26 个 MCP 工具，与 ARCHMELD 的 8 个工具是两套词汇；README 虽标注 inherited，但 agent 检索时容易混用。
7. **F7 CLI/HTTP 能力不对称且未成文。** CLI 无 approve/apply/gc/prune；HTTP 无 restore/rotate/ledger-migrate。这是有意的职责划分，但目前只能从命令/路由表反推。

## 建议（按成本从低到高）

- **R1（文档 + help，今天可做）**：在 `OPERATOR_GUIDE` 开头放上面的三段式表；`archmeld --help` 用 clap `help_heading` 分四组（只读 / 写账本 / 备份与密钥 / 管理），并在每个会写的命令 doc 注释首行标 `Writes:`。不动行为。
- **R2（守卫测试，低成本）**：给 `router()` 加测试：每个现役 `(method, path)` 必须出现在 `operation-coverage.json` 的 `unlisted` 显式清单或覆盖表中；`openapi.json` 增加 `x-archmeld-implemented` 或单独 `implemented-operations.json`。这样"合同 43 / 实现 65"的差距从隐性变成可审计。
- **R3（token 分层，中成本）**：`archmeld-serve` 增加 `--read-only`（或第二个只读 token），把 C 层拆成"读 token / 决策 token"。若暂不做，至少把"bearer token = 全部决策权"写进 guide 与 `--help`。
- **R4（scenario grant，中成本）**：把 grant 落成账本记录并在运行时校验（存在、未过期、覆盖该 workspace）；在此之前，文档统一表述为"grant 是意图记录，不是授权"。
- **R5（命名，低成本）**：文档并列说明两个 capabilities 的区别；不改路由（改公开路径属于破坏性变更）。
- **R6（明确不做）**：不给 MCP 加写/批准工具；不新增 CLI 命令来"补齐"HTTP；不合并继承的 CodeGraph 工具面。当前"agent 只读、决策走 HTTP"的结构是正确的，问题只是没写清楚。

## 验证方式

- CLI：`crates/archmeld-api/src/spec.rs` 的 `command_tree_is_stable_across_module_splits` 固定 22 顶层 / 7 嵌套叶子。
- MCP：`IMPLEMENTED_TOOLS`、`docs/archmeld/contracts/mcp-tools.json` 的 `implementation`、`crates/archmeld-api/tests/security_mcp.rs`。
- HTTP：`crates/archmeld-api/src/lib.rs::router` 的 62 条路由；`auth` 中间件；`tooling/package_release.py` 的 4 个二进制清单。
- apply 门禁：`crates/archmeld-core/src/change/apply.rs::require_prepared_approval`。
- 默认安全值：`ops/drift.rs::gc`、`evidence/retention.rs::PruneRequest`（`dry_run` 默认 `true`）。

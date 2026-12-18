# 已实现但未暴露的能力 — 2026-11-29

问题：ARCHMELD 里有哪些能力已经在 core / CLI / HTTP 里实现并有测试，但没有出现在 agent 能用的 MCP 面上？

口径：本文的"暴露"指 **agent 可通过 MCP 调用**；"CLI 暴露"指操作者可直接运行；HTTP 单列，因为它需要 token + 本地客户端，MCP-only agent 通常拿不到。结论以 HEAD `547d225e` 的实现为准。

## 结论

**有一批，而且不止一两个。**

- 高价值只读能力共有 **7 项**已经实现并有测试，但 MCP 拿不到：快照内文件窗口、运行时时间线/摘要、架构规则检查/架构 diff、changeset diff、investigation 读取、map check/status、持久化 review report 读取。
- 另有 **9 项只读能力**只在 HTTP 提供（drift/retention/lease/interrupted/events/verifications 列表/changesets 列表/scenario get/provider capabilities），建议保留在 HTTP，或折进 `status`，不新增工具。
- **写/决策/执行/密钥面**的实现大多齐全，但没有进 MCP；这是正确的，`status.actions.not_exposed_over_mcp` 也明确列出了。
- 唯一"声明了但哪里都没有"的是 `archmeld_analyze`（`startAnalysis`）：core 没有实现，CLI/HTTP 也没有入口；`capabilities` 却把它标成 `requires_grant` 并声称"via HTTP API or local CLI"，这是**过度声明**。
- 还有 3 处"半暴露"：`context.non_goals`/`changeset_id` 在 core 可用但 schema 不广告；`status` 的 project/workspace 选择在 core 可用但 MCP 不接；`brief` 的 workspace 覆盖只有 CLI 有。

## 一、总表

图例：✅ 暴露；◐ 部分/不可广告；— 未暴露；N/A 不存在。

### 只读能力

| 能力 | Core | CLI | HTTP | MCP | 判断 |
|---|---|---|---|---|---|
| status | ✅ | ✅ | ✅ | ✅ | 已覆盖 |
| brief（project/change/map） | ✅ | ✅ | — | ✅ | 已覆盖 |
| review 工作区 diff | ✅ | ✅ | ✅ | ✅ | 已覆盖 |
| review 快照↔快照 | ✅ | ✅（`--candidate-snapshot`） | — | — | **值得暴露** |
| review 持久化报告读取 | ✅ | ✅（`--report`） | — | — | **值得暴露** |
| review report 列表 | ✅ | ✅ | — | — | 低价值 |
| query | ✅ | — | ✅ | ✅ | 已覆盖 |
| context | ✅ | — | — | ✅ | 仅 MCP |
| context `non_goals`/`changeset_id` | ✅ | — | — | ◐ 不广告 | **补 schema** |
| source（entity anchor） | ✅ | — | ✅ | ✅ | 已覆盖 |
| source 文件窗口（path+line） | ✅ | — | ✅ | — | **最值得暴露** |
| inspect 记录（10 kinds） | ✅ | — | 各自 GET | ✅ | 已覆盖 |
| inspect investigation | ✅ | — | ✅ | — | **值得暴露** |
| inspect runtime_run | ✅ | — | ✅ | N/A（声明未实现） | **值得暴露** |
| inspect report | 仅 export/verify | ✅ verify-report | 仅 export | N/A（声明未实现） | 无读取模型 |
| architecture check | ✅ | — | ✅ | — | **值得暴露** |
| architecture diff | ✅ | — | ✅ | — | **值得暴露** |
| changeset diff | ✅ | — | ✅ | — | **值得暴露** |
| changesets 列表 | ✅ | — | ✅ | — | 低价值 |
| verifications 列表 | ✅ | — | ✅ | — | 低价值 |
| drift 列表 | ✅ | — | ✅ | — | 折进 status |
| retention 状态/runs | ✅ | — | ✅ | — | 折进 status |
| lease / interrupted | ✅ | — | ✅ | — | 折进 status |
| jobs get | ✅ | — | ✅ | ✅（inspect job） | 已覆盖 |
| jobs events | ✅ | — | ✅ | — | 低价值 |
| scenario get | ✅ | — | ✅ | — | 低价值 |
| provider capabilities | ✅ | — | ✅ | —（MCP 是工具面） | 命名区分即可 |
| map check/status/maintain | ✅ | ✅ | — | ◐（brief recipe=map / inspect map_entry） | **值得暴露** |
| numeric-check | ✅ | ✅ | — | — | 写 CAS，保持隐藏 |
| verify-report | ✅ | ✅ | — | — | 路径输入，保持隐藏 |
| verify-backup | ✅ | ✅ | — | — | 密钥输入，保持隐藏 |
| project roots / sessions | ✅ | — | — | — | 仅测试可达，建议进 status |

### 写/决策/执行/密钥能力（已实现，未进 MCP）

| 能力 | 实现位置 | 未暴露是否正确 |
|---|---|---|
| index / refresh | CLI（写快照） | 正确 |
| trace-import | CLI（写运行时证据） | 正确 |
| evidence import-human | CLI（写 human 关系） | 正确 |
| watch / record drift | CLI / HTTP（写 drift） | 正确 |
| scenario 执行 | CLI / HTTP（执行任意命令） | 正确 |
| init / mcp install | CLI（写配置/规则块） | 正确 |
| backup / restore / rotate / retain | CLI（密钥） | 正确 |
| ledger-migrate | CLI（整库复制） | 正确 |
| review-report delete | CLI（删记录） | 正确 |
| report export | CLI / HTTP（写 bundle） | 正确 |
| project open/close/promote | HTTP（生命周期） | 正确 |
| claims / architectures / plans / contracts 提案与 review | HTTP | 正确 |
| changeset create/prepare/approve/reject/apply/recover/verify/accept | HTTP | 正确 |
| gc / retention config/prune | HTTP（破坏性） | 正确 |
| instigator configure/nudge/deliver | HTTP | 正确 |
| jobs/scenario cancel | HTTP | 正确 |

## 二、值得暴露的只读能力（按价值排序）

### E1（最高）快照内文件窗口

- 实现：`archmeld_core::source_api::read_source_file`（`source_api.rs:119`）；HTTP `POST /v1/source/file`（`routes/query.rs:43-49`）；测试 `crates/archmeld-core/tests/source_file_api.rs`。
- 现状：MCP 的 `archmeld_source` 只接受 `entity_id`，无法读取没有 entity 的文件（README、配置、清单）。
- 建议：扩展 `archmeld_source`，`entity_id` 与 `path` 二选一；`path` 必须是快照相对路径，支持 `line`/`context_lines`，返回 `blob_digest`、`truncated`、`max_bytes`；绝不读磁盘。
- 验收：能读 `README.md`/`Cargo.toml`；绝对路径、`..`、越界路径被拒绝；同一文件在快照删除后返回 not_found。

### E2 运行时时间线/摘要

- 实现：`timeline`/`summary`（core trace/runtime）；HTTP `GET /v1/runtime/{run_id}` 与 `/summary`（`routes/runtime.rs:14/35`），`limit` 默认 1000；测试 `runtime_timeline.rs`。
- 现状：契约的 inspect enum 已声明 `runtime_run`，但 `IMPLEMENTED_INSPECT_KINDS` 排除了它（`mcp.rs:36-51`），调用返回 unsupported。
- 建议：把 `runtime_run` 接进 inspect，带 `limit`/cursor 与字节预算；摘要与时间线分开返回。
- 验收：运行时 run 可读；无 run 返回 not_found；超过 limit 时返回 `truncated`/`next_cursor`。

### E3 架构检查与架构 diff

- 实现：`check_architecture_rules`、`diff_architecture`（core blueprint）；HTTP `POST /v1/architectures/{id}/check` 与 `/diff`（`routes/architecture.rs:54-85`，均用只读 `lock`）；测试 `interpretation_http.rs`。
- 现状：MCP 只能 `inspect architecture` 读取对象，不能跑规则或对比目标。
- 建议：新增一个只读 `archmeld_check` 工具（`kind: architecture|map`），或把它折进 `archmeld_brief` 的 architecture recipe；返回 rule 结果、findings、覆盖与限制。
- 验收：能对已存 architecture 跑规则；无规则/无 architecture 明确报错；结果有 `limitations`。

### E4 changeset diff 与快照↔快照 review

- 实现：`changeset_diff`（core change），HTTP `GET /v1/changesets/{id}/diff`，默认 `max_bytes=65536`（`routes/changesets.rs:144-161`）；`diff_snapshots` 已由 CLI `review-diff --candidate-snapshot` 使用。
- 现状：MCP 的 `review` 只能拿工作区对快照；不能看 changeset 的实际改动，也不能比较两个冻结快照。
- 建议：扩展 `archmeld_review`，增加互斥的 `candidate_snapshot_id`、`changeset_id`、`report_id`；沿用 `detail`/`max_files`/`cursor`，并为 diff 增加 `max_bytes`。
- 验收：三种来源返回同构的 diff 信封；`report_id` 能读回持久化报告；预算生效。

### E5 investigation 读取

- 实现：`get_investigation`（`interpret/investigations.rs:99`）；HTTP `GET /v1/investigations/{id}`（`routes/interpret.rs:95-107`）。
- 现状：inspect 的 10 个 kind 里没有 `investigation`，契约 enum 也没有。
- 建议：加 `inspect kind=investigation`；同时检查是否要把 `scenario` 也加进去（低优先）。
- 验收：能按 id 读取 investigation；不存在返回 not_found。

### E6 map check/status

- 实现：`check_map`/`maintain`/`summarize`（core cognition_map）；CLI `map check/status/maintain`（`commands/brief.rs:133`）；MCP 只有 `brief recipe=map` 的摘要和 `inspect map_entry` 的单条。
- 现状：agent 看不到 orphan/ambiguous/stale 的全量检查结果。
- 建议：`archmeld_check kind=map`，或把 map check 的 findings 折进 `brief recipe=map` 的 `gaps`；不要新增第二个 map 工具。
- 验收：缺 map、坏 map、过期条目分别有明确 state；结果有预算。

### E7 持久化 review report 读取

- 实现：CLI `review-diff --persist/--freeze` 写报告；`review-report list`；`review-diff --report <id>` 读回（`commands/review.rs`）。
- 现状：HTTP 的 workspace-diff 不持久化；MCP 没有报告 id 概念。
- 建议：随 E4 的 `report_id` 一起做；列表可以先不做（agent 可由操作者给 id）。
- 验收：`review(report_id)` 返回持久化报告；未知 id 报错。

### E8 仅测试可达的生命周期读取

- 实现：`list_roots`、`list_sessions`（`ops/manager.rs`），目前只在 `tests/lifecycle.rs` 与 `offline_report.rs` 使用。
- 现状：`status`/`inspect project` 不返回 roots/sessions；操作者无法确认活动根与会话状态。
- 建议：折进 `status` 的项目条目（`roots`、`sessions` 摘要），不新增 MCP 工具。
- 验收：`status` 显示 active root 与会话数；`inspect project` 可含 roots。

## 三、半暴露与过度声明

| 项 | 现状 | 建议 |
|---|---|---|
| `context.non_goals` | core 支持（`context.rs:37`），schema 不广告，`additionalProperties:false` 使合规客户端无法发送 | 在 `archmeld_context` schema 增加 `non_goals: string[]` |
| `context.changeset_id` | core 支持（`context.rs:40`、`543-563`），schema 不广告 | 增加 `changeset_id`，并说明它只读 changeset |
| `status` 的 project/workspace 选择 | core `status_report` 接受 filter/workspace（`status.rs:14-17`），MCP `archmeld_status` 只接受 detail/max_files/cursor | 增加可选 `project_id`；workspace 由注册根决定，不开放任意路径 |
| `brief` 的 workspace 覆盖 | CLI `--workspace` 支持；MCP 只用注册根 | 保持；MCP 不应接受任意路径 |
| `archmeld_analyze` | 契约声明 `startAnalysis`；core/CLI/HTTP 都没有实现；`capabilities` 标为 `requires_grant` 并说"via HTTP API or local CLI" | 改为 `not_implemented`，并说明没有 adapter 执行面 |
| `inspect runtime_run` | 契约声明，`IMPLEMENTED_INSPECT_KINDS` 排除，HTTP 已实现 | 接进 inspect（E2） |
| `inspect report` | 契约声明；只有 export/verify，没有读取模型 | 保持 not_implemented，直到有报告注册表 |
| 10 个 grant 工具 | 9 个的底层操作已在 HTTP/CLI 实现，只是不进 MCP；1 个（analyze）完全没有 | capabilities 区分"implemented elsewhere"与"not implemented anywhere" |

## 四、建议的落地顺序

1. **E1 文件窗口**：最高价值、最低风险，复用 `read_source_file`，只读 CAS。
2. **E2 运行时 run**：契约已声明，只是没接线；带 limit/cursor。
3. **E4 review 扩展**：一个工具覆盖 snapshot diff、changeset diff、report 读取，避免新增工具。
4. **E3 架构检查**：新增 `archmeld_check`（第 9 个工具），同时覆盖 map check。
5. **E5 investigation**：inspect 加一个 kind，成本极低。
6. **E6/E7**：map check 折进 check；report 读取随 E4。
7. **E8 根/会话**：折进 status。
8. **E9 capabilities 真值**：修正 analyze，新增"implemented elsewhere"状态。
9. **E10 surface 覆盖测试**：每个公开只读操作要么在 MCP/CLI 暴露，要么在显式 `internal`/`http_only` 清单里；每个 grant 工具的 `x-operations` 必须存在可达实现。这样"实现了但忘了接"不会再发生。

预算要求：所有新增暴露都必须带 `max_bytes`/`max_items`/`cursor`，沿用本评审前一篇的交付预算规则，不要重蹈 inspect(snapshot) 返回 558KB 的覆辙。

## 五、结论

- **不是"没有东西可暴露"**：至少有 7 项高价值只读能力已经在 core/HTTP/CLI 实现并有测试，MCP 完全拿不到；其中文件窗口、运行时 run、架构检查、changeset diff 是 agent 实际会用到的。
- **也不是"应该全部暴露"**：9 项运维型只读能力留在 HTTP 或折进 `status` 更合适；写/决策/执行/密钥面保持隐藏是正确的。
- **真正需要修的是契约真值**：`archmeld_analyze` 被评为 `requires_grant` 但没有任何实现；`runtime_run`/`report` 声明了却没接；`context` 的两个只读参数没广告。这些会让 agent 和审计者高估或低估能力。
- 现有 8 个工具不需要推翻；按 E1–E4 扩展后最多 9 个，仍在 8–12 的合理带内。

## 六、核验位置

- MCP：`crates/archmeld-api/src/mcp.rs`（`IMPLEMENTED_TOOLS`、`IMPLEMENTED_INSPECT_KINDS`、`read_tool`、`capabilities`）、`docs/archmeld/contracts/mcp-tools.json`。
- HTTP：`crates/archmeld-api/src/lib.rs` 路由表；`routes/runtime.rs`、`routes/architecture.rs`、`routes/changesets.rs`、`routes/interpret.rs`、`routes/query.rs`、`routes/ops.rs`、`routes/status_review.rs`。
- CLI：`crates/archmeld-api/src/spec.rs` 的命令树；`commands/review.rs`、`commands/brief.rs`。
- 测试：`crates/archmeld-core/tests/source_file_api.rs`、`runtime_timeline.rs`、`changeset_stage.rs`、`drift_policy.rs`；`crates/archmeld-api/tests/interpretation_http.rs`、`http_contract.rs`。
- 未启动 MCP 进程做端到端复现；"未暴露"由 `IMPLEMENTED_TOOLS`/`IMPLEMENTED_INSPECT_KINDS` 与路由/命令表静态比对得出。

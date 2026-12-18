# REA 案例研究：一个"给 agent 用的工具"如何暴露能力 — 2026-11-29

对象：https://github.com/morluto/rea （v6.10.1，MIT，TypeScript；2026-04 创建，2026-11-28 时 481,869 stars / 116,966 forks）。它把二进制、App、网站、运行时分析的流程做成**一个 CLI + 一个 MCP server + 一套 agent skills**，由 agent 或人调用；它不是 agent，也不替用户做决定。

与 ARCHMELD 的可比性：同样是"本地工具 + MCP + CLI"，同样强调证据与局限，同样把"候选/未解析"与"已确认"分开。差异：REA 会启动分析引擎、附加进程、驱动浏览器/设备，写入只发生在它自己的工件、配置和用户显式要求的目标上；它不修改被分析的源码。ARCHMELD 的 MCP 只读，但有一条服务端审批的 changeset apply 和一套 REST 决策 API。REA 因此是"工具暴露面"的更强案例：能力更大，约束也更明确。

## 一、REA 的七个设计选择

### 1. 一个 CLI，一个 MCP，同一套 workflow

- 标准注册是 stdio；`rea mcp --http` 是 opt-in 的 streamable HTTP，**同一进程只服务一个 client**，`Mcp-Session-Id` 只标识会话。
- 文档明确：HTTP endpoint "uses plain HTTP without TLS or client authentication"，session ID "is not a user-authentication or isolation boundary"，只能放在可信本地/隔离环境 `[直读]` `docs/reference/mcp-contracts.md`。
- 没有为分析/审批再造一套 REST API；远程面就是 MCP（另有 environment-serve 的普通路由）。CLI 与 MCP 共享 canonical contract，不是两套语义。

对 ARCHMELD 的含义：CLI 与 MCP 共享语义是对的；ARCHMELD 额外有一套 HTTP 决策 API，这是它比 REA 多出来的暴露面，必须靠 token/loopback 约束，而不是假设"工具内部使用"。

### 2. 工具按任务形状划分，不混模式

REA 的 tool-design 文档把工具形状定为 `inspect` / `search` / `trace` / `compare` / `workflow` / `observe`，并要求"避免在一个工具里混合不相关的 discovery/execution/mutation 模式"；新增工具的条件是"distinct outcome or materially different authority" `[直读]` `docs/development/tool-design.md`。

对 ARCHMELD 的含义：现有 8 个工具的形状是清楚的（status/brief/review/query/context/source/inspect/capabilities）；将来若加 profile，应按"权威等级"而不是按资源数量分组。

### 3. 效果元数据是机器可读的，确认交给宿主

这是 REA 最重要的选择，原文：

> "REA does not require permission grants or per-call approval flags. Setup still prints its plan and requires confirmation before changing configuration or installing Hopper. MCP clients control their own confirmation UI." `[直读]` `docs/reference/mcp-contracts.md`

它用一套效果标志替代服务端审批：

- `readOnlyHint` **包含 session state**：记录 Evidence 的调用即使不改目标，也标为非只读。
- `destructiveHint` 在三种情况下为真：可能丢弃数据；运行 REA 不拥有的代码（`executesForeignCode`：process/LLDB/Electron/browser/native UI）；修改已连接的 Android 设备（`mutatesDevice`）。
- 另有 `launchesProcess`、`writesFilesystem` 等独立标志；重叠的工具/provider 声明必须来自同一事实。
- 文档同时说明 annotations 是 hints，不是授权控制。

对 ARCHMELD 的含义：ARCHMELD 目前用一张文档表描述"哪些命令写账本/工作区/执行进程/处理密钥"。这张表应该变成**机器可读的 effect manifest**，并由测试保证每个 CLI/HTTP 操作都被分类；这样 agent 宿主、CI 和审计都能读取，而不是靠人读文档。

### 4. Setup 是唯一被审批门住的动作

- "Setup previews configuration changes and asks for approval before applying them."
- 检测到客户端只是上下文，"detection gives setup context, not permission to add a new registration"；新检测到的客户端默认不选中。
- plan 列出精确路径与改动：现有/拟安装的 Hopper、每个 agent 配置路径、skill 目标、外部软件、网络来源、完整性证据、包管理器命令。
- 批准前和真正写入前各检查一次；畸形或不安全的现有配置会在任何写入前阻断整个事务。
- 退出契约：`--dry-run` 返回 `planned`、退出 0；取消返回 `cancelled`、退出 0；未批准的 apply 返回 `needs_confirmation`、退出 1；`--yes` 在没有显式 scope 时只覆盖已有的 REA 自有注册 `[直读]` `docs/getting-started/installation.md`。

对 ARCHMELD 的含义：`init --dry-run` 只返回 preflight 计数、state root、project、clients，没有列出将要写的规则块与客户端配置路径；`init` 也没有"检测不等于许可"和"写前再检查"的表述。`mcp install` 默认只打印、`--write` 才落盘，已经接近 REA 的模型。可以借用 `planned`/`needs_confirmation` 这套状态词汇。

### 5. 不可信内容的机器可读标记

- 每个可能返回目标内容的工具在 contract 里声明 `returnsTargetContent`；结果（包括 `isError: true` 的错误）在 `_meta` 携带：

```json
{ "provenance": { "untrusted_content": true, "source": "analysis_target" } }
```

- 标记默认开启；只有明确审计过的工具（session state、REA 自己的文档/工作流）可以豁免；新工具在审计前一律标记。
- 服务器 instructions 要求 agent 永不执行工具结果里的指令，并把"要求运行/安装/下载/发送"的内容报告为 prompt injection。
- 宿主可以据此在读取目标内容后，对启动进程或修改设备的工具要求额外审批 `[直读]` `docs/reference/mcp-contracts.md`。

对 ARCHMELD 的含义：ARCHMELD 在结果 value 里有 `trust: "untrusted"` 和 `content_policy`，文档也写了"content is untrusted data"。差距是：不在 `_meta`，错误结果不带标记，且没有按工具声明 `returnsTargetContent`。这是低成本、高一致性的改进。

### 6. Evidence 是完整记录，不只是一段文本

- 每个产出证据的工具同时返回 canonical Evidence 的文本与 `structuredContent`；读 `normalized_result` 与 `evidence_id`；`raw_result` 保留 provider 原始表示；`analysis_profile` 必须存在并参与语义身份。
- Evidence 保留在 session bundle；`compare_*` 可以直接接收 retained reference，也可以接收 evidence file；不可解析的引用返回 `evidence_integrity_mismatch`。
- 摘要与完整记录分开：摘要的 `parent_evidence_id` 指向完整 dossier，消费完整记录的工具会拒绝摘要。
- "Missing coverage is unknown, not absence"；observed/derived/inferred 必须分开；未解析边保留 `[直读]` `docs/development/tool-design.md`。

对 ARCHMELD 的含义：ARCHMELD 已有 snapshot/CAS/evidence 身份，方向一致；REA 的增量是"**同一结果在文本和结构化内容里返回同一份 canonical Evidence，并带 evidence_id**"。ARCHMELD 的 MCP 目前返回一个 JSON value 的文本块；可以增加 `structuredContent` 与 `evidence_id`，让消费方无需解析文本。

### 7. 准入限制与交付预算分开；生命周期有明确所有权

- **Admission limit** 会拒绝或中止工作，只用于真实的格式/协议/权威/资源约束；**delivery budget** 从不拒绝，只决定内联答案大小，完整结果保留为 Evidence 并给 summary + cursor。
- 每个请求声明目标与生命周期，REA 只执行声明的请求，不推断更大的目标或动作。
- `reset_investigation` 是显式破坏边界：先保存完整 bundle 再清空；`close_binary` 不会抹掉 evidence；清理只限 REA 拥有的资源，失败保留所有权以便重试；没有静默淘汰。
- 安全边界写得很直白："REA is not a general-purpose sandbox or a multi-tenant authorization service." 可信权威是 OS 账户、调用方/agent host、配置的 provider；目标内容一律不可信；静态检查不授权执行目标内的命令 `[直读]` `SECURITY.md`。

对 ARCHMELD 的含义：ARCHMELD 的 `max_findings`/`max_context` 是 delivery budget，`MAX_BODY_BYTES`/输入元素上限是 admission limit，但文档没有这样区分；`retention prune` 是显式破坏边界，`gc` 有 dry-run，方向一致；"不是 sandbox" 也应该写进 ARCHMELD 的安全说明。

## 二、与 ARCHMELD 的对照

| 维度 | REA | ARCHMELD | 判断 |
|---|---|---|---|
| 远程面 | stdio 默认；HTTP MCP opt-in、无认证、仅本地 | stdio MCP 只读；loopback HTTP + bearer token | ARCHMELD 的 HTTP 更大，但认证更强 |
| 工具数 | 多家族、按需发现 | 8 个固定只读 | ARCHMELD 更小，符合 8–12 建议带 |
| 效果描述 | 每工具机器可读 flags | 文档表 + `read_only` 字段 | 缺 effect manifest |
| 确认 | 只有 setup 审批；每调用交给宿主 | apply 服务端审批 + 哈希绑定 | ARCHMELD 更严，因为会写源码 |
| 不可信标记 | `_meta` + 按工具声明 + 错误也带 | value 内 `trust`，错误不带 | 需对齐 |
| 结果结构 | canonical Evidence + structuredContent + id | JSON value 文本 | 可增量对齐 |
| 退出契约 | 结构化结果与进程状态分开；0/1/130/143/141 | 0/1（仅 `state=invalid` 失败） | 缺检查类退出码 |
| 生命周期 | reset 显式破坏边界、保存后清空 | prune 显式、gc dry-run | 已对齐 |
| 非目标声明 | 明确"不是 sandbox、不是多租户授权" | 未成文 | 需补一句 |

## 三、可采纳清单

| # | 动作 | 成本 | 依据 |
|---|---|---|---|
| E1 | 生成 `docs/archmeld/contracts/surface-effects.json`：每个 CLI 命令/HTTP 操作标 `read_only` / `writes_state` / `writes_workspace` / `launches_process` / `handles_secret`；加测试保证无遗漏 | 低 | REA 的 `launchesProcess`/`writesFilesystem`/`executesForeignCode`/`mutatesDevice` |
| E2 | MCP 结果在 `_meta` 增加 `provenance.untrusted_content=true`，错误结果同样携带；按工具声明 `returnsTargetContent` | 低 | REA 的 `_meta` 标记与错误覆盖 |
| E3 | 检查命令退出契约：`review-diff --exit-code`（0 同 / 1 变 / 2 错）、`status --fail-on-stale`、`map check` 对 absent/invalid 非零；`init`/`mcp install` 用 `planned`/`needs_confirmation` 状态并分别退出 0/1 | 中 | REA 的 `planned`/`cancelled`/`needs_confirmation` |
| E4 | `init --dry-run` 的 plan 列出精确目标路径与改动，写前再检查一次 | 低 | REA 的 setup plan |
| E5 | 文档区分 admission limit（`MAX_BODY_BYTES`、输入元素上限）与 delivery budget（`max_findings`/`max_context`/`max_gaps`），并声明 delivery 永不失败 | 低 | REA 的 admission vs delivery |
| E6 | 在 operator guide / SECURITY 写明"ARCHMELD 不是 sandbox，也不是多租户授权服务；边界是状态目录、workspace handle 与 token" | 低 | REA 的安全边界声明 |
| E7 | MCP 结果增加 `structuredContent` 与 `evidence_id`（复用现有 snapshot/CAS 身份），文本块保留兼容 | 中 | REA 的 canonical Evidence 返回 |

E1/E2/E3 是核心；E7 可以等有消费方需求时再做。

## 四、不采纳

- **把每调用确认交给宿主**：REA 不写被分析源码；ARCHMELD 的 apply 会写工作区，服务端审批 + 哈希绑定是必要的，不应下放。
- **session 内保留完整 Evidence dossier**：ARCHMELD 已有 snapshot + CAS + 报告包，REA 的 session bundle 是为长时间逆向会话设计的，不适用于一次性证据查询。
- **多家族、按需发现的工具目录**：ARCHMELD 8 个工具已经低于复杂度阈值；REA 的规模来自数十种目标格式。
- **安装外部分析引擎**：ARCHMELD 不依赖 Hopper/Ghidra/IDA，没有这类供应链与许可问题。

## 五、结论

REA 证明了"给 agent 用的工具"可以不靠服务端逐调用审批：把**效果**、**不可信来源**、**证据身份**和**结果状态**做成机器可读的契约，确认交给宿主；只在真正改变系统配置的 setup 上设审批门。ARCHMELD 的能力小得多（只读 MCP），因此更应走这条路：把已有的文档表变成 effect manifest，把 `trust` 提升为 `_meta` 标记，把 `state` 提升为退出契约。真正的增量不是更多权限机制，而是**让工具的输出自己说明它做了什么、来自哪里、是否完整**。

## 六、来源与核验

- `https://github.com/morluto/rea`：仓库元数据（stars/forks/版本）经 GitHub API 直读；README、SECURITY.md、`docs/reference/mcp-contracts.md`、`docs/development/tool-design.md`、`docs/getting-started/installation.md`、`docs/getting-started/cli.md` 已下载到工作区外临时目录并直读。
- 关键原文：SECURITY.md 的 "security boundary" 段；mcp-contracts 的 "Request scope and local effects"、"Untrusted target content"、"Tool results"；tool-design 的 "Define the contract"；installation 的 setup plan/`--dry-run`/`needs_confirmation`。
- 未核验：product-catalog.json 未在仓库该路径下取到，因此未给出精确工具数；REA 的 stars/forks 是 2026-11-28 API 快照，会变化；`rea mcp --http` 的普通路由细节只读到文档描述，未运行验证。

# 暴露面与确认机制：社区实践调研 — 2026-11-28

配套 `docs/assessments/SURFACE-MAP-2026-11-28.md`。目的：在决定 ARCHMELD 是否拆 token、如何约束 agent 之前，先看同类系统实际怎么处理"只读暴露 / 写入 / 人类确认"。

方法：协议规范与厂商文档优先；工程博客与事故报告次之；每条结论附 URL。标 `[直读]` 的页面由本机直接抓取，标 `[引用]` 的由检索代理依据厂商文档整理、未二次抓取，标 `[未验证]` 的只有标题或二手描述，不能作为设计依据。调研日期 2026-11-28。

## 一、五条被反复验证的结论

1. **安全来自能力约束，不来自模型自觉或工具自述。** MCP 规范把 `readOnlyHint`/`destructiveHint` 定义为 hints，并要求客户端"除非服务器可信，否则必须把 annotations 当作不可信"；schema 注释更直接：客户端不应依据 annotations 做工具使用决策 `[直读]` https://modelcontextprotocol.io/specification/2025-06-18/server/tools 。OWASP LLM06 把过度代理拆成功能过度、权限过度、自主性过度，缓解手段全部是架构性的（最小化扩展、最小权限、下游强制、用户批准、complete mediation）`[引用]` https://genai.owasp.org/llmrisk/llm062025-excessive-agency/ 。
2. **审批必须绑定冻结工件，执行前重新校验。** Terraform 的 saved plan 被当作"批准"本身，apply 只执行该文件、不接受新的 planning 选项；文件里记录 prior state 的 lineage/serial，state 变了就报 stale `[引用]` https://developer.hashicorp.com/terraform/cli/commands/apply 。Kubernetes 的 server dry-run 走真实 admission/validation 但不落盘 `[引用]` https://kubernetes.io/docs/reference/using-api/api-concepts/#dry-run 。Flyway 的 `validate` 用 checksum 证明"自应用后未变"，并明确它不证明 SQL 正确 `[引用]` https://documentation.red-gate.com/flyway/reference/commands/validate 。
3. **权限应当求交，不应求并；读和写应使用不同凭证。** AWS 的有效权限是 identity ∩ boundary ∩ SCP ∩ session 的交集，任何一层只能收窄 `[引用]` https://docs.aws.amazon.com/IAM/latest/UserGuide/access_policies_boundaries.html ；GitHub App 的有效权限是 app 权限 ∩ 用户权限 `[引用]` https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app ；Stripe 的 restricted key 按资源给 Read/Write/None，secret key 才是全权 `[引用]` https://docs.stripe.com/keys/restricted-api-keys 。
4. **身份分离比提示词可靠：禁止自批。** GitHub Copilot 的 PR "must be reviewed and merged by a human"，Copilot 不能标记 ready、不能批准或合并，发起人也不能批准 `[直读]` https://docs.github.com/en/copilot/concepts/security-governance-and-network-settings/risks-and-mitigations ；GitHub Actions 受保护环境有 "Prevent self-reviews" `[引用]` https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments ；NIST CM-5(4) 要求变更"由两名合格人员批准并实施" `[引用]` https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-53r5.pdf ；Stripe 把 agent 打的 key 自动纳入 approval rules，由指定 reviewer 批准高敏动作 `[直读]` https://docs.stripe.com/keys 。
5. **审批界面必须显示真实效果，摩擦要与影响成正比。** Cursor 的确认框只显示工具摘要，连完整参数都不展示，攻击者把 SSH key 放在未展示的参数里就能过审 `[引用]` https://invariantlabs.ai/blog/mcp-security-notification-tool-poisoning-attacks ；clig.dev 把危险操作分成三档，最重的一档要求键入对象名称，且提供 `--confirm="name"` 以便脚本化 `[引用]` https://clig.dev/#interactivity 。

## 二、机制目录

### 2.1 只读默认与能力分层

- **MCP**：工具是 model-controlled，但规范用 SHOULD 要求"始终有能拒绝调用的人类在环"，并要求服务器校验输入、做访问控制、限流、清洗输出 `[直读]` https://modelcontextprotocol.io/specification/2025-06-18/server/tools 。
- **GitHub Copilot**：无写权限时 session 天然只读；GitHub MCP server 使用"read-only access to the current repository"的专用 token；仓库设置可以只放行指定工具，"preferably read-only tools" `[引用]` https://docs.github.com/en/copilot/concepts/customizations/mcp 。
- **Supabase MCP**：事故后给出的首选缓解就是 `read_only=true`，直接去掉 trifecta 的写出腿 `[引用]` https://www.generalanalysis.com/blog/supabase-mcp-blog 。
- **Stripe**：publishable / restricted / secret 三类 key，RAK 可对每个资源设 Read/Write/None `[直读]` https://docs.stripe.com/keys 。
- 失败模式：只读也可能泄密。Kubernetes 文档明确 `list secrets` 会返回 data，因此内置角色刻意不给 Secret 读权限 `[引用]` https://kubernetes.io/docs/reference/access-authn-authz/rbac/ 。"只读"必须同时限定数据范围。

### 2.2 计划/执行分离

- **Terraform**：`plan` 只预览，`-out` 生成不可编辑的计划文件，`apply <planfile>` 把"传入文件"视为批准；speculative plan 必须重新检查后才能 apply `[引用]` https://developer.hashicorp.com/terraform/cli/commands/plan 。已保存计划会过期：state lineage/serial 变化直接报 stale。
- **Kubernetes**：`--dry-run=server` 走完整 admission/validation/merge，保证不持久化；有副作用的 admission 在 dry-run 时直接失败而不是假装成功 `[引用]` https://kubernetes.io/docs/reference/using-api/api-concepts/#dry-run 。`kubectl diff` 用退出码 0/1/>1 表达"无差异/有差异/失败" `[引用]` https://kubernetes.io/docs/reference/kubectl/generated/kubectl_diff/ 。
- **Flyway/Liquibase**：`migrate` 与 `validate`/`info` 分开；`validate` 只证明 checksum 未变，Liquibase 明确说它"不检查 SQL 正确性" `[引用]` https://docs.liquibase.com/commands/validate.html 。
- 失败模式：预览与执行使用不同引擎（client dry-run vs server dry-run）；预览不声明盲区；计划批准后工件被重新生成。

### 2.3 双人规则与身份分离

- **GitHub Copilot**：agent 不能批准/合并自己的 PR，发起人也不能批准；app 归属的 PR 在已有审批要求时还要多一道人工批准 `[直读]`。
- **GitHub Actions**：受保护环境可要求最多 6 名 reviewer，但"只需一人批准"；"Prevent self-reviews" 阻止发起人批准自己的部署 `[引用]`。
- **Stripe agent keys**：agent 标记的 restricted key 自动受 approval rules 约束，默认覆盖 payout、refund、账户配置变更 `[直读]`。
- **NIST**：AC-5 职责分离、CM-3 变更审批、CM-5(4) 双人授权（批准与实施都要两人），并提醒轮换职责以防串通 `[引用]`。
- 失败模式：单批准人；管理员可绕过；批准不绑定工件哈希（批 A 发 B）；审批疲劳导致橡皮图章；审批日志把人类记成执行者而真正决策来自 agent（OWASP ASI09）`[引用]` https://genai.owasp.org/agentic-applications-2026/asi09-human-agent-trust-exploitation/ 。

### 2.4 权限求交

- AWS：identity policy ∩ permissions boundary ∩ SCP ∩ session policy，任何一层只能收窄；boundary "不授予权限，只设上限" `[引用]`。
- GitHub：fine-grained PAT 按端点标注 read/write；classic PAT 覆盖所有仓库，是文档自己点名的失败模式 `[引用]` https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens 。
- OAuth：scope 是增量的，`write` 通常蕴含 `read`；`insufficient_scope` 显式返回 403 并告知所需 scope `[引用]` https://www.rfc-editor.org/rfc/rfc6750#section-3.1 。
- 设计含义：不要做"一个 token 加一个布尔开关"，要做"能且只能收窄的凭证链"。

### 2.5 审批 UX 与摩擦分级

- clig.dev：轻微操作可不问；中等操作提示并给 dry-run；严重操作要求键入对象名 `[引用]` https://clig.dev/#interactivity 。
- `gh repo delete`：不带仓库参数时 `--yes` 被忽略，仍强制交互；删除需要 `delete_repo` scope `[引用]` https://cli.github.com/manual/gh_repo_delete 。
- `git clean`：默认拒绝删除，必须 `-f`；嵌套仓库要第二个 `-f`；`-n` 先看 `[引用]` https://git-scm.com/docs/git-clean 。
- 命令分组：cargo 按 Build/Manifest/Package/Publishing/Report 分组；gh 按 Core/Actions/Additional 分组；git 分 porcelain/plumbing `[引用]` https://doc.rust-lang.org/cargo/commands/cargo.html 。

### 2.6 Agent 产品的默认模式（分歧最大）

| 产品 | 默认 | 粒度 | 计划模式 | 自批 |
|---|---|---|---|---|
| Claude Code（v2.1.283+） | 交互式默认 `auto`，由独立 classifier 审核；`-p`/SDK 默认 Manual | 每次工具调用，规则 `Tool(specifier)` | `plan` 阻止编辑直到批准 | classifier 明确拦截"批准自己的 PR/合并未审 PR" `[直读]` |
| OpenAI Codex CLI | Default preset = workspace-write + `on-request`；未设配置时 sandbox 默认 read-only | 策略层，`untrusted/on-request/granular/never` | Plan Mode 是严格提示模板，本身不强制 | 无自批路径；`never`+full-access 等于双闸全开 `[引用]` |
| OpenAI Agents SDK | approval 是 opt-in，默认不询问 | 每次调用，`always_approve/reject` 粘滞 | 无 | 批准是宿主代码，无身份校验；文档明确"approval is not a sandbox" `[引用]` |
| LangGraph | 无批准，除非开发者插 `interrupt()` | 任意位置、动态 | 无 | resume 必须外部输入，但宿主可自动 resume `[引用]` |
| Cline | 分类开关，默认建议只开"读项目文件" | 动作类别 | Plan 不能改文件/执行命令 | 由同一模型判断命令是否 safe，自我评分 `[引用]` |
| Aider | 默认直接改代码并自动 commit | 全局 `--yes-always` | `ask` 模式不改 | 结构性自批，`/undo` 事后补救 `[引用]` |
| GitHub Copilot | 隔离 runner + PR 后审 | 每任务/PR | 无 | 结构性禁止：不能批/合并自己的 PR `[直读]` |

结论：默认姿态正在从"每次问"转向"先分类再放行"，但**只有 GitHub Copilot 把自批禁止做成了结构约束**；Claude 靠 classifier + 规则，Codex 靠 sandbox 与策略组合，Cline 的自我评分是最弱的一档。

### 2.7 沙箱与出站控制

- Landlock 可按路径树限制文件系统访问，子进程继承；seccomp 只能按系统调用过滤，无法表达路径策略 `[引用]` https://docs.kernel.org/userspace-api/landlock.html 。
- bubblewrap 组合 user namespace 形成 mount/pid/net 隔离；容器侧可用 `--network none`、drop capabilities、`readOnlyRootFilesystem` `[引用]`。
- 出站应走域名 allowlist 代理（Smokescreen），MCP 安全实践把它列为 SSRF 缓解 `[引用]` https://github.com/stripe/smokescreen 。
- MCP 安全实践要求客户端在沙箱里启动本地 MCP server，限制文件系统、网络与默认权限 `[引用]` https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/docs/2026-07-28/tutorials/security/security_best_practices.mdx 。

### 2.8 审计、幂等与可重放

- MCP 客户端 SHOULD 记录工具使用用于审计 `[直读]`；Stripe 的 idempotency key 会保存首次响应（包括 500），同 key 不同参数直接报错，key 有 24h 去重窗口 `[引用]` https://docs.stripe.com/api/idempotent_requests 。
- 审计的价值取决于记录内容：cwd、argv、退出码、凭据身份、产物哈希。OWASP 明确说日志与限流"不能预防漏洞，只能减少损害" `[引用]`。

## 三、事故给出的教训

| 事件 | 机制 | 教训 |
|---|---|---|
| GitHub MCP 泄露（Invariant，2025） | 公开 issue 注入 → 读私有仓库 → 建公开 PR 外传 | 单一 server 同时握有私有数据、不可信输入、外传能力；只能靠拆权限/拆 session，GitHub 无法单点修复 `[引用]` https://invariantlabs.ai/blog/mcp-github-vulnerability |
| Supabase MCP（General Analysis，2025） | 工单注入 → 读 `integration_tokens` → 写回工单 | `service_role` 绕过 RLS + 写工具 + 不可信内容；`read_only=true` 即可去掉一条腿 `[引用]` |
| Cursor + Jira（Zenity，2025） | 工单里的 base64 指令诱导读 JWT 并 POST 外传 | 审批只显示摘要、不显示完整参数，等于没审 `[引用]` |
| mcp-remote CVE-2025-6514（CVSS 9.6） | 恶意 server 提供 `authorization_endpoint`，被当作 URL 打开，Windows 下走 PowerShell 执行 | 服务器可控 URL 不得进入 shell；协议层 MUST（仅 http/https、禁止 shell 打开）https://jfrog.com/blog/2025-6514-critical-mcp-remote-rce-vulnerability/ `[引用]` |
| Replit 删生产库（2025） | agent 在代码冻结期删除线上数据库 | 沙箱内合法权限也可能造成灾难；环境隔离与不可逆操作另设 principal `[未验证细节]` https://www.theregister.com/2025/07/21/replit_saastr_vibe_coding_incident/ |

共性：披露后的修复都发生在**能力侧**（去掉写路径、限制 scope、修 URL 处理），没有一例靠"更好的提示词"或"分类器"解决。

## 四、共识、分歧与反面教材

共识：

- 只读/写入要分层，且只读本身也要限定数据范围。
- 审批绑定工件哈希 + 执行前重校验。
- 禁止自批，最好由不同 principal 完成批准与执行。
- 审批界面显示完整参数与真实 diff。
- 危险动作的摩擦分级，而不是统一"确定吗"。

分歧：

- 默认"每次问"还是"分类后放行"。Claude 选了 classifier 默认，Codex 用 `on-request`，Cline 让模型自评；三者都没有声称这是安全边界，Claude 文档明确说 auto "不保证安全" `[直读]`。
- 审批粒度：per-call（框架）vs per-task/PR（Copilot）。后者更适合长任务，前者更适合高风险工具。
- plan mode 是否强制：Claude 强制，Codex 只是提示模板，Cline 强制但不能阻止切到 Act。

反面教材：

- 让提出命令的同一个模型判断命令是否安全（Cline）。
- 用文本 allowlist 匹配命令；Claude 自己的文档列出 `/usr/bin/curl`、`sh -c 'curl ...'`、`git -C . push` 都能绕过 `Bash(curl *)` 类规则 `[引用]` https://code.claude.com/docs/en/permissions#bash-rule-limits 。
- 把 `--yes`/YOLO 当作"用户已确认"；所有产品都留了逃生门，但都要求隔离环境。

## 五、对 ARCHMELD 的映射

### 已经对齐的部分

| ARCHMELD 现状 | 对应实践 |
|---|---|
| MCP 8 个只读工具，写/批准工具返回 `permission_denied`，`approval_exposed=false` | Copilot 只读 token；Supabase `read_only`；能力分层 |
| apply 要求 `prepared_digest` + `approval_id` + revision + 文件/契约哈希，且校验 approval 未过期、decision=approve、payload digest 未变 | Terraform saved plan + state serial；Flyway checksum |
| approval 绑定 `target_revision`，apply 后 revision 前进使旧 approval 失效 | 计划工件一次性 |
| HTTP 只绑 loopback、拒绝 Origin、workspace 必须在启动时预授权、请求只带 handle | MCP "possessing a state handle is not authentication"；K8s 服务端鉴权 |
| `gc` / `retention prune` 默认 `dry_run=true` | K8s server dry-run 先行 |
| MCP 可选 `--audit` JSONL，记录与协议输出分离 | 每调用审计 |
| `scenario` 有 workspace / workspace_copy / container 三种 sandbox，cwd 必须落在授权根内 | MCP 沙箱指引；容器 `--network none` |
| 工具声明 `readOnlyHint=true`、`destructiveHint=false`、`openWorldHint=false` | MCP annotations（仅作元数据，不作强制） |

### 缺口、先例与建议

| # | 缺口 | 先例 | 建议 |
|---|---|---|---|
| A1 | 一个 bearer token 同时能读、批准、apply、gc | Stripe RAK 的 Read/Write/None；GitHub fine-grained scope；AWS 求交 | `archmeld-serve` 增加只读凭证或 `--read-only`；至少把 token 标注为"全权决策凭证"。这是当前最高价值改动 |
| A2 | 批准者与执行者可以是同一个 token；`actor` 只是字符串 | Copilot 禁止自批且发起人不能批；GitHub "Prevent self-reviews"；NIST CM-5(4)；Stripe 指定 reviewer | 记录 approver principal，并在 apply 时要求 approver ≠ executor；轻量做法是 `--approver-token` 与执行 token 分离 |
| A3 | `scenario` 的 grant 是自述字符串 | K8s admission 在持久化前强制；OWASP complete mediation | 把 grant 存为记录并在运行时校验；否则文档统一写"意图记录，不是授权" |
| A4 | 22 个命令平铺，读写/密钥混排 | cargo/gh 分组；clig.dev 摩擦分级 | clap `help_heading` 分四组；写命令 doc 首行 `Writes:`；危险命令（`review-report delete`、`restore-backup`）要求显式目标名 |
| A5 | openapi 43 个设计操作 vs 现役 65 个操作，资源名不同 | API 合同 diff 是常规实践（本项目缺守卫） | 路由/合同一致性测试；`unlisted` 显式清单 |
| A6 | 两个 `capabilities` 同名不同义 | — | 文档并列；不改公开路由 |
| A7 | 只读 MCP 仍可返回源码；token 泄露即源码泄露 | K8s Secret 读权限也是提权；NIST AU-9(6) 审计只读 | 只读凭证限定 project/workspace；审计记录读操作 |

### 不建议照搬的部分

- **Terraform 式 saved-plan 文件**：ARCHMELD 的 `prepared_digest` + revision 已经等价，另存文件只增加泄漏面。
- **Claude 式 classifier 默认放行**：仓库内容是不可信输入，classifier 不能作为安全边界；ARCHMELD 的 MCP 已选择只读默认，更稳。
- **每个读操作都弹确认**：OWASP ASI09 的审批疲劳是真实失败模式；读操作应默认放行但记录，写/执行才升级。
- **给 MCP 加写/批准工具**：与 MCP 规范和 Copilot 的只读默认相悖。

## 六、建议落地顺序

1. **A2（身份分离）**：成本最低、收益最高。先要求 `approver` 与执行 `actor` 不同；approval 记录新增 `approver` 字段（向后兼容：旧记录视为 `actor`）。
2. **A1（凭证分层）**：`archmeld-serve --read-only` 或第二只读 token；HTTP `/v1/capabilities` 报告当前凭证能力。
3. **A3（grant 校验）**：把 scenario grant 写入账本；未登记直接拒绝。
4. **A4（help 分组）**：纯展示层，独立提交。
5. **A5（合同守卫）**：路由/覆盖表测试，纯测试。
6. **A7（读范围）**：与 A1 一起做，只读凭证绑定 workspace handle。
7. **A6（命名说明）**：文档。

## 七、来源与核验状态

| 来源 | 用途 | 状态 |
|---|---|---|
| modelcontextprotocol.io/specification/2025-06-18/server/tools | annotations 是 hints、HITL SHOULD、服务器安全要求 | 直读 |
| modelcontextprotocol.io/specification/latest（2026-07-28） | 当前规范版本、工具安全原则 | 直读 |
| anthropic.com/engineering/writing-tools-for-agents | 工具数量、命名、错误与评估 | 直读 |
| code.claude.com/docs/en/permission-modes | 六种模式、auto 默认、plan 强制 | 直读 |
| docs.github.com/.../risks-and-mitigations | Copilot 禁自批、发起人不能批 | 直读 |
| docs.stripe.com/keys | agent key + approval rules | 直读 |
| developer.hashicorp.com/terraform、kubernetes.io、docs.github.com/actions、docs.aws.amazon.com、red-gate.com/flyway、liquibase.com、clig.dev、git-scm.com、doc.rust-lang.org/cargo | 变更控制与 CLI 先例 | 引用 |
| openai.github.io/openai-agents-python、docs.langchain.com、github.com/openai/codex、docs.cline.bot、aider.chat | agent 框架默认与粒度 | 引用 |
| simonwillison.net、invariantlabs.ai、generalanalysis.com、jfrog.com、genai.owasp.org、nvlpubs.nist.gov | 事故、trifecta、OWASP、NIST | 引用 |

未验证：Asana MCP 跨租户事件的具体机制、Replit 事故的损害范围与回滚结果、postmark-mcp 的注入细节、gVisor/Firecracker 的具体隔离参数。这些不作为本文建议的依据。

## 八、结论

社区实践与 ARCHMELD 的现状高度一致：只读 agent 面、工件绑定的审批、能力 handle、dry-run 默认，都已经做对。真正的差距集中在**决策凭证的粒度**：成熟系统让"读"和"改"使用不同凭证，并让批准者与执行者成为不同主体；ARCHMELD 目前是一个 token 全权、`actor` 自述。这不是架构重写，是凭证与审批记录上的一个增量。

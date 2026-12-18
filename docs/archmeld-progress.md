# ARCHMELD 进度交接

- 工作仓库 / 分支 / HEAD：`<path> / `archmeld/initial` / 实际 HEAD 以 `git rev-parse HEAD` 为准（本文件不内嵌不断变化的 SHA）（上游固定基点 `ae4b2e54fc8ce1c074523943fc750b20f68bf8aa`，0.21.2）
- 完整阻塞审计（已清理/仍阻塞/复现/闭合条件）：`docs/REMAINING_BLOCKERS.md`。
- 当前阶段：**项目测试阶段**。不要求完整发布级验收；Ubuntu GUI/VS Code host 等按发布项延后记录；C++ WSL scip-clang v0.4.1 reference index 已在测试阶段验证。
- 上游固定提交与本地 diff：`ae4b2e54…`；全部本地改动见 `UPSTREAM_PATCHES.md`（新增 NDJSON 导出、`--archmeld-export-v1` / `--archmeld-state-root`、状态根隔离、探针测试、workspace 成员）
- 当前任务 / 状态：
  - B000 上游可重复基线：**closed for Linux worker path**。Ubuntu 24.04 + Rust 1.94.1 + GCC 13.3 + Clang 18 全套上游 `codegraph` 测试 141 passed / 0 failed / 1 ignored（exit 0，含 RocksDB）；证据 `docs/release-evidence/B000-ubuntu-24.04.json`。Windows GNU/UCRT64 的 `codegraph --lib` 含 RocksDB 59/59 通过；旧崩溃是 Strawberry/winlibs 13.2.0 历史问题，MSVC 未验证但非必需。Windows 验证汇总见 `docs/release-evidence/WINDOWS-VERIFICATION-2026-11-27.json`。
  - B001 工具链获取、许可证与锁定：**passed**（`toolchains.lock.json`、`platform-matrix.json`、`third_party/NOTICE.md`、生成依赖清单、`tooling/doctor.py` 全部哈希校验通过）。
  - B002 上游边界最小探测：**passed（本切片）**。稀疏 ID 导出缺项已实证（内存与 RocksDB 持久化两种后端）；两个独立 RocksDB 目录缓存不互相污染；graph-only 导出在 strace 下 0 个 AF_INET 套接字；`--archmeld-state-root` 将 graph.db、index_state 与启动标记全部写入状态根。
  - B003 证据核心和持久事务：**passed**。SQLite 迁移 + CAS + 原子多批导入；崩溃回滚、幂等、冲突、悬空关系、伪造 resolved_call、UTF-8 边界均有测试。
  - B004 快照、身份与源码位置：**passed**（AT010 的关系作用域在 B005 中由 config_digest 区分；跨语言构建变体验收仍在后续任务）。
  - B005 CodeGraph 桥接和首条真实索引：**passed**。真实导出 `crates/archmeld-core`：16 文件、335 节点、972 边；导入后 310 唯一实体、899 唯一关系、335 backend 映射、0 未解析、coverage=complete。
  - B006 统一查询与本地 API：**passed（本切片）**。有界 neighbors/impact/path/symbols/text 查询、同快照游标分页、历史源码读取、Job 状态机、事件重放与 resync、幂等取消、Bearer token 与真实 HTTP 进程测试。
  - B014 Go 与 Rust 语言包：**partial（Rust 已验证）/ 工具链已解除（Go）**。Rust：真实 rust-analyzer 验证 trait 分派、cfg 双变体（不同 config_digest 且 `cargo check` 两种 features 均通过）、跨模块宏定义定位、别名导入跨文件 rename（不误改同名函数）、函数指针不伪造目标；证据 `evidence/rust.json`。Go：真实 gopls 0.20.0 验证通过——跨包重命名 `util.Helper` 同步更新 `util/util.go` 与 `main.go`，`other/other.go` 同名函数未误改；接口/函数指针调用未伪造目标；进程审计无孤儿。证据 `evidence/go.json`，档案 `profiles/go.json`。AT031 的 Go 构建验证已闭合：真实 `go build -o`（改名前后）、`go test ./...` 与二进制运行均 exit 0，输出 `2 4 6`，未改动的 `other/other.go` 保持原名；命令 argv/cwd/env、退出码、产物哈希与进程审计记录在 `adapters/languages/evidence/go.json`。运行态 Trace 已由 `B030-runtime-linkage.json` 的 Rust 显式探针覆盖（4001 spans 全部映射，2 条 observed relation）。
  - B013 Java 与 C# 语言包：**Java/C# 真实验证通过（本切片）**。C#：csharp-ls 0.14.0 + .NET SDK 8.0.427，跨文件重命名 `Util.Helper` 更新 `Util.cs` 与 `Program.cs`，`Other.cs` 同名方法未误改，委托调用未伪造目标，进程审计无孤儿；证据 `evidence/csharp.json`。Java：jdtls 1.64.0.202610301801 需要 JavaSE 25（其自带 `org.eclipse.core.filesystem 1.12.0` 无法在 JDK 21 解析，旧失败保留在 `evidence/java-jdtls-startup.json` 并记录根因）；已按 Adoptium 固定版本下载并校验 Temurin JDK 25.0.5+8（zip sha256 `636bdc13…`，java.exe sha256 `f961fb8d…`），jdtls 真实会话验证：`Util.helper(1)`→int 重载、`Util.helper("xy")`→String 重载、`Other.helper(9)`→Other.java、接口调用→Transformer 接口、`@Marker` 定义与引用、反射 `getMethod("helper", int.class)` 不解析为 `Util.helper`；rename 预览更新 `Util.java`/`App.java`，不触碰 `Other.java`、`Other.helper(9)` 与反射字符串，进程审计无孤儿。证据 `evidence/java.json`、档案 `profiles/java.json`、锁 `adapters/languages/tools.lock.json`。剩余：rename 落盘属 B020/B021，Java 构建验证属 B022，Java 运行场景未跑。
  - B012 C/C++ 语言包：**partial（clangd 语义已验证）**。真实 clangd 18.1.8 + 两份 `compile_commands.json`（FACTOR=2/3）得到不同 config_digest；宏 `SCALE` 定义定位到 `shape.h`；重命名虚函数 `area` 同时更新 `shape.h`、`circle.cpp`、`main.cpp`；函数指针调用未解析为伪造目标；进程审计无孤儿。证据 `adapters/languages/evidence/c-cpp.json`，档案 `profiles/c-cpp.json`。Trace/build identity（B016）、构建验证（B022）、受控 apply（B020/B021）仍未完成。
  - B011 Python 与 JS/TS 语言包：**Python/TypeScript/JavaScript 已验证**。用真实 Pyright 1.1.408 与 typescript-language-server 4.3.4 完成：别名导入跨文件 rename 预览、同名函数不误改、动态 getattr/属性访问不产生项目内被调目标、进程审计无孤儿；JavaScript 单独验证（ESM alias、`src/other.js` 同名 export 未误改、`obj[key]()` 不产生项目目标）证据 `evidence/javascript.json`。证据在 `adapters/languages/evidence/{python,typescript,javascript}.json`，能力档案 `adapters/languages/profiles/`。运行态 Trace 与受控 apply 分别待 B016 后续与 B020/B021。
  - B010 LSP 与语言重构代理：**passed（rust-analyzer 真实往返）/ partial（其他语言）**。使用固定 rust-analyzer 1.94.1 完成真实 LSP 会话：显式 spawn 授权（未授权拒绝并写审计）、initialize/didOpen/textDocument/rename、真实 WorkspaceEdit 经 file://<path> URI 映射到快照预览并生成补丁；关闭时审计 spawn/rename/shutdown、退出码与子进程，无孤儿进程。语言能力仅认 `verified` 状态，契约中的 target_not_verified 一律不授予；WorkspaceEdit 预览支持 UTF-8/16/32 LSP 位置转换、多文件补丁、原子拒绝（越界/重叠/绝对 URI/资源操作），且不写磁盘；`executeCommand` 永不自执行，安装与网络请求固定拒绝。
  - B009 SCIP 语义导入：**passed（Rust 与 Python 真实索引）/ partial（其余语言）**。实现官方 SCIP protobuf 解码（无需 protoc），支持 UTF-8/16/32 范围转换、definition/reference 分离、外部符号无假 anchor、同名符号按 moniker 作用域区分；reference 只生成 semantic `references`，从不生成 `resolved_call`。真实金标：rust-analyzer 1.94.1（`rustdemo.scip`，sha256 f8164986…）与官方 `@sourcegraph/scip-python@0.6.8` 在 WSL Ubuntu 生成的 Python 索引（`python.scip`，sha256 5ef0cd26…）。新增 `import_scip` 可执行示例；真实运行得到 8 实体/3 references（Rust）且无 resolved_call。
  - B008 Manager 与 Expedition 生命周期：**passed（核心与 HTTP 入口）**。`openProject/getProject/closeProject/promoteProject` 已接入本地 API：只接受启动时 `--allow-workspace` 允许列表生成的 handle，绑定 project_id 持久化；close/promote 校验 expected_revision 并用 idempotency_key 重放；handle 重开保持 project_id。项目 id 为身份、工作区路径只作位置历史；外部状态根强制在仓库外；Expedition 关闭清理 cache/scratch 但保留账本；重启后未关闭会话标为 interrupted、项目 recovering，不自动删数据；Expedition→Manager 提升保留全部证据。
  - B007 代码—图工作台：**passed**。新增 `archmeld-vscode/` 薄扩展：光标→实体按 anchor 精确匹配（不再取同名第一个）、节点→历史源码虚拟文档、边→证据列表、文件/职责/运行三视图、稳定身份锚定布局、未知/候选边样式与回退导航；webview 已接入本地 vendored Cytoscape.js（preset 布局），无 Cytoscape 时保留确定性 SVG 回退。编辑器内自动化用本机 VS Code 扩展测试宿主真实启动服务、执行 `archmeld.openGraph` 并确认 `ARCHMELD Graph` 面板，结果写入 `docs/evidence/ui-result.json`。
- 已完成且有证据的项：
  - 固定 checkout 与 SHA 校验（`baseline/commands.ndjson` 记录 cwd/argv/退出码/耗时/工具版本/日志哈希）。
  - 上游基线：Linux `cargo test -p codegraph --locked` = 58 lib + 5 探针 + 72 集成 + 6 doctests，共 141 通过、0 失败、1 ignored；Windows 内存基线 `--lib --no-default-features` 40 通过。
  - B003/B004/B005 的 Rust 测试：`cargo test -p archmeld-core --locked` 共 34 项通过。
  - 哈希规范：`examples/hash-vectors.json` 三个向量、拒绝用例、blob 向量全部匹配。
  - 真实仓库→快照→结构导出→证据账本→backend 映射纵向链路。
- 已实施但待验收：
  - `GET /v1/entities/{entity_id}` 的 OpenAPI 未声明 project_id/snapshot_id 参数；实现要求两者并提供 400。契约需补参数或用一次 ADR 说明，不能静默改变。
  - B010 目前只验证了 rust-analyzer；其他语言服务器的启动参数、能力与进程行为待各语言包任务。`executeCommand` 刻意不执行；真实“拒绝/批准执行”事件流仍待 B028。预览只支持文本编辑，不支持 create/rename/delete；实际应用属 B020/B021。
  - `@sourcegraph/scip-python@0.6.8` 在 Windows 仍因 `new RegExp(path.sep)` 反斜杠缺陷无法直接运行；已通过 WSL Ubuntu 生成真实 Python 索引绕过，Windows 原生仍需 Linux worker 或上游修复。SCIP 引用按文件实体作为 source（未声明调用者归属），调用语义仍不从 SCIP 推断。SCIP 导入尚未接入 CLI/HTTP；AT021/AT022 的语言覆盖需在各语言包（B011–B014）补齐。
  - AT019 的“导出”阶段依赖 B027；AT080 的进程监控证据待 watcher/任务层（B016/B025）。`ProjectOpenRequest` 没有 project_id/重定位字段，HTTP 层仓库移动后的重连续接需契约修订（ADR-018 只修订了 getEntity）。
  - `getEntity` 契约偏差已由 ADR-018 记录，但规格包本体仍为 1.0，需在下一版包内吸收。
  - B007 已用 CDP `Page.captureScreenshot` 捕获真实扩展宿主渲染帧（`docs/evidence/b007-workbench.png`）：ARCHMELD Graph 面板、Cytoscape 节点、candidate 虚线边与图例、历史快照提示、状态栏 coverage 均可见；结果文件 `docs/evidence/ui-result.json` 记录 capture_method=cdp。
  - AT004 持久化稀疏导出：Linux 探针已通过（before/after 集合一致；导出仍漏最高 ID）。
  - AT005 缓存隔离：两个独立 RocksDB 目录的节点集合互不混入；`--archmeld-state-root` 进程级测试通过（启动标记也写入状态根，`~/.codegraph` 不存在）。
  - AT006 网络审计：graph-only 导出全程 0 个 AF_INET 连接；遥测仅写 stderr，未发送。
  - AT013 的取消/缺批/重传子集：缺批、重传冲突已在 B003 覆盖；取消流程待 B006 作业层。
- 失败/阻碍及最小复现：
  - 历史（2026-11-02，Strawberry/winlibs GCC 13.2.0）：`cargo test -p codegraph --locked`（Windows GNU，含 RocksDB）→ `storage::rocksdb_backend::tests::test_delete` 崩溃，退出码 `0xC0000005`。2026-11-27 用 MSYS2 UCRT64 GCC 16.1.0 重建后 `codegraph --lib` 59/59（含该测试）通过；旧复现路径 `<path> 已不存在，不再作为当前限制。
  - MSVC 链接器与 Windows SDK 缺失；安装 Visual Studio Build Tools 属需批准的独立步骤。
  - 构建环境修补（非源码）：`CXXFLAGS=-include cstdint`、`LIBCLANG_PATH`、PATH 中 MinGW DLL 优先、`TMP/TEMP` 指向 F 盘。
- B006 测试：`cargo test -p archmeld-core` 40 通过；`cargo test -p archmeld-api` 2 项真实 HTTP 测试通过（启动 `archmeld-serve`、TCP 请求、SSE 重放、幂等取消、token 403）。
- 缺口关闭：B008 HTTP 生命周期路由已实现（真实进程测试覆盖 handle、幂等、409、403）；B009 真实 Python 索引已生成并纳入测试；SCIP 导入已有 CLI；`getEntity` 契约偏差以 ADR-018 + 补丁文件记录。
- B012 测试：新增真实 clangd 语言包测试 1 项；核心全量现 60 项通过。
- B011 测试：核心测试新增 2 项真实语言包（Pyright、typescript-language-server），当前 `cargo test -p archmeld-core` 59 项通过；证据文件由测试生成。
- B010 测试：`cargo test -p archmeld-core` 57 通过（含 2 项真实 rust-analyzer 会话：未授权 spawn 拒绝与审计、真实 rename→预览→无孤儿进程）；`cargo test -p archmeld-api` 3 项通过。
- B009 测试与闭环：核心测试现 55 项（含真实 Python SCIP）；HTTP API 3 项真实进程测试；`import_scip` CLI 在真实索引上通过。
- B009 测试：`cargo test -p archmeld-core` 49 通过（新增 4 项 SCIP：合成索引的定义/引用/外部/重名、UTF-16→字节、缺失文档 partial、真实 rust-analyzer 索引导入）。
- B008 测试：`cargo test -p archmeld-core` 46 通过（新增 5 项生命周期：脏仓库不污染、重启+移动仓库保持 project_id/证据、提升保留证据、拒绝仓库内状态根与模式偷换、双模式打开不触碰工作区）。
- B007 测试：`node --test test/*.test.js` 12 项通过（布局稳定性、视图投影、关系确定性、选择防循环、HTML 转义/离线 CSP、真实 `archmeld-serve` 的 health/token/错误映射）。
- 实际运行命令、退出码与 artifact 路径：`baseline/commands.ndjson`、`baseline/logs/`、`baseline/environment.json`；真实导出 `upstream-probes/real-export/archmeld-core.ndjson`；导入账本 `upstream-probes/state-real-002/`；Linux 日志 `upstream-probes/real-export/linux-*.log`。
- 当前快照/契约/工具链 digest：真实导入快照 `sha256:eb5ef17874cebfac474390736855fd013b7b6af59312d594b3c14751dd6f0323`；配置 `sha256:2e92404d032137be5846ec5d0b928390846f0f2d4ca71456928bd3c390de0aac`；工具链哈希见 `toolchains.lock.json`。
- 用户授权范围与明确禁止：按 `docs/archmeld/AGENTS.md`；未上传源码，未安装付费服务，未修改用户业务仓库。磁盘清理仅删除 Docker 构建缓存与 pip/npm 可再生缓存。
  - B015 运行证据规范化与时间线：**partial（导入/查询/多时钟完成）**。新增 runtime_runs/runtime_spans/runtime_links 迁移（schema 8）与导入器：纳秒时间戳以十进制字符串保存（>2^53 不丢精度）、clock 单位显式、clock domains/uncertainty 保留、跨域不伪造全序（`total_order=false` 且按域分组）、build config 不匹配时拒绝或显式 unbound、lossy/loss_notes 与原始 artifact 摘要保留、父跨度/重复 ID/环/浮点时间戳/悬空 link 校验、时间线窗口查询与截断标记。真实 VizTracer/OTLP/Perfetto/Tracy 采集与 UI 集成待 B016/B007 扩展。
  - B016 场景执行与因果关联：**partial（本切片通过 AT036/AT037/AT074）**。受控执行：显式 ExecutionGrant、argv 无 shell、环境白名单、4 MiB 输出上限、超时/协作取消、进程树审计与清理（Windows `taskkill /T /F`，仅终止本会话树）、stdout/stderr CAS、manifest 记录 argv/cwd/pid/退出码/耗时/哈希/grant/process list/survivors/overhead（未测量即 unknown）。因果映射：仅显式 `parent_span_id`、flow/message/task ID 或 link 建因果边；span→entity 只认显式 `archmeld.entity_id`/probe，未知/缺失映射显式计入 coverage；relation 以 runtime 证据写为 observed，绝不改写或提升既有 static_call_candidate；unbound trace 只可浏览、不生成 observed 关系。真实证据：两个 OS 进程经 stdin 管道异步交接 `order-42`，仅该 correlation 生成 `communicates_with`，时间重叠的 helper 无边；跨进程 clock domains 无全序，link 记录 uncertainty；取消运行记录子进程清单且 survivors=0、completion=cancelled。证据 `docs/evidence/B016-causal-async.json`，测试 `runtime_causal.rs`/`causal_scenario.rs`/`scenario_run.rs`。CLI 场景作业已接入：`archmeld scenario` 对显式 snapshot 运行命令（cwd 必须在授权 workspace 内、显式 grant、stdout/stderr 入 CAS、超时/进程树审计），真实 `python -c print(42)` 运行通过。场景 HTTP 路由已接入：`POST /v1/scenarios`（workspace_handle 授权、cwd 必须在 workspace 内、grant.granted 必需、argv 无 shell、超时/进程树审计）与 `GET /v1/scenarios/{run_id}`；真实 HTTP 测试覆盖成功运行、未授权 403、越界 cwd 400。剩余：进程内 state/counter 采集、Tracy/Perfetto 原生适配。**后续切片已闭合这两项**：schema 17 新增 `runtime_metrics`/`runtime_metric_samples`，trace 可选 `counters`/`states`（时间戳十进制字符串、有限数值/有界状态值、时钟域校验、窗口过滤与截断显式）；指标永不生成跨度、因果边、observed 关系或架构事实，显式 entity/probe 无法解析时计 unknown，未声明映射计 process-scope。适配器：probe JSONL `counter`/`state` 事件、Chrome `ph:"C"` counter track、Perfetto 原生 protobuf（interned data、clock snapshot 并查集校准、slices/counters/states、无 end 的 slice 与未闭合 state 记 loss、debug annotation `archmeld.entity_id`）、Tracy 原生保留（真实 `.tracy` 入 CAS 并写 `artifact_refs`，官方 `tracy-csvexport -u -p` 摘要映射 zone/plot）。CLI `archmeld trace-import` 支持 perfetto/tracy/probe/chrome、locator JSON、bound snapshot 与 config_digest 校验，未授权 unbound 与 config 不匹配均拒绝。真实工具与证据：Perfetto SDK v59.1 自写探针捕获 2 slices/4 counter samples/2 state intervals；Tracy 0.13.1 capture 两名真实 zone/4 个 plot；`docs/release-evidence/B016-native-traces.json`、`adapters/traces/fixtures.lock.json`；测试 `perfetto_native` 5 项、`tracy_native` 3 项。限制：不自行解码 Tracy 原生协议、plots 无单位、Tracy CSV 无状态区间、Perfetto SDK counter 不能带 debug annotation。与 S06 的差异：S06 要求 Perfetto 原生 trace 由本地 trace processor 查询；当前实现为内置 protobuf 子集解码（只导入显式 slices/counters/states，不复制全部事件），尚未调用 trace processor；Tracy zone 的 `src_file`/`src_line` 保留在 attributes，VS Code 跳转已接入（ADR-045）：新增 `POST /v1/source/file`（只从 snapshot files/CAS 读取相对路径的行窗口，返回 blob digest/line_start/line_end/truncated）、`GET /v1/runtime/{run_id}` 与 `/summary`；扩展命令 `archmeld.openTraceFrame {runId, spanId?}` 读取 timeline 中带 `tracy.src_file`/`src_line` 的 zone，打开只读 `archmeld-snapshot-file` 虚拟文档并把光标定位到准确行。真实扩展宿主：run `run.tracy.ui` 打开 `tracy_probe.cc:14`，命令 164 ms，编辑器文本与 API 摘录一致、光标行正确，截图显示 `ZoneScopedN("stage.queue");` 被选中。证据 `docs/release-evidence/B016-trace-source-jump.json`、fixture `docs/evidence/ui-trace-state`（可由 `#b016-trace-ui-fixture` 重建，已从版本库忽略），测试 `source_file_api` 3 项、扩展单元 31 项与模块/API 路由测试；核心+API 全量 149 passed / 0 failed / 0 ignored（62 个结果段），命令 `#b016-trace-ui-fixture`、`#b016-trace-jump-host`、`#b016-trace-jump-extension-tests`、`#b016-trace-jump-full-regression`。可选 trace processor 查询后端已实现（ADR-046）：`--format perfetto --trace-processor <path>` 用固定 `trace_processor_shell` 执行显式 slices/counters SQL，slice→span（parent 仅由同 track 的 depth-1 且仍活跃的 slice 推导）、counter track→counter series；未完成 slice 与 state track 跳过并写 loss note，4 MiB 输出上限显式失败。真实 CLI：v59.1 二进制 sha256 `3acc5aca…`，2 slice/4 counter rows → 2 spans/1 counter（值 0/3/1/0）；与内置解码器在同一 fixture 上的 names/samples 一致。证据 `docs/release-evidence/B016-trace-processor.json`、`adapters/traces/fixtures.lock.json`，测试 `perfetto_trace_processor` 与 `trace_import_cli`，命令 `#b016-trace-processor-cli`、`#b016-trace-processor-tests`、`#b016-trace-processor-cli-tests`；核心+API 全量 151 passed / 0 failed / 0 ignored（63 个结果段），命令 `#b016-tp-full-regression`。B016 剩余项已清空；差异与限制见 ADR-039/ADR-046。scenario 运行与 trace-import 的显式关联已实现（schema 18、ADR-044）：`--scenario-run-id`/`RuntimeImport.scenario_run_id` 要求 scenario run 存在、snapshot 与 config digest 一致，trace 内嵌 `scenario_id` 必须相同；验证通过后证据记录 `scenario` 对象（run/snapshot/config/exit_code/timed_out）并在 timeline/summary 中给出 `scenario_run_id`。未提供显式 id 的内嵌 `scenario_id` 只作为 producer 声明，证据标为 `producer_declared_unverified` 并写入 coverage limitation，不写入 `scenario_run_id`；同一 artifact 以不同关联重导入为冲突。真实运行：`python -c print` 场景 run 与 normalized trace 关联成功，timeline/summary/evidence 一致；缺失、id 不匹配、跨 snapshot 均拒绝；CLI `--scenario-run-id` 成功与缺失 id 拒绝。证据 `docs/release-evidence/B016-scenario-trace-link.json`，测试 `scenario_trace_link` 4 项与 `trace_import_cli` 关联 1 项；核心+API 全量 145 passed / 0 failed / 0 ignored（60 个结果段），命令 `#b016-scenario-link-tests`、`#b016-scenario-link-cli`、`#b016-scenario-link-full-regression`。
  - B017 解释调查与架构候选：**本切片通过 AT038/AT039/AT076，并闭合架构接受/拒绝动作（候选审查 UI 为只读面板）**。新增 schema 9：claims/claim_reviews/investigations/architectures/architecture_reviews。Claim 只接受 proposed/needs_review 提案，支持/反证引用必须存在于同快照 evidence 或 claim；rejected 必须有反证，accepted 必须有支持，复核追加 revision 与审计。架构候选只接受 candidate/needs_review、dependency=candidate，`observed` 依赖直接拒绝；不向 entities/relations 写任何行。CodeBoarding 适配器导入真实 `analysis.json`（commit `a38a8d15…`，sha256 `1e4928f6…`）：22 组件、88 依赖，95 个源码引用中 2 个因行号越界标 unverified（review=partial），0 个新增实体/关系；注入不存在组件端点仍保留为 unverified candidate。模型 provider 默认 `unconfigured`，provider commands 存为数据且 `commands_executed=0`（sentinel 未创建）；人工 Claim/Architecture 无模型可用。真实 AT039：实际 scenario 产生 200ms wait/30ms compute Trace，原“compute 主导”假设被 runtime 反证 rejected，结论 claim 接受，investigation 记录后续实验。证据 `docs/evidence/B017-interpretation.json`；HTTP 路由测试 `interpretation_http.rs`；契约偏差 ADR-020 + `contracts/archmeld/openapi-b017-extensions.patch.json`。候选审查 UI：VS Code 命令 `archmeld.reviewArchitecture` 经 `GET /v1/architectures/{id}` + `/review` 渲染只读面板（候选、未证引用、缺失成员/证据、未解析端点、ignored commands），16 项扩展单测通过。CodeBoarding 原生静态分析已实际运行：commit `a38a8d15`、Python 3.12.12、tokei+Pyright，目标 `asyncio` 得到 986 CFG nodes/1075 edges/1070 references/536 diagnostics，证据 `docs/release-evidence/B017-native-static.json`；模型解释与 `analysis.json` 生成已用授权 provider 真实运行（ADR-049）：provider `opencode go orange` / 模型 `deepseek-v4.1-flash`，key 由运行时代理从 ZCode provider 配置读取（从不进入 argv/日志/证据），代理补 `x-opencode-session` 头；CodeBoarding `full --depth-cap 2` 在 pin 的源码副本（commit `a38a8d15…`）上运行，11 次模型调用、88,612 input / 22,718 output tokens，生成 2,014,697 B、sha256 `8a81ed5d…` 的 `analysis.json`（6 个根组件、101 条关系）；导入后 29 组件/132 依赖/136 个源码引用全部 resolved，candidate_only=true、certain_calls_added=0、entities/relations 新增均为 0；架构 producer 记录 provider/model/host/calls/tokens，HTTP 拒绝未知 model 字段（含 api_key）。证据 `docs/release-evidence/B017-model-interpretation.json`、`docs/evidence/B017-model-provenance.json`、`docs/evidence/B017-model-analysis.json`，测试 `b017_model_analysis` 与 `interpretation_http`，命令 `#b017-model-analysis-run`、`#b017-model-import-test`、`#b017-model-http-test`；核心+API 全量 155 passed / 0 failed / 0 ignored（66 个结果段），命令 `#b017-model-full-regression`。架构接受/拒绝已实现：`review_architecture` 追加 revision（accept→accepted、reject/request_changes→needs_review、mark_reviewed→reviewed），要求 expected_revision/reason/actor/idempotency，记录 `architecture_reviews` 与事件，不修改源码/实体/关系；`GET /v1/architectures/{id}/reviews` 可查历史。证据 `docs/evidence/B017-interpretation.json`（`architecture_review_actions`）。
  - B018 As-Is/To-Be 与可执行架构规则：**verified（本测试阶段闭合；AT040/AT041/AT075）**。新增 `blueprint`：To-Be 目标图 diff 只生成 typed intents（remove_dependency/introduce_boundary/retire_component/split_responsibility）、受影响 ledger 路径与候选 plan，`source_mutation.state=none`、files_written=0、changesets_created=0；测试对三个真实源码文件做前后哈希比对并确认目录关系数不变。规则注册表 `forbid_dependency` + `ledger.dependency_path.v1` 与 `acyclic` + `architecture.acyclic.v1` 可执行，沿 imports/references/calls/reads/writes 等关系做深度≤6 的有界路径搜索，直接与声明范围内间接违规都能捕获；静态路径覆盖恒标 partial，未发现路径只返回 `no_violation_found` 而非 passed；required declared_only 与未注册 checker 均阻塞验收（人工意图不当可执行检查）。HTTP 扩展 `POST /architectures/{id}/diff`、`/check` 已接入。证据 `docs/evidence/B018-rules.json`，测试 `blueprint_rules.rs`；偏差 ADR-021 + `contracts/archmeld/openapi-b018-extensions.patch.json`。`acyclic` 对声明范围内的 candidate dependency graph 做确定性 DFS：有环即 violated 并阻塞验收，无环为 passed（coverage=complete_declared_graph，明确 runtime cycle 不在范围内）。证据 `docs/evidence/B018-rules.json`（`AT041_acyclic`）。To-Be 编辑 UI 已实现：`archmeld.editTargetGraph` 加载 As-Is 模型，编辑候选 JSON 后经只读 diff 路由返回 typed intents/plan，不写源码或账本；候选审查面板已接入 `/check`，显示 rule state、blocking rules、coverage 与 violations。四个 checker 已可执行：新增可选 `parameters`（ADR-037 + contract patch），`allowed_layers` 检查层序方向、`interface_only` 检查跨组件依赖是否经过声明接口、`ownership` 检查 owned_state/owned_resources 多所有者、`custom_contract` 支持 no_self_dependencies/max_dependencies_per_component/require_dependency_reason；未知断言仍 inconclusive。蓝图测试 3 项通过，源码不变。B018 的剩余项仅为“断言集按需扩展”：当前四个可执行 checker（forbid_dependency、acyclic、allowed_layers、interface_only/ownership）与三个 custom_contract 断言已覆盖声明需求，任意脚本始终不执行；新增断言必须走代码注册与测试，不提供用户脚本入口。因此本测试阶段无活跃断言需求，B018 按声明范围闭合，限制保留在文档中。
  - B019 冻结契约与迁移计划：**partial（本切片通过 AT042/AT043；AT072 三实现向量通过）**。新增 schema 10：behavior_contracts/plans/plan_approvals。Contract digest 定义为 AM-C14N-1(contract 去掉 digest/frozen)，提案必须携带匹配 digest 且 frozen=false，存储时 frozen=true；revision 必须为 latest+1。Plan 校验 target architecture 同快照、contract_digest 与最新冻结契约一致、step id 唯一、allowed_paths 为相对路径、required_check_ids 必须存在于契约 checks、depends_on 存在且无环；任一失败不写入 plan，也不创建任何 ChangeSet 行，源码哈希不变。批准追加 revision 并绑定 contract_digest；契约 tolerance 从 0.1 改为 0.2 后 digest 改变，旧 plan 动态标 stale，旧批准与新 digest 均被拒绝。AT072：Rust hash 向量、Python `check_pack.py`（含 sealed pack 全部 manifest/SHA256 完整性）、TS `canonical.js`（3 向量 + float/大整数/非 ASCII key/lone surrogate/重复键拒绝）一致。证据 `docs/evidence/B019-plan-contract.json`，测试 `plan_contract.rs`；偏差 ADR-022 + `contracts/archmeld/openapi-b019-extensions.patch.json`。附带修复：`docs/archmeld` 副本缺失 LICENSE/README 导致 pack 校验失败，已按 manifest 恢复并删除重复别名文件。剩余：ChangeSet/staging 属 B020/B021，plan 执行与 check 运行属 B022。
  - B020 受控暂存与可审查变换：**本切片通过 AT044/AT045（真实仓库、真实脏修改）**。新增 schema 11：changesets/change_operations/staging_verifications/approvals。ChangeSet 从 approved plan step 派生且 `allowed_paths` 不得大于 step；read_set 必须存在于基础快照；build_config/environment 必须重算出基础快照的 config/environment digest，`snapshot_options` 必须显式给出且与基础快照采集语义一致（避免 resulting snapshot 漏掉未跟踪文件）。`prepare` 把基础快照字节物化到 `<state_root>/staging/<project>/<changeset>/`（拒绝落在活动仓库内），只由外部工具写暂存区；重扫拒绝 symlink、二进制、保留名、大小写折叠冲突、越权路径与 read_set 变更；native move 必须保持内容（v1 不合并 move+update）。前后字节全部入 CAS，prepared artifact 为 S19 规范 preimage，`prepared_digest` 可由客户端重算；operation diff 仅在 allowed_paths 内，原始仓库在准备前后逐文件哈希一致（包括用户未提交修改和未跟踪文件）。双层审批：plan approval 只授权准备，`prepared_change` approval 绑定 `(changeset, revision, prepared_digest)`；无 prepared 批准 apply 被拒绝，restage 改变 digest 后旧批准立即失效，新 digest 批准后可真实应用。VS Code 命令 `archmeld.reviewChangeSet` 提供差异/摘要面板，只在 prepared 且无批准时显示“批准此确切变更”，有批准时显示“应用此确切变更”，applied/failed/conflicted 时显示“恢复自有写入”；apply/recover 需配置 `archmeld.workspaceHandle` 并二次确认。证据 `docs/evidence/B020-staging.json`，测试 `changeset_stage.rs`；偏差 ADR-023 + `contracts/archmeld/openapi-b020-b021-extensions.patch.json`。
  - B021 安全应用、并发与恢复：**本切片通过 AT046/AT047/AT048/AT049/AT078**。新增 schema 12：writer_leases/apply_journal。apply 需 prepared 状态+精确 prepared_digest+未过期 prepared 批准；单写租约带 owner 与递增 fencing token，过期接管后旧 token 在每次写前校验并拒绝。preflight 重新校验 read_set 和目标文件 CAS、路径根、symlink 与 Windows junction；任何外部修改使 ChangeSet 转 stale 且不写文件。apply 后校验 resulting snapshot 的 write set 覆盖（新增/更新/move 目标必须带 postimage，delete 必须消失），覆盖不足即 failed。apply 在第一次替换前用单事务写入 applying revision、operation 行与 journal intent；每文件 `replace_started -> replaced`，临时文件+flush+rename（create 用独占 hard link），不声称跨文件原子。第 2 个替换后注入故障：状态保持 applying，journal 可检测中间态；恢复按 journal 逆序还原，只还原仍等于 postimage 的文件，用户后续修改保留为 conflict 并存入 CAS 用户版本，其余文件继续恢复；恢复后快照与无关脏文件不变，未使用全仓 reset/clean。大小写重命名经临时路径完成且可恢复，目标已存在在准备阶段拒绝，新建文件被用户改过后恢复不删除；junction 竞态下仓库外文件哈希不变（Windows 实测）。证据 `docs/evidence/B021-apply.json`，测试 `apply_recovery.rs`。剩余：apply 后的 required 检查/架构 diff 与 acceptance 属 B022；二进制修改、目录操作、跨文件原子性明确不做。
  - B022 独立验证与验收状态：**本切片通过 AT050/AT051/AT052**。新增 schema 13：verification_runs/check_results。验证只接受 applied ChangeSet 的 resulting_snapshot，请求若携带 staged/base snapshot 直接拒绝；运行前后都按 snapshot files 逐文件哈希比对，漂移记为 evidence_invalid 且不得 accepted。检查集合严格来自冻结契约：缺结果、extra result、required unsupported/inconclusive/not_run/timed_out/failed 均不通过；optional 未通过保留原状态。执行器复用 scenario 的无 shell argv、环境白名单、4 MiB 输出上限、声明超时与 `taskkill /T /F` 进程树清理；超时只执行一次，状态 timed_out，不重试，survivors 为空。predicate：exit_code、test_report（JUnit/JSON，min_tests≥1、max_failures、零测试失败）、file_digest、architecture_rules（partial 为 inconclusive，violation/blocked 为 failed）、numeric_tolerance（shape/units 先行、decimal atol/rtol、nonfinite reject/match、CAS 或工作区 artifact）、invariant（numeric.invariants.v1：finite/nonnegative/range/monotonic/constant/sum，未注册 rule/checker 为 unsupported）、performance_budget（min/max/mean/median/p95/p99/sum/count、min_repetitions、environment_digest、baseline_max_ratio；样本不足/环境不符/缺 baseline 为 inconclusive）。verdict 由确定性 Rust evaluator 产生；accepted 另设动作并重新比对 snapshot 后才写入。证据 `docs/evidence/B022-verification.json`，测试 `verification.rs`；偏差 ADR-024 + `contracts/archmeld/openapi-b022-extensions.patch.json`。证据补充 `docs/evidence/B022-predicates.json`。validation UI 已补：ChangeSet 面板可发起 verify、展示逐 check 状态/验收/失败原因，并在 accepted 时提供独立 accept 动作；API client 增加 verifications/verification/verify/accept。扩展 25 项测试通过。每检查文件系统隔离已实现（ADR-043）：契约 check 可声明 `sandbox: {mode: workspace_copy, include, exclude}`；verify 在命令启动前从 resulting snapshot 的 CAS blob 物化被选文件到 `<ledger>/verify-sandboxes/<verification_id>/<check_id>/`，cwd 与 predicate 的 artifact 解析都限制在副本内，绝对路径/`..`/symlink 越界在启动前拒绝。通过后删除副本，失败/错误/超时/取消保留并记录 `retained:true`；check detail 记录 mode/include/exclude/source snapshot/file_count/bytes/manifest_digest 与限制。新提案的 command check 必须显式声明 `workspace_copy` 或 `workspace`，未声明直接拒绝；字段出现前冻结的旧契约仍可验证并记录 `mode=workspace, declared=false, isolated=false`，可选字段在序列化时省略，既有契约 digest 不变。契约校验拒绝空 include、checker-only sandbox、workspace 模式带 allowlist。真实运行：受检命令读取 applied `src/a.py`、写入 `scratch/report.txt`，工作区保持逐字节不变；副本 5 个文件/58 B，manifest digest `sha256:8289159c…`，通过后副本删除；排除文件（`config/settings.toml`、`src/b.py`）不在副本中；cwd=`..` 在执行前以 error 拒绝且 `materialized=false`。证据 `docs/release-evidence/B022-sandbox.json`、ADR-043、`contracts/archmeld/openapi-b022-extensions.patch.json`，测试 `verification.rs` sandbox 4 项（该文件全量 8 项）；核心+API 全量 140 passed / 0 failed / 0 ignored（59 个结果段），命令 `#b022-sandbox-tests`、`#b022-full-regression`。边界：`workspace_copy` 是物化 allowlist 副本，不撤销进程自身的文件系统权限；OS/容器级隔离已新增 `sandbox.mode=container`（ADR-050）：镜像必须 digest-pinned 且本地已存在（`--pull=never`），`--network none`、`--read-only`、`/tmp` 64 MiB tmpfs、`no-new-privileges`，快照副本挂载到 `/workspace`，超时/失败执行 `docker rm -f` 并记录 `container.removed`。真实测试：pinned `debian@sha256:99c0b25c…` 下读取 included 文件、看不到 excluded 文件、根文件系统写失败、无 `eth0`、容器删除、工作区不变；证据 `docs/release-evidence/B022-container-sandbox.json`，测试 `verification.rs` 容器用例（该文件全量 9 项），命令 `#b028-container-sandbox-tests`；核心+API 全量 156 passed / 0 failed / 0 ignored（66 个结果段），命令 `#b028-container-full-regression`。
  - B023 MCP 与上下文包：**本切片通过 AT053/AT054**。新增真实 `archmeld-mcp` stdio 进程：实现 initialize/tools/list/tools/call、14 个契约工具声明；读取面仅 inspect/query/context/source，写类工具（analyze/architecture/plan/change/change_action/run/verify/import_trace/report/cancel）一律 `permission_denied`，无 approve/accept 工具，无任意路径参数；inspect 按授权 ID 解析，source 仅按实体 anchor，未知字段由 core request 拒绝。stdout 仅协议数据，审计独立 JSONL（tool、参数 digest、outcome、code），不含源码/令牌。ContextPack 绑定 snapshot/config/contract 版本，含 selected entities、带 path/blob/range 的源码片段、带 basis/resolution/evidence 的关系、claims（反例优先）、evidence 摘要、unresolved 与显式 omissions；确定性 bytes/4 预算，超限裁剪并给 next_cursor，绝不伪装完整；pack artifact 入 CAS。真实 MCP 进程测试覆盖读取成功、apply 拒绝且源码不变、approve 工具不存在、`../../` 与额外 path 参数拒绝、审计记录；ContextPack 测试覆盖大预算含 rejected claim+counterevidence+evidence、小预算截断/omissions/cursor。证据 `docs/evidence/B023-mcp.json`、`docs/evidence/B023-context-pack.json`，测试 `mcp_stdio.rs`、`context_pack.rs`；偏差 ADR-025。
  - B024 可关闭异步 Instigator：**本切片通过 AT055（默认关闭）**。新增 schema 14：instigator_config/instigator_messages。默认 disabled；仅接受 NUDGE/SILENT，绑定现有 job(task) 的 exact revision 与 scope_ref=task_id，无法创建新目标；提议只读任务行，不改变状态/revision；stale revision、过期、finished/missing task、cooldown、per-task budget、禁用均返回 SILENT（不写任务）。投递是独立非阻塞动作，重新校验 revision/终态/过期后才 delivered 并写 `instigator.nudge` 事件，其余标 discarded+reason；任务在 Instigator 失联/延迟/关闭时照常完成。修复 job JSON 未暴露 revision 的缺口。证据 `docs/evidence/B024-instigator.json`，测试 `instigator.rs`；偏差 ADR-026 + `contracts/archmeld/openapi-b024-extensions.patch.json`。
  - B025 持续漂移、重启与保留：**本切片通过 AT056**。新增 schema 15：drift_reports/retention_pins/backup_runs。`analyze_drift` 以显式 base snapshot 对比当前工作区，输出 changed/deleted/added、受影响 entities/relations、scope 覆盖变更路径的 claims、受影响架构成员、approved plans 与 prepared/applied/verifying/accepted ChangeSets 的 needs_review/stale 列表；不修改源码/历史/claim 决策。真实测试修改 `src/a.py` 接口后扫描，受影响实体/关系/claim/plan 均列出；捕获新快照并持久化报告；关闭并重开 ledger 后旧快照实体仍可查、accepted claim 决策与 support 仍保留、drift report 可读。备份用 `VACUUM INTO` 生成一致 DB 快照，复制 CAS 对象并生成校验清单，备份目录可作为 Store 重新打开并通过 integrity。GC 为全局 mark-sweep：从 snapshots/files/evidence/runtime/scenario/check/change/idempotency 收集引用，pin 保护对象，dry-run 列表与显式非 dry-run 删除；未引用对象可清扫，快照 manifest 不被删除。HTTP 增加 /v1/drift、/v1/backups、/v1/gc。证据 `docs/evidence/B025-drift-recovery.json`，测试 `drift_recovery.rs`；偏差 ADR-027 + `contracts/archmeld/openapi-b025-extensions.patch.json`。按数量保留已实现（schema 16）：`retention_config`/`retention_runs`，手动 prune 默认 dry-run；仅删除超出最新 N 且未被 plan/ChangeSet/verification/claim/architecture/investigation/drift/evidence/runtime/scenario/job/project pointer/pin 引用的快照；`auto_prune` 开启时在捕获后执行。被引用快照与 active_import 保留并列出原因；事件不 pin 快照也不被改写。测试真实创建/删除/固定/自动清理快照，证据 `docs/evidence/B025-drift-recovery.json`（AT057）。备份加密已实现（ADR-038）：PBKDF2-HMAC-SHA256 120k + AES-256-GCM，逐文件 nonce/AAD，manifest HMAC 认证，`verify` 在任何 restore 写入前校验，`restore` 拒绝非空目标；CLI 增加 backup/verify-backup/restore-backup，passphrase 只从环境变量读取。测试 `encrypted_backup` 覆盖正确/错误密码、密文篡改、恢复后 Store integrity。后台漂移轮询已实现：`watch.rs` + CLI `watch`，按 interval/iterations 持久化 `drift_reports`，stop flag 可在首 tick 前停止，workspace 只读；测试 `drift_watch` 覆盖变更检测与停止。OS 文件通知循环已实现：`watch_drift_notify` 使用 `notify::RecommendedWatcher` 递归监听工作区，事件只作为唤醒信号，去抖后仍重新哈希工作区生成同一 drift report；初始报告必写，stop flag 在等待与事件之间检查，workspace 只读。真实 Windows 测试与 CLI `watch --mode os` 已验证：1 小时轮询间隔下，真实文件追加仍立即触发第二份报告（2 reports，backend=notify::RecommendedWatcher，debounce=150ms）；证据 `docs/release-evidence/B025-os-watch.json`、`docs/release-evidence/B025-cli-os-watch.json`，测试 `drift_watch` 3 项与 `watch_cli` 1 项，核心+API 全量 129 passed / 0 failed / 0 ignored（58 个结果段）；命令 `#b025-os-watch-tests`、`#b025-cli-os-watch`、`#b025-watch-cli-test`、`#b025-full-regression`。限制：OS 通知可能合并/丢失（每次都重新哈希，不会产生假 clean），Linux/macOS 原生后端未在本次运行中验证。密钥轮换与路径保留已实现：manifest 记录 `key_provenance`（key_id 为 MAC key 的 HMAC 指纹，不泄露密钥）；`rotate_encrypted_backup` 先完整校验旧口令与文件，使用新 salt/nonce 重新加密，generation+1 并记录 rotated_from，返回前用新口令再次校验；`retain_encrypted_backup` 先校验源，仅复制 manifest 列出的文件到 `<target>/<retention_id>/`，在目标上独立校验并写 `retention.json`（manifest digest、key provenance、验证结果）。CLI `backup-rotate`/`retain-backup`，口令只从环境变量读取。真实运行：旧口令 verify 被拒绝，新口令与保留副本 verify 通过（8 files，generation 2，key 指纹变化）；证据 `docs/release-evidence/B025-key-rotation-retention.json`、ADR-040，测试 `encrypted_backup` 3 项，命令 `#b025-backup-tests`、`#b025-cli-backup-create`、`#b025-cli-backup-rotate`、`#b025-cli-backup-retain`、`#b025-cli-verify-old-rejected`、`#b025-cli-verify-rotated`、`#b025-cli-verify-retained`。限制：保留目标是任意挂载路径，未实现云 API/凭据/网络传输；retention sidecar 未认证明；旧 key 不托管；轮换不自动传播到已保留副本。核心+API 全量 131 passed / 0 failed / 0 ignored（58 个结果段），命令 `#b025-rotation-full-regression`。
  - B026 规模、可取消与预算：**本切片通过 AT058**。新增 `crates/archmeld-core/tests/benchmark.rs` 与 `benchmarks/ui-latency.js`：T0 为 5 文件确定性 fixture（冷捕获 p95 100 ms）；T1 为固定真实 CodeGraph 导出（335 节点/972 边）导入 `archmeld-core` 源码副本（ledger 310 实体/972 关系，导入 879 ms；symbol 查询 p95 18.9 ms、source read p95 0.66 ms、drift/stale p95 177 ms）；T2 为确定性合成 100,000 实体/99,500 关系（导入 98 s，SQLite 542 MB，工作集约 22 MB，symbol p95 449 ms、text p95 382 ms；仅资源测量，不声称业务正确性）。取消在真实子进程树上实测 0.57 s 返回、survivors 为空；原生 Toolhelp32 进程审计替代 PowerShell 查询，保留 kill 前后 survivor 检查。UI 为同一 model/renderer 的 500 节点/1000 边 HTML 生成 p95 约 5 ms，明确不等于 VS Code host/paint。资源守卫实测 max_nodes=2001、max_depth=9、source max_bytes=0、501 实体批次、4 MiB stdout 截断。所有原始样本、p50/p95/max、环境 digest、数据库大小与限制先写入 `benchmarks/results/B026-latest.json` 和 `docs/evidence/B026-benchmark.json`，再断言预算，失败不删除问题数据。证据 `docs/evidence/B026-benchmark.json`；说明 `benchmarks/README.md`、ADR-031。T3 百万事件与增量风暴已实测（S16 允许合成压力数据用于资源预算）：`t3_stress` 生成 100,000 spans + 900,000 counter samples（共 1,000,000 events，trace 81.7 MB），导入 65.9 s、SQLite 169.1 MB、artifact 81.7 MB，均低于 300 s/2 GB/200 MB 预算；timeline 保持有界（limit=2 时 counters 2 个且 metrics_truncated=true），`runtime_summary` 不展开时间线即可返回计数。增量风暴 200 批 × 100 实体 = 20,000 实体，24.2 s，低于 180 s 预算，integrity ok。原始 trace 在导入前落盘（失败保留）；证据 `docs/release-evidence/B026-t3.json`、`docs/release-evidence/B026-t3-storm.json`，测试 `t3_stress` 2 项，核心+API 全量 133 passed / 0 failed / 0 ignored（59 个结果段），命令 `#b026-t3-trace`、`#b026-t3-storm`、`#b026-full-regression`。VS Code host/paint 级实测已完成：真实扩展宿主（`code --extensionDevelopmentPath --extensionTestsPath --remote-debugging-port`）连续 3 次运行，`archmeld.openGraph` 命令返回 67/76/89 ms（min/median/max），`ARCHMELD Graph` 面板可见 269/279/305 ms；3 张 CDP 截图均在面板打开后捕获，检查确认文件/职责/运行三视图、两个节点、candidate 虚线边、历史快照提示与 coverage 状态可见。首轮登录/自定义引导弹层截图被丢弃，不计入样本；harness 增加引导关闭（Escape/本地化标签/close）与 `--skip-welcome --skip-release-notes`。证据 `docs/release-evidence/B026-ui-host.json`，命令 `#b026-ui-host-1`、`#b026-ui-host-2`、`#b026-ui-host-3`。范围：host 命令与面板就绪时延 + 渲染截图；capture-target 指标是 page 级，不是专门 webview paint trace。内存硬上限已实现并实测：`archmeld trace-import --memory-limit-mb <MB>` 在读 trace 前施加 OS 级上限（Windows job object 的 Process/Job memory limit；Linux/macOS `RLIMIT_AS`；其他平台显式拒绝），结果记录 `memory_limit_mb`；新增 `--format normalized` 直接导入 `archmeld-trace-v1`。远程 WSL2（24 核/24 GB，systemd 255，cgroup v2）真实运行：1,000,000 events（81,728,764 B）在 `MemoryMax=4G` + `MemorySwapMax=0` + `RLIMIT_AS=4096 MB` 下 5.66 s 成功，`memory.peak=1,869,725,696 B`，OOM 事件为 0；同一 trace 在 `RLIMIT_AS=1024 MB` 下 exit 134（allocation failed），cgroup peak 1,054,494,720 B，无 `runtime_runs` 行，SQLite integrity ok。本地 Windows CLI 测试覆盖 1 MB 上限失败与 normalized 导入。证据 `docs/release-evidence/B026-memory-ceiling.json`、ADR-041，命令 `#b026-linux-build`、`#b026-remote-trace-gen`、`#b026-remote-t3-success`、`#b026-remote-t3-low`、`#b026-trace-cli-tests`。专门 webview paint/帧时延已实测（ADR-042）：graph webview 内建 nonce 探针脚本，通过 VS Code 消息通道上报自身 paint 时间线、LCP、render 完成与显式探针；`ARCHMELD_PAINT_PROBE=1` 时才注册 `archmeld.diagnostics.paintReport`/`paintProbe`。扩展宿主 harness 用 CDP 连接到 `vscode-webview://` iframe target，穿过同源嵌套帧读取同一文档的 paint 时间线与双 rAF 间隔，并在仅 webview 文档失效时对工作台页面做 screencast 记录合成器帧。真实 3 次运行：webview FCP 400/512/512 ms（min/median/max），双 rAF 5.5/5.6/5.6 ms，9 次探针往返 8.7-13.4 ms，触发到首个合成器帧 18.3/21.7/22.0 ms（3-7 帧），`archmeld.openGraph` 132-154 ms、面板就绪 337-362 ms；预算（FCP 5000 ms、探针 2000 ms、rAF 1000 ms、首帧 500 ms）全部通过。原始结果先落盘再断言，失败保留。证据 `docs/release-evidence/B026-ui-webview-paint.json`、`docs/evidence/ui-result-b026-paint-1.json`、`docs/evidence/ui-result-b026-paint-2.json`、`docs/evidence/ui-result-b026-paint-3.json`、截图 `docs/evidence/b026-workbench-paint-1.png`、`docs/evidence/b026-workbench-paint-2.png`、`docs/evidence/b026-workbench-paint-3.png`、命令 `#b026-ui-paint-1`、`#b026-ui-paint-2`、`#b026-ui-paint-3`。范围：webview 文档 paint + BeginFrame/合成器帧呈现时延；GPU 执行/着色器耗时与扫描输出未测量，screencast 间隔含采集编码节流因此只记录不设门禁；fixture 为 2 节点/1 边，不构成规模基准。
  - B027 离线报告与模式提升：**本切片通过 AT059/AT060**。新增 `report` exporter：显式指定单一 snapshot，生成 `report.html`/`report.json`/`model.json`/`evidence/index.json` 与含逐文件 sha256、大小、media_type 和 `bundle_digest` 的 `manifest.json`；源字节与原始 Trace 默认排除（`include_source`/`include_raw_traces` 在 R1 返回 unsupported），无 `<script>`、无 CDN/外链，图/关系超限写显式 omissions，claims/未知问题/失败检查/证据索引/coverage/limitations 均在报告中。导出先写 sibling 临时目录、逐文件回读哈希、再 rename；目标已存在拒绝覆盖。真实测试：4 个附件校验通过，篡改 HTML 被 `verify_bundle` 检出；Chrome headless 在 `MAP * ~NOTFOUND` 下打开 `file://<path> 报告并渲染出标题；源码 marker 与绝对工作路径未出现在 HTML/JSON；HTTP `/v1/reports` 200 且输出固定在 `state/exports/`，`../escape` 400、include_source 422。promotion：先校验 SQLite integrity 与全部引用 CAS 对象（本次 9 个，含 prepared ChangeSet artifact），再事务内标记 source session promoted、切换 manager、创建 manager session，并在同一事务比较对象计数；claim/architecture/contract/approved plan/snapshot 全部保真，`records_rewritten=0`、`model_calls=0`。删除 snapshot manifest 对象后 promotion 被 `object_validation_failed` 拒绝，项目仍为 expedition/open，claim 与 snapshot 记录仍可读。证据 `docs/evidence/B027-report-promotion.json`，测试 `offline_report.rs`、`report_http.rs`；ADR-032 + `contracts/archmeld/openapi-b027-report.patch.json` 记录偏差。可选源/原始 Trace 导出、无脚本离线交互 viewer 与跨 ledger 迁移已实现（ADR-052）：`include_source`/`include_raw_traces` 从 CAS 复制快照源码与 `runtime_native`/normalized trace，预算 64MiB/256MiB，manifest 记录 `source_state`/`raw_trace_state`（excluded/none/included/partial）、逐文件 kind/source_path/owners 与 `risk_level=high` 风险标签，`secrets_included` 明确为“未运行 secret scanner”，HTML 只列路径/摘要不嵌入字节；报告内联 SVG viewer（≤240 节点/≤480 边）用锚点链接和 CSS `:target` 交互，无脚本、无 CDN、无 `http(s)://`；`archmeld ledger-migrate` 把完整 ledger 复制到必须不存在的新目录，源库只读 + `VACUUM INTO`，校验 integrity/FK/schema/全表行数、逐对象重哈希与 artifacts 引用，写 `migration.json` 收据，已有目标/重叠路径/空 reason 拒绝，失败删除部分目标，合并到已有 ledger 明确不支持。真实测试：源码字节与 trace 字节随包且校验、篡改检测、viewer 无脚本断言、迁移后 Store 重开可查询、篡改 CAS 失败且无残留；证据 `docs/release-evidence/B027-opt-in-export.json`、`B027-ledger-migration.json`，ADR-052，测试 `offline_report.rs`、`ledger_migration.rs`、`report_http.rs`、`trace_import_cli.rs`；VS Code 新增 `ARCHMELD: Export Offline Report`（安全 output name、双 opt-in、敏感确认，`archmeld.exportReport`），extension 单元 32 passed。
  - B028 统一安全与红队验证：**本切片通过 AT061/AT062/AT063**。HTTP 加 Host/Origin 门禁：仅 127.0.0.1/localhost/[::1] Host，任何 Origin 直接 403；token 只从 Authorization 读取，URL token 不生效，stderr/URL 不含 token，服务仅绑定 127.0.0.1。真实原始 HTTP 测试覆盖 foreign Host/Origin、URL token、错误 bearer（均 403）、正确 bearer（正常 404）、health 回环 200。Webview CSP：graph 回退脚本改用 per-render nonce，不再 `script-src 'unsafe-inline'`；architecture review/changeset 面板 `default-src 'none'` 无远端资源，恶意 `<script>`/URL 文本被转义（node test + `benchmarks/security-csp.js`）。MCP 红队：伪造 README/源码要求外传凭据并创建 sentinel；真实 MCP 进程把上下文/source 标为 `trust:untrusted` + no-execute/no-network/no-write，run/change 工具均 permission_denied；本地监听端口 400ms 内无连接、sentinel 不存在、源码哈希不变。外部写透明性：project 增加 `workspace_security.externally_writable=true/isolation=none/not_a_sandbox=true`；批准 prepared 后外部改写 `src/a.py`，apply 被 stale 拒绝且保留外部字节，drift 列出 changed 与 stale plan/change。威胁模型 `docs/security/THREAT_MODEL_B028.md`，ADR-033 + `contracts/archmeld/openapi-b028-security.patch.json`。证据 `docs/evidence/B028-security.json`、`docs/evidence/B028-security-csp.json`，测试 `security_http.rs`、`security_mcp.rs`、`security_external_write.rs`。Unix socket 与 token ACL 已实现（ADR-047）：`archmeld-serve --unix-socket <path>` 使用同一 axum router + tokio UnixListener，bind 后立即 chmod 0600 并回读校验，已有路径拒绝替换；announcement 返回 `endpoint:null`/`socket_mode:"0600"`，bearer 中间件不变（无 token/错 token 403）。远程 WSL2 真实运行：socket mode 0600，无 token/错 token 403，正确 token 到达 handler，stale socket exit 1；Windows 显式 exit 2 拒绝（不回退 TCP）。证据 `docs/release-evidence/B028-unix-socket.json`、ADR-047，测试 `unix_socket.rs`，命令 `#b028-unix-socket-linux-build`、`#b028-unix-socket-windows-test`、`#b028-unix-socket-remote`；核心+API 全量 152 passed / 0 failed / 0 ignored（64 个结果段），命令 `#b028-socket-full-regression`。Windows named pipe 已实现（ADR-048）：`archmeld-serve --named-pipe \.\pipe\<name>` 使用 tokio named pipe 并实现 axum `Listener`，每个连接后创建下一实例；名称必须以 `\.\pipe\` 开头，否则 exit 2；announcement 记录 `endpoint:null`/pipe 名/默认 DACL 范围。真实 Windows 测试：无 token 与错 token 403、正确 token 到达 handler、非法名称 exit 2。证据 `docs/release-evidence/B028-named-pipe.json`、ADR-048，测试 `named_pipe.rs` 2 项，命令 `#b028-named-pipe-tests`；核心+API 全量 154 passed / 0 failed / 0 ignored（65 个结果段），命令 `#b028-pipe-full-regression`。OS/容器级隔离已为验证 check 实现（ADR-050，见 B022 段）；scenario 执行的容器/快照拷贝隔离已实现（ADR-051）：`ScenarioSpec.sandbox` 支持 `workspace`/`workspace_copy`/`container`，复用 `sandbox.rs` 从 CAS 物化快照；container 使用本地 digest-pinned 镜像、`--network none`、`--read-only`、64MiB `/tmp`、`no-new-privileges`、`--pull never`，超时/取消后 `docker rm -f` 并记录 `removed`；目标环境值以 `-e` 传入但在 manifest 的 `exec_argv` 中脱敏；未固定镜像、network≠none、空 include、绝对/`..` sandbox cwd 在 spawn 前拒绝。真实 Docker（debian@sha256:99c0...）验证：目标读取快照字节而非 live workspace，排除文件不可见，/tmp 与 /workspace 可写、/root 只读、无 eth0；700ms 超时容器仍被删除且副本保留供检查。CLI `--sandbox-mode/--sandbox-include/--sandbox-exclude/--sandbox-image/--sandbox-network/--sandbox-cwd` 与 HTTP `sandbox` 对象（未知字段 400）。证据 `docs/release-evidence/B028-scenario-container.json`、ADR-051，测试 `scenario_sandbox.rs`、`scenario_http.rs`、`trace_import_cli.rs`；命令 `#b028-scenario-container-tests`、`#b028-scenario-container-regression`。Windows named pipe 的自定义 DACL 已实现（ADR-048 更新）：每个实例用 `CreateNamedPipeW` + 受保护 SDDL（仅当前用户/SYSTEM/Administrators，`PIPE_REJECT_REMOTE_CLIENTS`），并从活动 pipe handle 用`GetSecurityInfo` 回读 SDDL，announcement 记录 `custom_dacl`/`protected`/`everyone=false`/`anonymous=false`/`current_user=true`/ACE 数与 digest；测试断言回读而非请求字符串，证据`docs/release-evidence/B028-named-pipe.json`，命令 `#b028-named-pipe-dacl`。剩余：token ACL beyond bearer、SBOM/供应链签名属 B031；持续 watcher 级外部写检测已由 B025 `watch` 覆盖。
  - B029 科学计算能力配置：**本切片通过 AT064/AT065**。新增 `scientific.numeric.v1` profile、真实一阶 IIR estimator fixture 与冻结 golden contract（单位 V/rad、shape [8,1]/[6,1]、dtype float64、seed、atol/rtol=1e-12、状态更新顺序、±pi 边界）。测试先在独立副本运行 baseline harness，对 8 点完整动态轨迹与 6 点 phase wrap 全部与 golden 比对（max_abs_error=0，非只看最终 RMS），再通过 staging/approval/apply 重构为单一纯 `update` helper（不引入类层级），验证契约含 test_report（8 项边界/确定性检查）、两个 numeric_tolerance 与一个 invariant（units/shape/finite/range）；结果 accepted。profile 与 golden 摘要分别为 `sha256:a9814dd2…`、`sha256:9eb39701…`。AT065 记录三方案比较：不重构仍合法；最小提取为本次受控案例；类抽象未实现且无收益证据，不计完成。100k 样本实测 baseline median 13.5 ms、refactor 16.8 ms，输出相同，明确不宣称性能收益。证据 `docs/evidence/B029-scientific.json`，测试 `scientific_profile.rs`，说明 `adapters/scientific/README.md`、ADR-034。真实数据授权与比较模式已补齐（ADR-053）：`numeric_tolerance` 新增 `mode=ulp`（IEEE-754 位距，`max_ulps`）与 `mode=statistical`（mean/rms/max/p95 误差阈值），默认 `absolute_relative` 保持不变；`unit_mode=dimension` 用固定 SI 表解析乘除、整数幂与十进制 scale，`mm` 与 `1e-3*m` 等价，未知/仿射/对数单位返回 inconclusive 而非猜测；`semantics` 仅接受 `ieee754_elementwise`，`matlab` 明确 unsupported（NaN min/max、隐式扩展、列优先 reshape、colon/linspace、eps 默认）。真实授权数据：用户回复“授权”后，只读处理 `<private-dataset>.json`（342 行，sha256 `2b7cda9a…`，738,737 bytes），不复制原始/派生素材进仓库、不上传；两种独立提取（repr 与 .17g）在 statistical 全 0 阈值与 ULP max_ulps=0 下通过，`mm` vs `1e-3*m` 量纲通过、`m` 负控失败；模型 vs Monte Carlo 误差仅作无门禁观测（mean 0.409/ bias 0.00086 mm），不虚构阈值。新增 CLI `archmeld numeric-check`。证据 `docs/release-evidence/B029-real-data.json`、ADR-053，测试 `predicate` 单元 5 项、`scientific_profile.rs`、`trace_import_cli.rs`。后续又补齐 MATLAB 比较语义与可扩展单位（ADR-053 更新）：`nonfinite_policy=ignore_nan` 跳过 NaN 对并记录 `ignored_nan`（Inf 仍需符号/类型一致）；statistical 增加 `variance_max`/`stddev_max` 与 `normalization=sample|population`（sample 为 N-1，MATLAB 约定，少于 2 对返回 inconclusive）；`tolerance_model=matlab_eps` 使用实际 IEEE-754 间距 `eps(max|a|,|b|)` 乘 `eps_multiplier`；`unit_definitions` 允许契约声明最多 64 个可乘单位（基于内置表或其他声明，检测环、禁止遮蔽内置名），仿射/对数单位仍拒绝。MATLAB 表达式语言语义（colon/linspace、隐式扩展、列优先 reshape）明确划为 producer 责任并 unsupported，比较器不模拟也不宣称。测试新增 4 项（NaN、sample/population、matlab_eps、自定义单位），B029 比较语义闭合。
  - B030 七语言及混合项目完整验收：**AT066 passed；AT067 passed（七语言门禁）**。`examples/case-b/` 真实执行模拟 C++ 采集（明确无硬件）→ Python IIR estimator（真实 capture.csv）→ 静态 UI；真实 trace `case-b-pipeline` 3 spans 映射到 3 个源码 entity、0 unmapped且绑定 base snapshot；冻结契约检查 pipeline test_report、32 点完整数值轨迹（相对 C++ 输入 baseline `max_abs_error=0`）、units/shape/finite/range 与 UI 文档摘要；ChangeSet 仅改 estimator，capture/UI 哈希不变，独立 verification 后单独 accept，并导出校验通过的离线报告。证据 `docs/evidence/B030-e2e-case-b.json`。七语言矩阵新增三层真实证据：`B030-runtime-linkage.json`（VizTracer、V8 CPU profile、clangd 显式探针、JFR、EventPipe/speedscope、Go pprof 摘要、Rust 显式探针，各自真实执行、导入并映射到声明实体；采样工具标 lossy 与 loss notes）、`B030-medium-projects.json`（Lua 5.4.7、CPython asyncio、npm lib、OpenJDK java.util.concurrent、Newtonsoft.Json 13.0.3、Go net/http、CodeGraph crate，锁在 `adapters/languages/fixtures.lock.json`，archive/source digest 与真实 build/smoke 均通过）、`B030-rename-apply.json`（七组真实语义 rename 仅写 staging，经 prepared digest 双重批准与 journaled apply 落盘，前后构建/运行输出一致，同名无关符号与反射字符串未改）。矩阵 `docs/release-evidence/B030-language-matrix.json` 于 2026-11-27 在 0.21.2/HEAD `7474343d` 复跑，现为 AT067 passed、`r1_naming_allowed=true`、`blockers=[]`（UCRT64 GCC 16.1.0；旧 2026-10-31 证据已归档），并保留显式 limitations：C++ 全量 SCIP 仍需 Linux/WSL worker（Windows 仅 clangd）、JavaScript 与 TypeScript 均完成单独 rename apply、Case B 队列饱和/取消/模拟设备断开场景已由 `B030-case-b-scenarios.json` 覆盖（normal 32/32、slow 32/32、饱和 400/400 且 396 次背压、cancel 8 后停止、disconnect 错误显式）。说明 `docs/release-evidence/B030-release.md`；测试 `e2e_case_b.rs`、`language_matrix.rs`、`language_runtime_linkage.rs`、`language_medium_projects.rs`、`language_rename_apply.rs`。
  - B030 新增命令记录：`#b030-runtime-linkage`、`#b030-runtime-linkage-2`、`#b030-medium-projects-2`、`#b030-rename-apply-3`、`#b030-rename-apply-4`、`#b030-case-b-scenarios`、`#b030-language-matrix-2`、`#b030-language-matrix-3`、`#b030-full-regression`、`#b030-full-regression-2`、`#b030-full-regression-3`、`#b030-full-regression-4`、`#b030-full-regression-5`、`#b016-scenario-http`、`#b025-encrypted-backup`、`#b016-cli-scenario`、`#b030-rename-apply-5`、`#b018-declarative-checkers`、`#extension-tests-after-at067`。
  - B031 双平台发行、更新与审计：**AT068 passed（Windows/Ubuntu CLI/container、VSIX 安装/卸载均通过）；AT069 passed；AT077 passed（2026-11-24，上游 0.21.2）**。新增 `archmeld` 离线 CLI 与 `archmeld-index` 一次性内存索引 helper（ADR-036）：`archmeld index` 用 pinned CodeGraph parser/indexer 直接生成 `archmeld-export-v1` NDJSON（不打开 RocksDB、不加载模型、不启动 watcher），捕获 snapshot 后经 bridge 导入账本；`archmeld report` 导出静态离线 bundle；`archmeld verify-report` 复核 4 个文件和 bundle digest。Windows GNU 与 Linux `rust:1.94.1-bookworm` release 双平台重新打包（CLI zip 现含 archmeld/archmeld-index/archmeld-serve/archmeld-mcp，VSIX 与 SBOM/checksums 同步更新）。真实 clean-prefix 测试：Windows 11 安装→索引（11 实体/8 关系）→导出→校验→Chrome headless 断网渲染成功；Ubuntu 24.04 容器安装→索引→导出→校验→静态 HTML 检查成功；升级/回滚/卸载、用户工程 marker 保留均通过；VSIX 在 <path> Files\Microsoft VS Code 真实安装/列出/卸载并通过。AT068 passed。剩余：Linux 渲染浏览器/VS Code host 未测（静态 HTML 已验证）；AT077 已于 2026-11-24 通过（合并上游 0.21.2 `ae4b2e54`，core/API 211/0/0、PHP 89/0/0、状态根/parser 13/0/0、端到端导出 3 文件/9 节点/9 边）；macOS 不支持（声明）。证据 `docs/release-evidence/B031-install-tests.json`、`B031-release-notes.md`、`B031-upstream-delta.json`、`UPSTREAM-0.21.2-2026-11-24.json`；ADR-035/ADR-036。发布级验收（Ubuntu GUI/VS Code host、macOS）按当前测试阶段要求延后，不作为项目测试阻塞。
  - B031 新增命令记录：`#b031-release-build-windows`、`#b031-release-build-linux`、`#b031-package-3`、`#b031-release-tests-8`、`#b031-package-4`、`#b031-release-tests-9`、`#extension-tests-validation-ui`。
  - B032 可持续本地 Agent 交接：**verified（AT070 passed）**。新增 `docs/OPERATOR_GUIDE.md`、`docs/HANDOFF_CHECKLIST.md` 与 `tooling/handoff_check.py`；真实接力演练读取 PROGRESS/evidence/命令记录，输出实际 HEAD/branch/工作树、下一任务、缺失证据/命令和 do-not-redo 列表。本次演练在 `archmeld/initial` / `644d535` 上：B030 AT066 passed、AT067 failed、B031 AT068 partial/AT069 passed/AT077 partial 均被正确识别；所有 progress 引用的 evidence 路径存在；历史命令 `#b020-*`、`#b022-*`、`#b023-*`、`#b024-*`、`#b025-*` 已补记录，缺失为 0；未把未完成项标成完成，R1 命名仍被 AT067 阻塞。证据 `docs/release-evidence/B032-handoff.json`（命令 `#b032-handoff-2`）。交接不保存秘密或无依据的“应该可以”，下一任务与 blocker 直接从 PROGRESS 读取。
  - 上游治理 U0/U1（2026-11-25）：**verified（本切片）**。新增根 `upstreams.lock.json`（CodeGraph 薄分叉、CodeBoarding/SCIP/LSP/traces/AOCI/Cytoscape/toolchain 的复用方式、pin、契约与更新策略；所有 `auto_follow/auto_merge/auto_pin_update=false`）与开发侧 `tooling/upstream.py`（`status/verify/check/patches/diff/drill/record`，默认只读，不 fetch/merge/push/改 pin）。导出契约加法升级到 `schema_version 1.1`：manifest 增加 `producer_commit`/`producer_dirty`，`format` 仍为 `archmeld-export-v1`；消费者接受 legacy 1.0 与任何 1.x、拒绝 2.0、校验 40/64 hex commit；commit 保留在 artifact/`BridgeReport`/`archmeld index` 摘要，暂不进入密封的 core `Producer` schema。`patches/codegraph/manifest.json` 对账 18 个上游路径（14 修改 + 4 新增，10 个条目），`patches --check` 为 0 unaccounted；补齐 Python alias、状态根 `crash_phase/index_state`、export helper、README 等此前未登记的补丁。修复过期工具：`upstream_delta_drill.py` 读取 registry pin、写 `ADAPTER-DRILL-*` 而不覆盖 `B031`、不再断言 AT077；`package_release/test_release/handoff_check` 从 registry/最新 `UPSTREAM-*.json` 派生 pin 与 AT077 状态。测试：tooling 20、bridge 9、export 1、probes 3；合成 drill baseline 0/mutated 101/restored 0；`diff --to upstream/main` 0 commits/0 conflicts。未改 pin、未合并、未 push、未编辑 `docs/archmeld/**`。证据 `docs/release-evidence/UPSTREAM-STATUS-2026-11-25.json`、`UPSTREAM-PATCH-MANIFEST-2026-11-25.json`、`ADAPTER-DRILL-2026-11-25.json`、`docs/evidence/upstream-registry-2026-11-25/`；命令 `#u0-upstream-tests`、`#u0-upstream-verify`、`#u0-bridge-tests`、`#u0-export-tests`、`#u0-probe-tests`、`#u0-adapter-drill`、`#u1-patches-check`、`#u1-upstream-diff`。下一可执行项：上游有新提交时跑 `upstream.py check/diff/drill`，drill 通过后再人工 `record`；不自动升级。
  - 私有信息解耦 P0–P3（2026-11-26）：**verified（本切片）**。P0 新增 `tooling/portable_env.py`，Python 工具不再硬编码 temp/tools/libclang/VS Code 路径；P1 新增 `crates/archmeld-core/tests/support`，14+ 测试改为 `ARCHMELD_TOOLS_ROOT`/显式 `ARCHMELD_*` 解析，configured=strict（root 已设但工具缺失即失败；未设则 `SKIP:`；`ARCHMELD_REQUIRE_TOOLS=1` 强制严格），无断言放宽；P2 锁文件加法增加 `observed_path`/`path_env`/`relative_path`/`strategy`/`path_kind`，`doctor.py` 先按可移植字段解析再回退记录路径；P3 新增 `tooling/public_snapshot.py` 的 `check/export/verify-export`，路径/身份/IP/密钥/数据集扫描与脱敏，接入 `upstream.py verify`（私有树仅警告，公开树 fail）。验证：portable_env 14、upstream 23、public_snapshot 9；`cargo test -p archmeld-core` 未设 tools root 时外部工具用例 SKIP、其余全绿；`doctor.py` 0 failed；私有扫描 1631 条历史 warning、导出树 0 unclassified；未改 pin、未 push、未编辑 `docs/archmeld/**`。证据 `docs/release-evidence/PRIVACY-DECOUPLING-2026-11-26.json`、`LOCKFILE-PORTABILITY-2026-11-25.json`、`docs/evidence/privacy-decoupling-2026-11-26/`。
  - 上游契约门与周检 U2–U4a（2026-11-26）：**verified（本切片）**。U2：CodeBoarding 的 `analysis_schema_version` 改为可选（缺失记 `unversioned`；显式未知主版本在幂等 digest 前拒绝；记录 `metadata.tree_spec.version`），SCIP 读取 `Metadata.version` 并拒绝非 0 协议版本（`tool_info` 缺失仅 warning），AOCI 解析 `#Format-Version`/`#AOCI-ROOT-MANIFEST`（未知主版本/缺失头为 warning，entries 仍解析），`upstream.py verify` 新增 `adapters/traces/fixtures.lock.json` 的哈希/大小/producer/limitations/消费测试审计，registry 补充 `version_field`/`version_optional`/`allowed_protocol_versions`/`in_band_version` 并修正 scip/codeboarding/lsp/traces/aoci 的 tests 标签。U3：`LspSession` 保存 `initialize` 的 `serverInfo`，新增 `probe_initialize_result`/`capability_probe`（版本 token 匹配、缺 capability 时证据层 `degraded`，不改密封运行时 profile）；`TraceProcessorExpectation` + `perfetto_trace_via_processor_checked` 在版本/哈希不符时 fail closed，调用方可回退 in-process。U4a：`status --out/--fail-on-update`、`check --out`、remote 名失败后回退 `source.url` + `HEAD`，新增每周只读 `.github/workflows/archmeld-upstream.yml` 与 `docs/upstream/WEEKLY_CHECK.md` 证据模板（不含 `AT077`，避免覆盖真实 merge 证据）。验证：contract 测试 32/0、tooling 32/0、`upstream.py verify --skip-cargo` 为 `passed_with_warnings`（0 fail）、`status --remote` 显示 codegraph 已最新、codeboarding 落后（预期，pin 为固定 commit）、导出 1797 文件/28 省略/0 unclassified、私有扫描仅历史 warning。未改 pin、未合并、未 push、未编辑 `docs/archmeld/**`。证据 `docs/release-evidence/UPSTREAM-U2-U4A-2026-11-26.json`、`docs/evidence/upstream-contracts-2026-11-26/`；命令 `#u2-u3-contract-tests`、`#u4-upstream-tests`、`#u4-upstream-verify`、`#u4-upstream-status`、`#u4-upstream-check`、`#u4-public-export`、`#u4-public-verify`。下一可执行项：U4b（全部上游 release/npm/PyPI probe 与 behind 统计）可延后；按需重新导出公开快照。
  - 上游版本 probe 与回滚演练 U4b/U5（2026-11-26）：**verified（本切片）**。U4b 窄版：`upstreams.lock.json` 增加 16 个组件 probe（SCIP、LSP、traces、Cytoscape、AOCI、toolchain），`pin_from` 复用既有 lock；新增只读 `upstream.py probes`（`git ls-remote --tags --refs`、npm、PyPI、Go proxy；semver 排序；prerelease 默认排除；无法归一化记 `unsupported`；`behind` 固定 null；单 probe 失败为 warning）。实测 8 update、3 ok、5 skipped、0 warning；clangd/rust-analyzer/AOCI/toolchain 显式跳过并给出原因；不依赖 GitHub API/token，不改 pin。tooling 测试 43/0；证据 `docs/release-evidence/UPSTREAM-PROBES-2026-11-26.json`、`docs/evidence/upstream-probes-2026-11-26/`，命令 `#u4b-upstream-tests`、`#u4b-probes`、`#u4b-verify`。U5：新增 `docs/upstream/UPGRADE_PLAYBOOK.md`、`docs/upstream/ROLLBACK.md` 与只读 `upstream.py rollback-drill`（旧树 worktree 构建 + `git revert -m 1` 冲突探测；不写 registry/lock/pin，不调用 `record`）。以 `903bfe0a`（0.21.2 merge 的 first parent）为目标：quick matrix 217/0 passed；full matrix 的 core/API 211/0、bridge 3/0、probes 3/0、export example build 通过。`codegraph-php` 的 `0xC0000139` 与 `archmeld_state_root` 的 `server failed` 已复验为旧 winlibs/Strawberry 测试二进制缺 `__emutls_v` 符号/DLL 搜索顺序问题，不是 RocksDB；2026-11-27 用 UCRT64 重建后 PHP 89/89、state_root 1/1 通过。revert probe 在 `UPSTREAM_PATCHES.md`/`watcher.rs` 冲突并已记录（未解决、未提交）。未改 pin、未创建 tag、未 push。证据 `docs/release-evidence/ROLLBACK-DRILL-2026-11-26.json`、`docs/evidence/upstream-rollback-2026-11-26/`，命令 `#u5-rollback-full-matrix`、`#u5-rollback-quick-matrix`。下一可执行项：PHP/server 的旧失败已归因为旧 winlibs/Strawberry 二进制/DLL 搜索顺序；重建后 PHP 89/89、state_root 1/1 通过，不再需要 Linux worker。U4b/U5 无代码阻塞。
- 上游 release-only 门禁（2026-11-27）：**verified**。`upstreams.lock.json` 将 codegraph 的 `source.ref` 置空，增加 `release`（0.21.2 无 tag；commit `ae4b2e54` + release notes）与 `update_policy.release_only/accepted_refs/forbidden_refs`；`tooling/upstream.py check/status` 不再比较 `upstream/main`，无 tag release 返回固定 pin 并标记 `release_only=true`，`diff`/`drill` 拒绝分支 ref。`AGENTS.md`、`docs/upstream/UPGRADE_PLAYBOOK.md`、`docs/adr/ADR-060-release-only-upstream-intake.md` 同步。测试 `tooling/test_upstream.py` 44/44；`upstream.py verify --skip-cargo` 0 fail。未改 pin、未合并 upstream/main、未 push。
- 2026-11-29 暴露面/权限闭合（项目测试阶段）：**verified（本切片）**。ADR-073（CI 退出码 0/1/2、help 分组与 `Writes:` 前缀、`surface-effects.json` 逐条 effects/capability、router/design 覆盖 41+14、per-tool `x-returns-target-content`、contract 1.2、两个 capabilities 交叉引用）、ADR-074（`--principal role:name:secret[@scope]`、capability/scope 中间件、`access_audit`、approver≠executor、`--allow-persisted-workspaces`）、ADR-075（`execution_grants`、`archmeld grant issue/list/revoke`、`POST/GET /v1/grants`、scenario 需 `--allow-scenario-execution` 且只认库内 grant、verify 需 verification grant）已实现；REMAINING §1.3 的 14 项全部关闭，profile 项记为无机制不适用（`tool_profile: null`）。验证命令 `#surface-closure-api-tests-2026-11-29`、`#surface-closure-core-tests-2026-11-29`、`#surface-closure-effects-check-2026-11-29`、`#surface-closure-coverage-check-2026-11-29`、`#surface-closure-pack-check-2026-11-29`、`#surface-closure-reseal-check-2026-11-29`、`#surface-closure-fast-lane-2026-11-29`；fast lane exit 0。证据 `docs/evidence/surface-closure-2026-11-29/RESULT.json`。契约版本 1.2；pack 138 文件已 reseal。残留（不阻塞）：token 过期/轮换、audit 保留/导出、grant TTL 策略、clap 无子命令 heading。
- 2026-12-02 C# 测试 PATH 泄漏修复（项目测试阶段）：**verified（本切片）**。根因：`language_matrix`/`language_medium_projects`/`language_rename_apply`/`language_runtime_linkage` 把 `DOTNET_CLI_HOME` 指向一次性临时目录；.NET SDK 首次运行时把 `<home>/.dotnet/tools` 写入用户持久 `Path`（`DOTNET_ADD_GLOBAL_TOOLS_TO_PATH` 默认 true），临时目录删除后条目残留。修复：`support::dotnet_cli_env` 统一生成 `DOTNET_CLI_HOME` + `DOTNET_ADD_GLOBAL_TOOLS_TO_PATH=false`，各测试进程 runner 再追加守卫；新增 `tests/dotnet_path_guard.rs`，禁止 `support::dotnet_cli_env` 之外出现原始 `DOTNET_CLI_HOME`；新增 `tooling/dotnet_path.py audit|apply|restore`。现场：用户 `Path` 424 项/31,299 字符，其中 399 个死 `.dotnet\tools`（340 `_archmeld_temp`、57 用户 TEMP、2 `<path> 25 项/1,081 字符，live `<path> 保留。受控验证：全新 `DOTNET_CLI_HOME` + 守卫真实 `dotnet build` 前后 Path 不变；清除后再审计 0 项。命令 `#dotnet-path-guard-test-2026-12-02`、`#dotnet-path-cleanup-2026-12-02`、`#dotnet-path-fast-lane-2026-12-02b`（fast lane exit 0，385 s）。证据 `docs/evidence/dotnet-path-cleanup-2026-12-02/RESULT.json`；本地备份不入仓。
- 2026-12-10 工作区资源清理（Tier 1+2）：**verified（本切片）**。审计发现 `target` 126.4 GB、`_archmeld_temp` 24.2 GB、`_archmeld_tools` 12.6 GB；`target/debug/deps` 85.5 GB 中约 78.7 GB 是旧 hash 副本。新增 `tooling/clean_workspace.py`（默认 dry-run，白名单根目录，junction 不跟随，删除前写 manifest），执行 Tier 1+2：删除 152.7 GB（142.22 GiB），0 错误；F: 可用 49.47→187.58 GiB，`target` 126.4→9.65 GB，`_archmeld_temp` 24.2 GB→97 MB。保留 `dist` 发布包、pinned 工具链、最新 deps 与一份 RocksDB build。验证命令 `#resource-cleanup-fast-lane-2026-12-10`（fast lane，`--jobs 2`，exit 0，1,193 s；重建后 `target` 13.3 GB，F: 可用 183.8 GiB）。证据 `docs/evidence/resource-cleanup-2026-12-10/`。产品侧 state 的 WAL/空闲页问题仍留 Tier 4。
- 2026-12-11 资源预算治理（Phase A/C/D1 + D2 core）：**verified（本切片）**。`[profile.test] debug=0` 使普通测试 60.4→30.9 MB；fast/core/server/parser 改用 `target-fast`，full/evidence 用 `target-canonical`；`test_lane` 默认 `-j 2`、parser/full 使用 `--lib/--tests` 抑制 examples、支持 `--check-budget`；`cargo_test` 的 fast lane 复用 RocksDB/lld/sccache overrides。工具链 `RUSTUP_AUTO_INSTALL=0` 且 `doctor`/`lock_toolchains` fail-closed；sccache 限额 2G。19 个测试 fixture 的 `TempDir` 移到 `Store` 之后，修复 Windows state 目录泄漏；`support::tempdir` 失败不再静默回退；self-analysis 退出清理。retention 在删除 snapshot 前补删 `entities`/`index_runs`，改为每候选独立事务；新增回归测试通过。D2 core：`Store::configure` 加 `journal_size_limit`/`wal_autocheckpoint`/`auto_vacuum`，新增 `checkpoint`/`storage_stats`/`close` 和 Drop checkpoint；index/trace/retention 后 checkpoint。新增 `archmeld storage status|compact`（compact 默认 dry-run，freelist>20% 才 VACUUM），surface-effects 36 CLI/70 HTTP，pack 已 reseal。验证：`#resource-budget-fast-lane-2026-12-11`（exit 0，1,052 s，target-fast 7.44 GB → keep-newest 后 4.77 GB/0 重复）、`#resource-budget-fast-lane-2-2026-12-11`（warm 428.5 s，5.59 GB，0.74 GB duplicates，预算通过）、`#resource-budget-fast-lane-3-2026-12-11`（D2 后 124.75 s，5.73 GB，0.86 GB duplicates，预算通过）、`#resource-budget-fast-lane-4-2026-12-11`（D2 CLI 首次 exit 1，单个 server lib 瞬态）、`#resource-budget-fast-lane-5-2026-12-11`（重跑 100.2 s，6.53 GB，1.24 GB duplicates，预算通过）；core 合并 no-go（64/66 测试名被 docs/baseline/tooling 引用）。证据 `docs/evidence/resource-budget-2026-12-11/`。仍待：runtime/audit/index-run retention、CAS GC CLI、migration 0022。
- 2026-12-12 存储维护 D3（项目测试阶段）：**verified（本切片）**。schema 22 新增 `access_audit_retention`、`storage_runs` 与 audit/runtime/index-run/jobs/idempotency/retention_pins 年龄索引；schema 升级测试修正为 22。新增 `archmeld storage gc`（默认 24h grace，`BEGIN IMMEDIATE` + FK 跳过 + `objects/tmp` 清理，记录 `storage_runs`）与 `archmeld storage prune`（runtime/index-runs/audit/jobs/idempotency/events 显式年龄或序号；audit 删除前导出 NDJSON+SHA256 并设置 `resync_required` watermark；runtime 删除 run/子表/evidence/仅由该 evidence 支撑的 observed relation/artifact_refs，被 pin/claim/architecture/review/job/investigation 引用时保留）。所有 `--apply` 先检查 `state.sqlite3` 并持有 `.maintenance.lock`。`archmeld index` 默认在成功/失败路径删除中间 `index-runs/*.ndjson`，`--keep-export` 保留。验证：`drift_recovery` 6 项（GC grace、audit/index/jobs/idempotency/events prune、watermark/export）、`runtime_causal` 3 项（runtime retention + pin）、`index_tests` 导出清理、`cli_exit` storage gc/prune、schema 22 升级均通过；`check_surface_effects.py --check` 38 CLI/70 HTTP。证据 `docs/evidence/storage-maintenance-2026-12-12/`。
- 2026-12-12 资源 D4（项目测试阶段）：**partial（策略落地，真实大 state compact 待样本）**。T3 的 `target/b026-t3/t3-trace.json` 在成功导入/断言后默认删除（失败保留；`ARCHMELD_KEEP_T3_TRACE=1` 可保留），实测 T3 1,000,000 events 通过且目录已清理；`clean_workspace.py` 现在覆盖 `ARCHMELD_BENCH_TEMP`（仅接受 workspace 父目录内的路径）。`_archmeld_temp` 当前 213 MB（目标 <500 MB）；新增 `clean_workspace --only-deps` 清理旧 `target` 的 1,530 个重复文件（2.55 GiB，0 错误），target 12.97→10.41 GB、重复 0 GB，F: 可用 175.35→177.9 GiB；最终 fast lane（`d37095f0`）exit 0、511.7 s，target-fast 6.0 GB/0.73 GB 重复，清理后 5.27 GB/0 重复，F: 可用 178.09 GiB。迁移后的 b016 副本 `storage status` 显示 WAL 0、freelist 0；`storage compact` 能识别旧库 `auto_vacuum=0`，`--apply` 一次性 VACUUM 后重开为 `auto_vacuum=2` 并记录 `storage_runs(kind=compact)`。大型 `b026-t2` state 已不在磁盘上，无法复现 952 MB→300 MB 的对照；保留为待样本验证项，不声称闭合。
- 2026-12-19 执行授权生命周期与全 AI 凭证（项目测试阶段）：**verified（本切片）**。产品决策（ADR-076）：**人类 reviewer pilot 不纳入考虑，agent-only pilot 12 个 pi session 即 all-AI 工具的替代验证**；**Grant TTL**：scenario 默认 1h/普通上限 7d、verification 默认 24h/上限 30d，省略 expiry 套默认，`expires_at` 与 `expires_in_seconds`（CLI `--expires-in`）互斥；超限或 `no_expiry`（含 scenario）需 admin（HTTP `admin`/`--token`、CLI `--admin-override`）并记录 `expires_source`/`policy_exception`，legacy NULL 祖父保留；到期仅阻止新运行，续期生成新 `grant_id` 并记录 `renewed_from`、不修改旧行。**Revoke 取消运行中任务**：schema 30 为 `scenario_runs` 增 `grant_id/state/cancel_requested_at`、`verification_runs` 增 `grant_id/cancel_requested_at`；`revoke` 单事务写入活跃 scenario/verification 取消请求并返回 `affected_runs`/`cancelled_count`（二次幂等）；`CancelWatcher` 轮询账本支持 HTTP/CLI 跨进程取消（含 grant revoked 检测）；先优雅终止（SIGTERM/`taskkill /T`）等待 2s 再强制进程树清理；verification 拆分 prepare/execute/finish 阶段，HTTP 命令执行期间释放 Store 锁，被取消检查记 `cancelled` 且绝不通过/接收。**凭证与身份**：`principal_id` 改由 `role:name` 派生（secret 仅摘要匹配，重名/重复 secret 拒绝），secret 轮换重启保持身份；`archmeld-serve` 无认证 flags 时读取 `ARCHMELD_TOKEN` 与换行分隔 `ARCHMELD_PRINCIPALS`；MCP 保持本地 stdio tokenless 只读；默认单 harness principal，同时保留多 AI 角色分离职责能力；持久化 credential 表/逐凭证过期撤销与 host-agent provider identity 仍 defer。验证：core lib 54、core focused `grants` 5（TTL/续期/revoke affected runs）、`verification` 10（含取消检查）、`scenario_run` 2、`scenario_sandbox` 4、`causal_scenario` 1；API full `--lib --bins --tests` exit 0；`authority_http` 7（env/稳定 id）、`grants_http` 3、`scenario_http` 6（HTTP 与 CLI 跨进程撤销取消）、`verification_http` 2（HTTP 撤销取消执行中检查）、`cli_exit` 10（CLI TTL/admin）、`trace_import_cli` 10；fast lane exit 0，265.671 s，target-fast 7.03 GB/1.26 GB duplicates（预算通过）；架构债（24 files over 800）/surface effects（41 CLI/70 HTTP）/surface coverage/reseal pack（138 文件）通过。证据 `docs/evidence/grant-lifecycle-2026-12-19/`。仍待：MCP/status/brief/report 部分全量数组再截断；report bundle raw-trace 仅命名 manifest 未枚举 chunks；持久 credential 表与 clap heading。
- 2026-12-19 产物生命周期架构基础（项目测试阶段）：**verified（本切片）**。新增 `artifact/` 注册表与 v2 chunked manifest/确定性 gzip；migration 29 新增 `working_copies`/`storage_policy`、`artifacts.artifact_kind`、`snapshots.payload_format`、`runtime_runs.artifact_format`；ChangeSet staging、验证/场景 sandbox、report/index 临时树接入 working-copy 登记/释放/TTL，`storage maintain` 负责过期回收、audit export TTL、helper cache 容量淘汰、GC/reclaim，`storage policy` 支持 TTL/缓存/预算；`import_batch` 发布/abort 自闭环 checkpoint/reclaim；`create_backup` 只复制 `artifacts` 索引中存在的 CAS 对象（跳过未索引孤儿）；GC 按 `artifact_kind` 展开 manifest 子节点；快照 `header-v2` 以压缩 CAS manifest 为文件清单唯一权威（`payload_json` 仅小头部，`files` 为可重建派生索引）；图 manifest v2 增加 per-bucket sidecar/bloom/summaries，`GraphReader` 以 digest 共享的字节有界 LRU 缓存按需读取，Store/query/context/cognition-map 改走懒加载，status/language counts 走 summary；资源不变量与 CLI 测试通过。仍待：runtime trace artifact 与 SQLite chunks 双表示、export proof 每快照完整 blob、部分 MCP/brief/report 全量数组再截断。
- 2026-12-19 产物双表示闭合：runtime/export 清单（项目测试阶段）：**verified（本切片）**。runtime 导入改为单一 `runtime_trace_manifest`（`runtime_runs.artifact_format=manifest-v2`）+ `runtime_chunk` CAS 分块（spans 1024、links 1024、metrics 4096/chunk，按 digest 跨 run 共享），新导入不再写 `runtime_*_chunks` 表；manifest summaries 携带计数、capture、clock、causal 与每块时间边界，`timeline` 经共享有界 chunk cache 读取并按 `from_ns`/`to_ns` 跳过窗外块，`runtime_summary` 直接读 summary 并汇总 manifest+chunks 存储字节；旧 sqlite chunk 表与 legacy-v1 行保持双读。bridge export proof 按稳定行边界内容定义分块（FNV-1a、4KiB–128KiB、`export_chunk`），`export_proof` manifest 记录顺序/偏移/大小/行数/总长/原始 NDJSON `content_digest`，`evidence.artifact_digest` 指向 manifest，`resolve_export_proof` 精确重组并校验（含无尾换行/空输入），未变化区域跨快照复用，旧压缩整包兼容。新增 `export_chunk` 注册项与文档覆盖测试；同步 storage contract/OPERATOR_GUIDE/REMAINING_BLOCKERS 并 reseal pack（138 文件）。验证：core lib 54、resource_invariants 4、bridge_import 11、runtime_causal 3、tracy_native 3、offline_report 2、scenario_trace_link 4、t3_stress 2（116.77 s）；API `--lib --bins --tests` exit 0；fast lane exit 0，470.656 s，target-fast 6.96 GB/1.19 GB duplicates（预算通过）；架构债/表面效果/覆盖/pack 检查通过。证据 `docs/evidence/artifact-manifests-2026-12-19/`。仍待：MCP/status/brief/report 部分全量数组再截断；report bundle raw-trace 仅命名 manifest 未枚举 chunks。
- 2026-12-19 资源未闭合项闭合（项目测试阶段）：**verified（本切片）**。**默认/自动 retention**：无 `retention_config` 时默认 keep 10 + capture 时自动引用保护 prune（无候选/保留项不写 audit 行），`archmeld storage retention` 查看/预览/`--apply` 配置 `--keep-snapshots`/`--auto-prune`；**诊断与账目**：`storage status` 增加 `blob_accounting`（referenced/unreferenced/orphan/missing/shared saved bytes，独立于 `component_bytes`）、`disk_free_bytes`/`disk_total_bytes` 与阈值 `warnings[]`（freelist>20%、WAL>256MiB、state>2GiB、unreferenced>64MiB、disk<1GiB 警告/<128MiB critical，`status=ok|warning|critical`）；**payload/索引表示**：row 表 payload 仅存非列字段（读取重建完整契约对象，旧 full payload 兼容），migration 26 删除冗余 kind/role 索引（schema 28）；**P2 图段**：migration 27 `snapshot_graphs` + migration 28 保留 legacy FK trigger，新快照 base graph 存为按源路径/call-site 分桶的 gzip CAS 段，规范化去掉 snapshot/config/run 后未变化 chunk 跨快照/跨 run 内容寻址去重；per-run backend refs/evidence/diagnostics 存单快照 overlay；后续 human/runtime 写入只写 delta rows，loader 合并；GC 通过 snapshot `artifact_refs` 根化 manifest/chunks/overlay/evidence。受控 lab（120 文件/90,080 B 源码，9600 实体/9599 关系，直接 batch import）：首快照 DB **47,362,048→937,984 B（50.5×）**、两快照 **94,117,888→1,077,248 B（87.4×）**、base 图 SQLite 行数 0、第二快照 CAS 仅 +65,780 B；行表示探针 38,498,304→26,836,992 B（1.43×）。证据 `docs/evidence/resource-closure-2026-12-19/`。
- 2026-12-18 资源优化 P0（项目测试阶段）：**verified（本切片）**。修复分析产物膨胀的四个自锁点：`retention_references` 不再让派生 syntax evidence 永久 pin 快照，删快照时同步删 evidence `artifact_refs`；成功多批次 `run_batches(is_final=0)` 不再被误判 `active_import`；失败多批次导入调用 `abort_generation` 清理 staging/run_batches 并标 failed；staging 删除后以单事务 `incremental_vacuum` 回收空闲页。`archmeld index`/`refresh` 在未变化且索引选项一致时返回 `state=reused`（不跑 helper/不写快照）；`numeric-check` 只计算 artifact 摘要不写 CAS；`storage prune --snapshots-keep N` 暴露快照 retention；`storage status` 增加 `component_bytes`（caches/staging/sandboxes/backups）；helper spawn 失败清理 `index-work`。受控实验（120 文件/193,630 B 源码，9,600 实体/9,599 关系）：首索引 DB **78,213,120→47,362,048 B**，freelist 40.6%→**0**；未变化重索引 **1.65 s reused、0 新增行/对象**（旧行为冲突并遗留 9,500 staging 实体/9,599 staging 关系/19 run_batches）；单文件变更第二快照 DB 94,117,888 B、2 导出 6,100,802 B；`storage prune --snapshots-keep 1 --apply` 删除旧快照（实体 19,200→9,600、DB 47,525,888 B、artifact_refs 1），随后 `storage gc` 释放 3 对象 **3,034,905 B**，CAS 6,348,273→3,313,368 B。验证：core lib 44、api lib 6、api bin 19、drift_recovery 8（含 syntax evidence prune+GC、失败多批次 abort、freelist=0）、runtime_causal 3、query_api 6、diff_review 11、verification 9、cli_exit 7、trace_import_cli numeric-check、authority_http 4、http_contract 3；constraint/debt/surface 检查通过；fast lane **exit 0，557.3 s**，target-fast 6.0 GB/0.73 GB duplicates。证据 `docs/evidence/resource-optimization-2026-12-18/`。P1a 导出证明压缩：bridge 的 CAS export artifact 改为 gzip（zero-mtime、精确可解压 round-trip，`media_type=application/gzip`），同 120 文件夹具上原始导出 ~2.67 MB → **157,211 B**，首索引 CAS **3,226,955→376,965 B（8.6×）**，SQLite 47,362,048 B/freelist 0 不变；`bridge_import` 10 项含 gzip 往返断言通过；helper 成功退出调用 `crash_phase::clear()` 清理 `last-phase.<pid>.json`（`codegraph-server --example archmeld_export` cargo check 通过）。P1a fast lane exit 0、481.3 s（首次因重建后重复 2.22 GiB 超预算 exit 2，清理后重跑通过）；清理后 target-fast 5.22 GB/0 重复。P1b runtime 指标分块：schema 23 新增 `runtime_metric_chunks`（gzip JSON，每 4,096 样本一块），timeline/summary 透明兼容旧 `runtime_metric_samples` 行；T3（100k spans + 900k samples）DB **169,086,976→23,470,080 B（7.2×）**、导入 65,930→30,688 ms，raw artifact 81.7 MB 不变，combined 250.8→105.2 MB（2.38×）；runtime_causal/timeline/perfetto/tracy/t3 测试通过；P1b fast lane exit 0、644.4 s，target-fast 6.26 GB/0.96 GB 重复，清理后 5.3 GB/0 重复。P1c span/link 分块：schema 24 新增 `runtime_span_chunks`/`runtime_link_chunks`（gzip JSON，每 1,024 项；timeline 兼容旧行并用 span map 解析 link 时钟域）；T3 DB 再由 23,470,080→**4,812,800 B**（原始 169,086,976 的 35.1× 降幅），combined 86.5 MB，其中 raw trace artifact 81.7 MB 占 94%；runtime_causal/timeline/perfetto/tracy/t3 测试通过；P1c fast lane exit 0、614.9 s，target-fast 6.04 GB/0.74 GB 重复，清理后 5.31 GB/0 重复。P1d raw trace 压缩：schema 25 增加 `runtime_runs.artifact_raw_size`，normalized trace artifact 在 CAS 改为 gzip（`application/gzip`）；`runtime_summary.artifact_size` 保持原始大小并新增 `artifact_stored_size`，报告 bundle 使用 `.json.gz`，tracy 测试解压读取；T3 artifact **81,728,764→4,135,840 B（19.8×）**，physical trace state（artifact+DB）**250.8→8.95 MB（28×）**，DB 4,812,800 B；导入 36.9 s；runtime/report/CLI 测试通过；P1d fast lane exit 0、482.0 s，target-fast 6.04 GB/0.73 GB 重复，清理后 5.31 GB/0 重复。P1e helper 缓存卫生：`runtime_deps` 重建 `RuntimeCalls` 断边并去重（新增重复运行测试通过），helper 启动 `sweep_orphans()`、成功退出 `clear()`；`storage prune --clear-index-cache --apply` 清理可重建 `index-graph`/`codegraph` 缓存（core/CLI 测试通过）；P1e fast lane exit 0、430.6 s，target-fast 6.3 GB/1.03 GB 重复，清理后 5.26 GB/0 重复。剩余清理（2026-12-18）：删除 legacy `target` 整树 10.06 GB/29,480 文件（全局 pass 另清其 build/release 1.12 GB）、`target-canonical` 2.32 GB、`target-fast` 0.10 GB+core 验证后重复 0.18 GB、`_archmeld_temp` 目录与散落文件 247 MB、sccache cache 1.65 GB，合计 **15,685,013,259 B（14.61 GiB），0 错误**；所有删除前写 MANIFEST 且 junction-safe。清理后 `target` 移除、`target-fast` 5.14 GB/0 重复、`target-canonical` 1.22 GB/0 重复、temp ~2 MB、F: 可用 **164.94 GiB**、C: 14 GiB；`test_lane --lane core --check-budget` 清理后 exit 0/333.1 s。证据 `docs/evidence/resource-cleanup-2026-12-18/`。仍待：默认/自动 retention、每快照全量图行与 P2 图段重构、payload/索引表示压缩。
- 下一条可直接执行任务及依赖（项目测试阶段）：2026-11-29 §1.3 暴露面/权限闭合已提交（ADR-073–075），下一步仍是用户提供两名人类 reviewer 时执行人类 pilot；如需完整 canonical server 证据，在更大页面文件/内存的主机上重跑 full lane。B030 AT067 已于 2026-11-28 在 HEAD `fd5c8758` 复跑通过；B000 Ubuntu 套件沿用 2026-11-27 证据（上游 pin 未变）。M2.5-B/D、E1/E2 已实现，E4a 为 no-go，E3/E4b 不提升。AT077 已闭（2026-11-24）。
- B016 测试：核心全量 21 个测试二进制共 69 passed / 0 failed / 1 ignored（该次 Java 仍被忽略）。新增 `runtime_causal` 2 项（显式映射与不提升候选、多时钟不全序）、`causal_scenario` 1 项（真实双进程 correlation + 取消进程树）、`scenario_run` 取消测试；LSP shutdown 改为对已退出根的残留后代按 PID 清理并轮询确认（修复并行负载下 rust_pack 的瞬态孤儿误报）。命令记录 `baseline/commands.ndjson#b016-core-tests-4`（含 cwd/argv/退出码/日志哈希）。
- B016 native trace 测试：`perfetto_native` 5 项（真实 Perfetto 夹具的 slices/counters/states、未闭合状态 loss、映射与无关系、probe/Chrome 校验）、`tracy_native` 3 项（zone/plot、原生 .tracy 保留与 artifact_ref、声明损坏拒绝）、`trace_import_cli` 3 项（CLI Perfetto 导入、Tracy 保留、unbound/config 拒绝）；核心+API 全量 126 passed / 0 failed / 0 ignored（57 个结果段）。证据 `docs/release-evidence/B016-native-traces.json`，fixtures `adapters/traces/fixtures.lock.json`；命令记录 `#b016-perfetto-tests`、`#b016-tracy-tests`、`#b016-trace-import-cli-tests`、`#b016-cli-perfetto-import`、`#b016-cli-tracy-import`、`#b016-perfetto-probe-build`、`#b016-perfetto-capture`、`#b016-tracy-client-build`、`#b016-tracy-capture`、`#b016-full-regression-2`。
- B013 测试：Java 测试取消 `#[ignore]` 后核心全量 21 个二进制 70 passed / 0 failed / 0 ignored；命令记录 `baseline/commands.ndjson#b013-java-core-tests`。JDK 25 下载/解压命令记录 `#b013-jdk25-download`、`#b013-jdk25-extract`，归档哈希与 Adoptium 固定发布一致。
- B014–B025 测试：核心+API 全量 115 passed / 0 failed / 0 ignored（54 个结果段）；扩展 `node --test` 25 项通过（新增 ChangeSet 验证/验收面板 3 项）；`interpretation` 4 项（反例调查、人工候选、真实 CodeBoarding 导入、架构接受/拒绝历史）、`interpretation_http` 1 项真实进程路由、`changeset_stage` 2 项（真实仓库脏修改、越权/read_set/路径拒绝）、`apply_recovery` 5 项（外部编辑 stale、fencing 接管、崩溃恢复、用户编辑保留、junction 竞态、大小写重命名/新建/删除）、`verification` 4 项（unsupported/零测试不通过、staged 快照拒绝与漂移、超时进程树清理、数值/不变量/性能 predicate 矩阵）、`context_pack` 1 项（预算截断/反例/证据/omissions）、`mcp_stdio` 1 项真实进程读取/写拒绝/路径拒绝/审计、`instigator` 1 项禁用/陈旧/过期/冷却/预算/非阻塞投递、`drift_recovery` 2 项（漂移报告/重启/备份/GC、按数量保留与 pin/自动清理）；`benchmark` 1 项（T0/T1/T2、取消时延、UI renderer、资源守卫与预算，失败样本先落盘）；`offline_report` 1 项（bundle/manifest/篡改检测/断网 Chrome/提升与缺对象阻断）、`report_http` 1 项真实进程路由（输出归属/越界名/source 拒绝）；`security_http` 1 项（Host/Origin/URL token/bearer）、`security_mcp` 1 项（注入不执行、无外连、无 sentinel）、`security_external_write` 1 项（透明外部写与 stale 阻断）；`scientific_profile` 1 项（units/shape/完整轨迹/相位边界/acceptance/方案比较）；`language_matrix` 1 项（七组真实 build/runtime 与显式 linkage blockers）、`e2e_case_b` 1 项（C++→Python→UI、trace 映射、受控重构、验证、离线报告）。命令记录 `#b017-core-api-tests`、`#b018-core-api-tests`、`#b020-b021-core-api-tests`、`#b022-b025-core-api-tests`、`#b026-core-api-tests-2`、`#b027-core-api-tests-2`、`#b028-core-api-tests`、`#b029-core-api-tests`、`#b030-core-api-tests`；证据生成命令 `#b014-go-build-evidence-2`、`#b026-benchmark-3`、`#b017-architecture-review-evidence-2`、`#b018-acyclic-evidence-2`、`#b019-plan-contract`、`#b020-b021-evidence`、`#b022-predicate-evidence`、`#b022-verification-tests`、`#b023-mcp-test`、`#b023-context-test`、`#b024-instigator-test`、`#b025-retention-evidence`、`#b025-drift-recovery-test`；哈希向量命令 `#at072-python-hash-vectors-4`、`#at072-ts-hash-vectors`；扩展 `#b020-extension-tests`。`blueprint_rules` 覆盖目标图 diff 不改源码、直接/间接路径违规、required declared_only 阻塞、acyclic 完整声明图 passed/有环 failed/未注册 checker blocked；`verification` 新增 numeric/invariant/performance 矩阵（shape/units/nonfinite、未注册 rule、样本不足、环境不符、baseline 缺失/比率）；`drift_recovery` 新增按数量保留（dry-run、引用保护、pin、auto_prune、删除后 integrity）；`interpretation` 新增架构接受/拒绝追加 revision、陈旧 revision 与幂等冲突；`go_pack` 新增真实 `go build`/`go test`/二进制运行。`plan_contract` 覆盖未知 check、循环依赖、stale contract 与批准失效；`cpp_pack`/`rust_pack` 的 LSP 重试窗口已扩展到完整编辑集、definition 请求与更长索引等待，避免并行构建负载下的假阴性，仍未放宽任何断言。
- B014 测试：新增真实 Rust 语言包测试 1 项；核心全量现 61 项通过。B011/B012 剩余为 JavaScript 单独验证与运行态/构建/apply 依赖。B007 剩余为编辑器自动化/截图与 Cytoscape 收口；B008 剩余为 HTTP 生命周期路由与 handle/幂等契约。
- 未解决的高风险假设：
  - Windows GNU/UCRT64 已 59/59 通过 RocksDB 默认后端 lib 测试；MSVC 未验证但不是 RocksDB 的前提。当前 Windows 未全量重跑 `codegraph` integration/doctests。
  - 桥接路径解析对上游绝对路径使用 workspace 前缀剥离 + basename 后缀回退；真实导入 0 未解析，但跨平台路径映射仍需固定夹具。
  - 上游行号是 1-based、仅 line-only anchor；字节范围需 SCIP/LSP（B009/B010）。
  - Linux 基线是 Debian 12 容器，不是 R1 目标 Ubuntu 24.04；需在 Ubuntu 24.04 复跑。
- 本轮是否改动验收契约：否。未修改 AT 期望或风险预算。

## 2026-11-02 交叉审查闭合（F01–F10）

- F01–F08 代码级缺口已修正：MCP handler 注册表/能力状态、行级 ContextPack 锚点、snapshot-first 索引、snapshot-bound source search、objective/cursor ContextPack、边扫描 partial、跨页 boundary edges、scenario prepare/execute/finalize + 取消。
- F09：Modules 路径投影、候选架构组件投影（真实 `member_entity_ids`）、依赖分层、手动位置持久化、模块/组件成员下钻、聚合边底层关系/证据、runtime run 实体过滤。
- F10：`archmeld status` / `GET /v1/status`、`archmeld review-diff` / `POST /v1/reviews/workspace-diff`、`archmeld refresh`（新快照 + 旧快照保留 + 精确 diff）、VS Code 项目/快照发现。
- 回归：`cargo test --offline --no-fail-fast -p archmeld-core -p archmeld-api` = 200 passed / 0 failed / 0 ignored / 72 sections；扩展 `node --test test/*.test.js` = 37 passed。证据 `docs/reviews/2026-11-02-cross-review-closure.md`、`docs/release-evidence/CROSSREVIEW-2026-11-02.json`。
- 明确残余：runtime span-parent containment 不是 confirmed call/调用顺序；责任视图依赖显式候选架构；review 不执行测试。MCP 已暴露只读 status/review（仅用注册的 active root）。同 Agent 对比实验已于 2026-11-03 执行，见下节。

## 2026-11-03 同一 Agent 有/无 ARCHMELD 对比

- 协议：同一 general-purpose Agent/模型、同一任务文本与 JSON schema，仅工具条件不同；单次配对运行，只读，无人类在环。fixture 为 7 文件 Python 仓库，基线 `df2a5d13…`，项目 `project.agentbench`，快照 `sha256:5c78e50c…`（15 实体/15 关系），并预置 `src/change.py` 第 2 行 `0.9 -> 0.8` 的未提交修改。
- 任务：4 个定位问题、17 个检查字段，覆盖 `E_UNIQUE_7F3` 赋值行/所属函数、`late_target` 返回表达式、`compute_metric` 调用者，以及工作区未提交修改及其调用者。
- 结果：两条臂均为 17/17 字段、4/4 任务全对、0 次人工补信息（info_requests）、0 条无依据结论；ARCHMELD 臂额外明确区分 `static_call_candidate`/`candidate` 与已解析调用。成本：ARCHMELD 臂 14 次工具调用/229,400 tokens/66.7 s，基线 9 次/140,449 tokens/39.0 s。
- 判定：实验已执行，但小 fixture 出现天花板效应，未观察到定位正确率、人工补信息或无依据结论差异；单次运行、不可外推为产品优势。证据 `docs/release-evidence/AGENT-COMPARISON-2026-11-03.json` 与 `docs/evidence/agent-comparison-2026-11-03/`。

## 2026-11-11 M1 Agent 入口与一屏 brief

- 根因修复：`archmeld index`/`archmeld init` 通过新的 `register_project_root` 写入 `project_roots`，不再创建 session；MCP `status` 的 freshness 和 `review` 在真实首跑中可用，不再依赖 HTTP `openProject` 的隐式流程。
- 新入口：`archmeld init`（预检、索引、root 注册、MCP 命令渲染、规则预览、真实 `initialize → tools/list → status` 握手）；`archmeld mcp install`（claude/codex/generic，`--print`/`--write`/`--check`）；`archmeld brief`（project/change/auto，`--markdown`）。
- MCP：新增只读 `archmeld_brief`，query/context/source 的默认值下沉到 bridge；每个结果增加 `agent_summary`/`next_actions`，错误增加 `next_action`；实现工具 8 个，仍低于 S11 的 14 工具上限，且没有任何写/审批工具。
- 文档与规则：README 首屏改为 ARCHMELD quick start，upstream CodeGraph 文档标注 inherited；新增 `docs/agent-rules/`（AGENTS.md/claude.md）和 ADR-056；operator guide 修正 MCP 表面与 root 注册说明。
- 测试：新增 core `brief` 3 项、API `onboard` 6 项、MCP brief/默认值断言、`index` 快照复用 1 项；`security_mcp` 工具数更新为 8；`index` 测试断言 root 注册；release test 增加 installed-bundle `init` 握手。最终 core/API 全量 **211 passed / 0 failed / 0 ignored（75 段）**，exit 0。
- 首跑：干净 4 文件 fixture 上 `archmeld init` **749 ms**，MCP health ok、8 工具、freshness clean；`init --write` 后规则写入且快照同步（freshness clean），重复 `init` 复用快照（`index_state=reused`）。
- 证据：`docs/release-evidence/M1-AGENT-ONBOARDING-2026-11-11.json` 与 `docs/evidence/m1-onboarding-2026-11-11/`（原始输出、计时、回归日志）。
- 公开快照：2026-11-24 从私有 `21b71a4` 脱敏导出，`fb94e36..1f724ad` fast-forward 推送 `origin/main`；本机用户名/路径/远程主机扫描为 0，SCIP URI 中性化，C# `bin/obj` 省略。证据 `docs/release-evidence/PUBLIC-SNAPSHOT-2026-11-24.json`。
- 公开快照：2026-11-25 从私有 `24b49a1b` 脱敏导出 U0/U1 治理切片，`1f724ad..1269ade0` fast-forward 推送 `origin/main`；1780 个文件，路径/用户名/远程主机/私有数据集标识与聚合值扫描为 0，SCIP 使用已中性化的公开索引，C# `bin/obj` 省略。证据 `docs/release-evidence/PUBLIC-SNAPSHOT-2026-11-25.json`。

C++ full-SCIP testing-phase closure (2026-11-02): pinned `scip-clang v0.4.1`
was run from a WSL user directory on Ubuntu 24.04 over the C++ fixture. The
resulting `index.scip` (sha256 `059b0bb7…`) imported 3 documents, 21 entities
and 21 `references` relations with complete coverage, 0 omitted and 0
unresolved; no reference became a resolved call. Warning: WSL lacks `g++`, so
scip-clang reported a resource-directory warning while still exiting 0 with
0 errored TUs. Evidence: `docs/release-evidence/B030-cpp-scip.json`,
`crates/archmeld-core/tests/cpp_scip_real.rs`. Call semantics remain covered by
the clangd pack, not SCIP.

Public snapshot publication (2026-11-02): sanitized branch
`public-snapshot-next` was pushed fast-forward to
`<identity>-sys/ARCHMELD` main as `fb94e36` (parent `91e4d6d`), including
B000 Ubuntu 24.04 evidence. Known
private identifiers and secret patterns scanned clean; C# `bin/obj` and the
private dataset identity/aggregates are absent. Evidence:
`docs/release-evidence/PUBLIC-SNAPSHOT-2026-11-02.json`.

B000 Ubuntu 24.04 closure (2026-11-02): Docker Desktop started; `ubuntu:24.04`
(Rust 1.94.1, GCC 13.3, Clang 18) ran `cargo test -p codegraph --locked` with
RocksDB: 58 lib + 5 probes + 72 integration + 6 doctests = 141 passed, 0
failed, 1 ignored, exit 0. Evidence `docs/release-evidence/B000-ubuntu-24.04.json`,
log `baseline/logs/b000-ubuntu-24.04.log`. On Windows GNU/UCRT64,
`codegraph --lib` now passes 59/59 including RocksDB; the historical
Strawberry/winlibs `0xC0000005` is no longer a current limitation. Windows MSVC
is unexercised but not required for this path.

## 2026-11-24 上游 0.21.2 合并与 AOCI-CODE 评估

- 上游 `590c2ca7..ae4b2e54` 有 4 个提交、40 个文件（+2,991/−457）：
  线程预算与引擎下载加固（`008cb5d8`）、LSP 模式遵守 `--max-files`/
  `--exclude`（`16c9aa0b`）、PHP 方法按接收者类解析（`064befd2`）、
  0.21.2 版本号（`ae4b2e54`）。
- 合并冲突只有 `crates/codegraph-server/src/main.rs`：上游把
  `Args::parse()` 移到 `main()` 以便在建线程池前得到预算；本地补丁在
  `run()` 中解析参数并安装 `ARCHMELD_STATE_ROOT`。解决方式为保留上游
  结构，在 `main()` 的 `Args::parse()` 之后、crash marker/锁/缓存路径
  之前安装状态根；`DaemonConfig` 接收上游 `max_files`。本地
  `--archmeld-export-v1`/`--archmeld-state-root` 行为不变。
- 回归：合并后的 core/API 全量 **211 passed / 0 failed / 0 ignored
  （75 段）**，exit 0；编译检查 `cargo check -p codegraph-server
  -p codegraph-php -p codegraph-memory --locked` 通过（含 RocksDB）。
  PHP **89 passed / 0 failed**；`archmeld_state_root` 与
  `parser_graph_properties_test` **13 passed / 0 failed**；端到端导出
  3 文件/9 节点/9 边，PHP `qualified_name=Thing::render`，未创建
  `~/.codegraph`。AT077 真实上游升级演练在测试阶段 **passed**。证据
  `docs/release-evidence/UPSTREAM-0.21.2-2026-11-24.json`、`docs/evidence/upstream-0.21.2-2026-11-24/`、
  `docs/evidence/upstream-0.21.2-2026-11-24/`。
- 评估：新增 `docs/assessments/AOCI-CODE-2026-11-24.md` 与
  `docs/adr/ADR-057-session-start-adherence-and-aoci-interop.md`。
  结论是不 vendor/fork AOCI-CODE（Go、约 20 万行、FSL-1.1-MIT、三写
  工具、每会话约 14 万 tokens），而是采纳其“会话开始强制认知 + 持久可读
  产物 + 漂移可见”的机制，并把 AOCI 作为可选只读上游认知层做互操作。
  M2.5-A 为规则 v2 + markdown brief；B 为可选 `.archmeld/SESSION.md`；
  C 为 `aoci.txt`/`aoci.code.txt` 只读解析；D 为依从性实验（无调用清单、
  三次配对）；E 证据绑定认知层仅在 D 达标后评估。
- M2.5-A 已实施：`docs/agent-rules/AGENTS.md`/`claude.md` 改为“会话开始”
  与“完成前”契约；`archmeld_brief` 的 MCP 结果在 JSON 之后追加一屏
  markdown content item。定向测试 `onboard` 6/6、`mcp_stdio` 1/1（真实
  `archmeld-mcp` 进程）通过；`archmeld-api` 全量 38 passed / 0 failed
  （17 段）。日志 `docs/evidence/m2.5a-adherence-2026-11-24/archmeld-api.log`
  （sha256 `92583509…`）。
- M2.5-C 已实施：`crates/archmeld-core/src/cognition.rs` 只读解析
  `aoci.txt`/`aoci.code.txt`，把 Entry 的 object path 映射到改动文件；
  `brief` 在存在 AOCI map 时增加 `cognition` 块（project 计数、change 的
  affected/unmapped/warnings），markdown 卡片增加 Cognition map 段。
  缺 map、坏行、CRLF、绝对 section root 都只产生 warning，不使 brief
  失败。`cognition` 测试 5/5；core 全量 **179 passed / 0 failed
  （59 段）**，API 全量 38 passed / 0 failed（17 段）。日志
  `docs/evidence/m2.5a-adherence-2026-11-24/{archmeld-core,archmeld-api}.log`。
- M2.5-B 已实施：`archmeld brief --write [--out PATH] [--force]` 写入
  `<workspace>/.archmeld/SESSION.md`，卡片头包含 snapshot/commit/
  coverage/workspace/counts/generated_at_unix；`archmeld status` 的每个
  project 增加 `session_card`（present/marker/snapshot_match/stale）。
  缺卡不报 stale，非 ARCHMELD 文件不加 `--force` 拒绝覆盖。`.archmeld/`
  已加入 snapshot/drift 默认排除，卡片本身不会把工作区标成 stale。
  `session_card` 测试 5/5；clean fixture 上 `brief --write` 后
  `status` 为 `snapshot_match=true, stale=false`，改动源码后 `stale=true`。
- M2.5-D 已执行：17 文件 Python fixture，同一模型、同一任务、同一真实
  `archmeld-mcp` shim，无调用清单，3 对运行。完整仪式（编辑前
  status+brief+impact，编辑后 review+change brief）**B 3/3 vs A 0/3**；
  编辑前 brief **B 3/3 vs A 1/3**；编辑前 impact **B 3/3 vs A 2/3**；
  平均 tokens **B 680,358 vs A 722,590（0.942x）**，B 的编辑后调用更少
  （6.3 vs 26.3）。6/6 正确、无 candidate 冒充 confirmed。实验发现
  Python 跨模块同名绑定缺陷（`from pricing import apply_discount` 绑到
  `legacy.apply_discount`），记录为产品缺口，不计为 agent 错误。证据
  `docs/evidence/m2.5d-adherence-2026-11-24/`。E 现已具备设计条件，但未开始。
- M2.5-B/D 后最终回归：core 184 + API 38 = **222 passed / 0 failed /
  0 ignored（77 段）**，exit 0；日志
  `docs/evidence/m2.5b-session-card-2026-11-24/final-core-api.log`
  （sha256 `c6f4fe1d…`）。
- E 方案已详细规划：`docs/assessments/E-EVIDENCE-COGNITION-PLAN-2026-11-24.md`
  与 ADR-058（proposed）；另有
  `docs/assessments/AOCI-CORE-AND-ARCHMELD-COGNITION-GAP-2026-11-25.md`
  拆解 AOCI 的核心思想/9 个功能，并明确 ARCHMELD 缺的是**语义认知层**
  （责任/意图/约束/跨会话记忆），不是结构化代码分析。建议先做只读 E1
  （`archmeld.map.txt` 格式 + `map check`/`map status`），E2 做
  `map maintain`/`brief(recipe=map)`，E3 才做候选文件 + `map apply`
  （CLI-only，MCP 仍只读）。默认预算 40k tokens；`relation:` 引用等
  Python 同名绑定修复后再开放；E4 才做真实仓库 go/no-go。**E1/E2 已实现
  （2026-11-25）**：`cognition_map.rs` + `archmeld map check|status|maintain`
  + `brief(recipe=map)` + `status.projects[].map` +
  `inspect(kind=map_entry)`；cognition_map 10/10、brief 5/5、MCP 1/1、
  CLI map 1/1；M1 fixture 上合法地图 exit 0（confirmed 3），单 orphan ref
  exit 1；`map maintain` 在双快照 fixture 上标记 stale entry。core/API 全量
  **238 passed / 0 failed（78 段）**，exit 0。E3（`map apply`）/E4（真实仓库
  pilot）未开始。ADR-058 状态更新为 E1/E2 accepted。证据
  `docs/release-evidence/{E1-MAP-CHECK,E2-MAP-MAINTAIN-BRIEF}-2026-11-25.json`。
- AOCI 核心再评估（2026-11-25）：在
  `docs/assessments/AOCI-CORE-AND-ARCHMELD-COGNITION-GAP-2026-11-25.md`
  第 12 节收紧结论：ARCHMELD 不是“没有理解”，而是缺**持久、按对象、
  受治理**的解释层；“持久文本”不是 E 的价值来源，**变更范围内的可寻址
  选择 + 图外约束 + 可失败引用**才是。E 的顺序改为 **E4a 语义价值实验
  → E3 最小 apply → E4b 规模/维护**；E4a 用“invoice/analytics 假设 0.9”
  这类只有地图知道的约束做 A/B 结果实验，无差异就停在 E2。E2.1 补齐
  语义边界标签：`map check`/`entry_report`/`summarize`/`maintain` 输出
  `semantic_claims=unverified`、`verification=not_run`，未解析 refs 的
  摘要输出 `validation=not_run`，`brief(recipe=map)` 增加独立
  `map_state`，防止“brief ok = map ok / 绿色 = 语义已验证”。cognition_map
  测试 10/10（含标签断言）、brief 6/6（新增 brief/map 状态分离测试）。
  core/API 全量 **239 passed / 0 failed / 0 ignored（78 段）**，exit 0。
  证据 `docs/release-evidence/E2.1-SEMANTIC-LABELS-2026-11-25.json` 与
  `docs/evidence/e2.1-semantic-labels-2026-11-25/`。
- E2.2 已实施（2026-11-25）：`affected()` 返回 Entry 的
  `api`/`constraint`/`refs` 和顶层 `state`/`snapshot_match`/`map_digest`/
  `binding`；`check_map`/`summarize`/`maintain`/`entry_report` 输出
  `map_digest`，前三者输出 `freshness`；`entry_report` 无地图返回
  `absent`，`maintain` 无快照返回 `needs_snapshot`；`maintain --markdown`
  使用 `current_snapshot` 和 maintain entries。cognition_map 11/11、
  brief 6/6、MCP 1/1、CLI map 1/1；core/API 全量 **240 passed / 0 failed
  / 0 ignored（78 段）**，exit 0。证据
  `docs/release-evidence/E2.2-READ-SURFACES-2026-11-25.json` 与
  `docs/evidence/e2.2-read-surfaces-2026-11-25/`。
- E4a 已执行并 **no-go**（2026-11-25）：`pi` 1.0.4 +
  `omni-anthropic/deepseek-v4.1-flash`，thinking max，durable session；
  `.pi/mcp.json` direct MCP，launcher 用 `--no-extensions -e builtin:mcp`。
  clean nonlexical fixture 26 文件（7 core + 18 service decoys + README），
  map 7 entries、check ok。A（无地图）**2/3 正确**，mean 152,524 tokens；
  B（有地图）1/1 正确，74,792 tokens，3 次 `map_entry` inspect。门禁要求
  A ≤1/3，A=2/3 已违约，故 B2/B3 未跑。前两版 fixture 因 README/注释
  泄露耦合，A 也通过，判为无效设计而非 no-go 证据。E 停在 E2 只读；
  E3 `map apply`、E4b、规则 v3 不推广。证据
  `docs/release-evidence/E4A-NOGO-2026-11-25.json`、
  `docs/evidence/e4a-2026-11-25/RESULT.md`。
- Python 跨模块同名绑定已修复（2026-11-25）：`codegraph-server` 的
  `resolve_cross_file_imports` 现在为每个 Python 文件建立
  `from module import name` / `import module [as alias]` 绑定，先于全局
  bare-name fallback 解析；没有本地/导入绑定的重复自由函数保持
  unresolved，不再猜同名字。定向测试 1/1，watcher 模块 29/29；最小
  fixture 中 `checkout -> pricing.apply_discount`（6）而不是 legacy（4）；
  M2.5-D fixture 中 checkout/summarize_order/check_price 都指向
  pricing（15），不是 legacy（13）；ARCHMELD ledger 的 `impact` 也返回
  analytics/checkout/list_price/wrapper 四个 candidate caller，无 legacy。
  full codegraph-server lib
  402 passed / 17 failed / 1 ignored；失败集中在 backend workspace-path
  helpers、handlers、ai_query 性能阈值和 memory 路径格式，watcher/跨文件
  解析测试全过（29/29）。`relation:` 引用仍未实现，是独立的 E3/E5 功能。
  证据 `docs/release-evidence/PYTHON-IMPORT-BINDING-2026-11-25.json`
  与 `docs/evidence/python-binding-2026-11-25/`。
- Python per-symbol alias 已修复（2026-11-25）：`from m import x as y` 的
  parser 现在生成一条 `symbols=[x]`、`alias=y` 的关系（括号导入递归收集）；
  resolver 区分 `imported_symbols`（Phase 1）与 `imported_locals`（Phase 2），
  并用 `shadowed_locals` 阻止缺失/歧义 alias 回退到全局同名符号。extractor
  1/1、parser 边 1/1、watcher 34/34、codegraph-python 122/0/1；
  codegraph-server lib 408 passed / 16 failed / 1 ignored（16 个仍是已知
  无关失败）。证据 `docs/release-evidence/PYTHON-ALIAS-BINDING-2026-11-25.json`
  与 `docs/evidence/python-alias-binding-2026-11-25/`。
- 该评估不改变 MCP 只读边界：仍是 8 个工具，不新增
  `maintain`/`update_entry`/`remove_entry`。
- ARCHMELD 自分析已执行（2026-11-26）：用产品自身 CLI/索引助手对
  `ARCHMELD-work` HEAD `7b1dc280` 建快照（1,828 文件 / 34.0 MB，coverage
  partial）并索引 742 个文件，得到 11,043 实体、46,244 关系、0 diagnostics、
  0 unresolved；私有域 `archmeld-core` + `archmeld-api` 为 2,105 实体
  （19.1%），`codegraph-*` 6,317（57.2%）。CLI/MCP/helper 已在 HEAD 重建；
  首次用的是 11-25 的旧 debug 构建，已发现并丢弃，重跑计数与结论一致。
  报告 `docs/reviews/ARCHMELD-SELF-ANALYSIS-2026-11-26.md`，证据
  `docs/evidence/self-analysis-2026-11-26/`。主要发现：
  (F1) `archmeld_context` 对高连接度实体（`Store`）在 4k/8k/16k token
  预算下返回 0 个选中实体、0 源码片段，原因是 omissions 未计入预算、
  最终裁剪又先删内容；
  (F2) drift 只排除 6 个目录名，不套用快照的 gitignore/binary/too_large
  策略，clean tree 被报成 6,623 个 added（6,595 个 gitignored，2,514 MB
  被重新哈希），`status` 说 needs_review=false、`review-diff` 说 true、
  `brief auto` 退化为 change brief 并输出“uncommitted changes”；
  (F3) 28,818 条 `static_call_candidate` 中 core→codegraph-server/codegraph
  的 1,643 条有 1,630 条命中 `new`/`len`/`iter` 等通用名，不能用于跨 crate
  耦合；
  (F4) `bridge::language_for` 的 12 后缀白名单把 605 个 Kotlin/TOML/Bash
  实体标成 `unknown`（316+273+14+2），`status` 因此只报 7 种语言；
  (F5) vendored `cytoscape.min.js` 产生 104 实体/1,133 入边，Cargo.toml
  产生 273 个 config 实体并污染 fan-in；
  (F6) 3 个 Kotlin parser error 只有计数、没有文件路径；
  (F7) 每次 brief/status 全量哈希 2.5 GB（status 3m57s、review 2m38s、
  auto brief 6m02s），无 cheap mode；
  (F8) 仓库没有 `archmeld.map.txt`，E1/E2 map 面未自用；
  (F9) snapshot `partial`（1,828/8,458）与 index `complete`
  （13,979/13,979）是两个口径，brief 未同时展示；
  (F10) `archmeld --version`/MCP `serverInfo` 不含构建 commit，旧二进制
  只能靠文件时间发现。
  本次只做静态分析，未运行 build/test/runtime；未改产品源码、pin、
  registry 或锁文件。F1–F10 的修复已完成，见下方 2026-11-27 闭合记录。
- 自分析问题深挖（2026-11-26）：把 F1–F10 拆成 **P01–P25**，新增：
  P05 导出边 `resolved_by`/`is_direct` 被丢弃（18,716 条跨文件解析候选
  无法区分）；P06 5,264 条重复边静默折叠，另有 10 条 Contains 边消失而
  coverage 仍 complete；P07 bridge coverage=complete 与 evidence
  coverage=partial 并存；P10 brief 的 `confirmed` 实为 declared；P11
  1,268 个测试实体无 role 维度，Store 的 268 条 incoming 有 19 条来自
  测试；P12 151 个 module 名与 type/symbol 冲突且无 anchor；P13
  1,828 个捕获文件中 1,086 个从未 offer，4 个 >1 MiB 文件没有 file
  实体；P14 `examples/` 被默认排除，产品自己的 `archmeld_export` 示例
  不在图内；P15 40 个 `parse_source` 实现只有 4 条 implements；P19
  同一 HEAD 因 CRLF 产生不同 snapshot（72a5 vs 66aa）；P20 index 默认
  包含 untracked 而 status 不显示 origin；P22 关系证据是 artifact 级、
  无调用点位置；P24 MCP status 1.36 MB、review 5.4 MB 无分页；P25
  helper 缺 DLL 时退出码未解码、stderr 为空。根因归并为 R1 bridge 有损
  规范化、R2 capture/drift 双策略、R3 身份不绑定 VCS/工具、R4 读模型缺
  role/置信度/频次、R5 context 无优先级模型。修复顺序与验证方式见
  `docs/reviews/ARCHMELD-SELF-ANALYSIS-PROBLEMS-2026-11-26.md`。
- 自分析修复闭合（2026-11-27）：P01–P25 全部 verified，发行包已按当前源码重建并
  通过 B031 安装/clean-machine/VSIX 测试。修复提交 `5622b2a7`、
  `059c49e3`、`437880a7`、`dd124ca1`、`baa23829`；证据
  `docs/release-evidence/SELF-ANALYSIS-FIX-2026-11-27.json` 与
  `docs/evidence/self-analysis-fix-2026-11-27/`。
  - 最终快照 `sha256:46fd4d94506e977d0879e6c70f13c07b776f502c00e5fc4bc062f8e103bc9ac5`
    （HEAD `f36c9870`，1,868 文件，776 parsed），导出 schema 1.2，11,171
    实体、46,422 关系、4,986 折叠边；helper 为 568 MB debug / 84.9 MB
    Windows release / 85.2 MB Linux release，均 schema 1.2。
  - **P13 verified**：`#self-fix-server-indexer-tests-2026-11-27` 与
    `#self-fix-server-integration-tests-2026-11-27` 覆盖 `skipped_by_reason`、
    parser-error 路径、`max_files`/`max_depth`、include-dir；最终
    `skipped_by_reason` = exclude_pattern 10 / excluded_dir 49 / hidden 8 /
    too_large 2 / unsupported_extension 664，3 个 Kotlin 错误均带相对路径。
  - **P14 verified**：`#self-fix-export-tests-2026-11-27` 覆盖 1.2 `index`
    块；`examples/` 65 个实体；init/refresh 现在透传 index 的
    include/exclude/size/depth/tracked-only 参数。
  - **P15 verified**：跨文件 trait 两种文件顺序均产生唯一 `Implements`，
    同名 trait 不猜；自分析 47 条 implements，post-pass 新增 25，ambiguous=0。
  - **P04/P11/P12/P16/P20/P23/P25 verified**：
    `#self-fix-acceptance-cursor-2026-11-27` 最终 24/24；producer/call-site
    过滤返回 4 条 direct 站点且非 traversal 明确报错；`exclude_entity_roles`
    移除 test 与 config 引用；`::Store` 返回 type/symbol/module/external 且
    type 优先；status `files_origin={tracked:1868}`；auto brief
    `review_calls=1`；helper schema/version、缺 DLL 0xC0000135 与 exit-hint
    单测均覆盖。
  - **P17 verified**：提交真实 `archmeld.map.txt`（18 entries，23 confirmed
    refs，0 orphan/ambiguous）；`map check/status` state=ok，
    `brief(recipe=map)` ok，MCP `inspect(map_entry)` 非 absent。
  - 性能：status 7.98 s、review-diff 11.79 s、auto brief 14.43 s（旧报告
    3m57s/2m38s/6m02s）；review 分页 600 文件两页覆盖 600/600，最大页
    534,980 B（<1 MB）。
  - 发行：`dist/archmeld-cli-0.1.0-{windows,linux}-x64.zip` 与 VSIX 已重新打包；
    Windows 二进制 build commit `dd124ca1`，Linux CLI `af8fa2f9`、helper
    `49683c1d` dirty，
    packaging HEAD 为 `3116eb24`；`release-manifest.json` 记录 per-platform
    build/packaging commit 并标记 `release_status=provisional`。本轮不从 HEAD
    重新编译，旧包归档在 `dist/archive/`。
  - 保留项（explicit）：`codegraph-server --lib` 的 16 个上游 POSIX 夹具已按
    本轮计划改为平台绝对路径；5 ms `ai_query` 计时测试仍为上游 debug 抖动，
    未改 tolerance。`codegraph` 默认后端 lib 59/59、PHP 89/89、Python
    123/0/1、Rust 98 通过。B000 Ubuntu 套件复核、Ubuntu GUI/VS Code host 与
    macOS 仍是发布级延后项。
- 结构梳理（2026-11-27）：新增 `docs/INDEX.md`（单一导航与权威顺序）、
  `docs/adr/README.md`（ADR-001…016 与 017…060 的桥接索引）、
  `docs/evidence/README.md` 与 `docs/release-evidence/README.md`（证据分层与重跑规则）、
  `tooling/README.md`（35 个脚本的入口与约定），以及
  `docs/assessments/SELF-ANALYSIS-COMPLEXITY-2026-11-27.md`（复杂度度量与 T1–T4 收敛计划）。
  根 `AGENTS.md` 与 `HANDOFF_CHECKLIST.md` 的阅读顺序已指向该索引。本轮仅增加导航与说明，
  不改产品代码、测试期望、证据或冻结包；T2（工具原语收敛）与 T3（core 模块分组）待单独验收。
- 工具原语与 core 结构（2026-11-27）：`tooling/common.py` 收敛 ROOT/SHA-256/JSON/子进程原语，
  维护脚本改用共享实现；`archmeld-core` 将 `predicate`、`runtime`、`changeset`、`interpret`
  原地拆为子模块，并把 44 个模块移入 `evidence`/`change`/`trace`/`analysis`/`ops`/`surface`
  六组。组模块保持私有，根级 `pub use` 保留全部旧路径；`anchor`/`units` 收窄为 `pub(crate)`。
  决策记录为 `docs/adr/ADR-061-module-groups-and-re-exports.md`。`archmeld.map.txt` 已按
  snapshot `sha256:2f28e8bd…` 重写，`map check` 为 `state=ok`、`errors=[]`、23 条 confirmed refs。
  本轮不改契约版本、测试期望、证据或冻结包。
- 表面与证据治理（2026-11-27）：公开导出策略新增 `.sqlite3`/`.db`/`objects/**`/`.gz`/`.trace`
  与 E4a 原始 transcript 的 omit，并增加导出测试（9→10）；E4a 的 195 个 untracked
  `smoke/` 文件（5.1 MB）移到仓库同级 `_archmeld_evidence_archive/e4a-2026-11-25/`，
  带 `SHA256SUMS` 与 `SMOKE-ARCHIVE.md` 指针，51 个 tracked 路径未动；退役陈旧的
  `vs-extension/`（5 文件，0.13.1），在 `UPSTREAM_PATCHES.md` 记为 P018 并新增
  `docs/release-evidence/SURFACE-RETIRE-2026-11-27.json`。这是对“保留上游表面”纪律的
  明确偏离，按用户授权的 T4 归档/退役范围执行；tracked 证据与命令账本未移动。
- 验证（2026-11-27）：`test_lane.py --lane fast` 与 `--lane server` 通过；
  core+api 全量套件为 81 个测试二进制、273 passed / 0 failed（含 benchmark、t3_stress
  与全部 API integration tests）。`test_lane.py --lane full` 的第二组
  `codegraph-server --lib` 在 canonical 源码 RocksDB 重编阶段以 exit 120 中止，日志无
  测试失败、无错误文本，属于本机 16 GB 环境的重编限制；server 组已用 prebuilt RocksDB
  的 `--lane server` 复核通过。`cargo doc -p archmeld-core --no-deps`、`map check`
  （state=ok）、`doctor --json`（failed=0）、`upstream.py verify --skip-cargo`、
  `patches --check`、`reseal_pack --check`、公开导出与守卫自测均通过。

- Palimpsest 反馈实现（2026-11-28）：按六条反馈完成一轮证据与输出修正。
  - change brief：`findings` 只含 changed/added/deleted；新增 `context`、逐文件
    `gaps`、`budget`/omitted 计数；candidate incoming 不再升为 high；next action
    绑定 snapshot。证据 `brief.rs` 测试 10 项（含调用者 context、unmapped gap、
    预算截断）。ADR-062 / `contracts/archmeld/mcp-brief-budget.patch.json`。
  - review/diff provenance：新增 `provenance.base/candidate`（Git commit、head
    tree oid、content tree digest、config/environment/exclusions/policy、
    index-run analyser）、candidate dirty、tree_equivalent、base/candidate side
    标签；`diff_snapshots` 在 unchanged 路径也保留身份，并修正 relation-only
    变化仍报 unchanged 的问题。ADR-063 / `review-provenance.patch.json`。
  - 结构 diff：文件 move 按 blob digest 识别；relation 按稳定端点键 diff；
    有界路径收敛（depth≤4、expansion cap）标 hypothesis；`owns`/`writes`
    存在时报告 ownership，否则 coverage=none；entry points 明确 unavailable。
    `review-diff --candidate-snapshot` 支持 snapshot-to-snapshot。ADR-065 /
    `review-structural-diff.patch.json`；export 契约补充 Reads/Writes 等外部
    producer 可用词汇，并注明 CodeGraph 0.21.2 不产生它们。
  - architecture rules：`ArchitectureRule` 新增可选 `source` 与 `exceptions`；
    exception 按 violation key 匹配，报告 `excepted`/`unused_exceptions`/
    `exception_changes`；required rule 不伪装 passed。ADR-064 /
    `architecture-rule-exceptions.patch.json`；新增 revision 测试。
  - 成本与保留：`index`/`refresh`/`review-diff` 增加 timings；`diff_snapshots`
    增加 reuse/invalidation，`index_mode` 由 analyser 是否存在推导；
    `review-diff --persist` 写 `review_reports` 并 pin snapshots，
    `--report` 读取；`--freeze --persist` 把 changed/added 候选字节写入 CAS 并
    pin object，不创建 snapshot、不改 latest。迁移 0020；ADR-066/067。
  - 基准：`review_benchmark` 200 文件、3 候选、capture/review/diff；
    证据 `docs/evidence/perf-review-2026-11-28.json`，命令
    `#perf-review-2026-11-28-c`；明确不测 graph index/parse，且非增量。
  - 验证：`cargo test -p archmeld-core --lib` 36 passed；brief 14、diff_review 6、
    blueprint_rules 4、bridge_import 10、drift_policy 3、drift_recovery 3、
    mcp_stdio 1、scenario_http 4、CLI 9 均通过；`cargo check -p archmeld-core
    -p archmeld-api --all-targets --locked --offline` 通过；`cargo doc -p
    archmeld-core --no-deps` 通过；`test_lane.py --lane fast` exit 0（94 s，
    命令 `#closure-fast-lane-2026-11-28-c`）。未运行完整 `test_lane --lane full`。
  - 限制：增量索引未实现；freeze 只覆盖 changed/added 文件；真实 read/write
    证据仍依赖外部/未来 producer；reviewer study 只有协议，未执行。

- 完整闭合（2026-11-28，HEAD `fd5c8758`）：在 Palimpsest 反馈闭合之上完成
  Tier A + human evidence + I1 增量解析，并重建发布证据。
  - MCP status：`s2` 游标绑定 project/base snapshot/workspace 内容/页大小，
    changed/added/deleted 独立分页；辅助 freshness 数组计数 + top-20。
    `mcp.rs` 单测 6 项（1000 changed 分页可到底、数组独立游标、换 workspace/
    snapshot 拒绝旧游标）。
  - brief：四配方统一 `confirmed/candidate/unknown/stale/findings/context/gaps`；
    `declared` 保留别名；finding 带 `confidence`；map 应用 findings/gaps 预算，
    invalid map 有 findings、missing 有 gaps；project/change/map 顶层都有
    coverage/verification/budget。`brief` 测试 15 项。
  - review report：`review-report list|delete`；8 MiB 上限；报告与 pins 同事务；
    读取校验 output digest 与 base/candidate/mode/report_id 身份；删除释放
    snapshot pins 与不再被引用的 freeze pins；GC 把报告内 `blob_digest` 当根。
    report 单测 3 项 + `diff_review` 生命周期测试。
  - provenance：非 git `git_state=unavailable/dirty=null`；子目录输出
    `head_tree_scope=workspace_subtree` 与 subtree oid；快照 diff 无 workspace
    时 `head_tree_basis=unavailable_no_workspace`；同 digest 多组改名标
    `ambiguous_move`；同快照 early-return 加 schema 且 paths coverage=not_run。
  - rules：custom_contract key 含 assertion/limit；exception_changes.changed
    比较 id/introduced_revision/reason/scope_ids/expires_revision/source；
    重复 rule id 拒绝；path result cap 与 expansion cap 分开报告；ADR-064 与
    contract patch 写明 scope_ids 为 audit-only。
  - human evidence：`archmeld evidence import-human`；只写
    `kind=human/basis=human/resolution=declared`，attestation 入 CAS，
    scope/entity/anchor 校验，幂等 relation id；structural diff 显示
    `basis=human` 的 owns/writes。ADR-069 + contract patch + 3 项测试。
  - I1：稳定 `<state>/index-work/<project>` 物化 + 项目级 persistent CodeGraph
    + IndexState 续用；删除扫描；导出 manifest 增加
    `index_mode/files_reused/files_deleted/storage/state_loaded`；失败回退
    in-memory 全量并清空 IndexState；退出前 flush 持久化节点/边计数器
    （首次记录暴露的边计数器覆盖缺陷）。ADR-070。
  - I1 验证：`tooling/verify_incremental_index.py` 用真实 helper 跑
    full → 1 文件变更 → 删除 → 改名 → 坏图回退；所有 checks 为 true
    （节点/边集合与全量一致、删除路径消失、rename 新路径出现）。
    命令 `#i1-incremental-2026-11-28-b`；首次 `#i1-incremental-2026-11-28`
    exit 1 保留为缺陷记录。
  - 验证：targeted core+api 套件 exit 0（`#closure-targeted-tests-2026-11-28`）；
    fast lane exit 0（`#closure-fast-lane-2026-11-28`）；AT067 evidence lane
    四组 + verifier 在 HEAD 通过（`b030-*-perf-20261128-012425`）；
    `doctor --json` failed=0（`#doctor-2026-11-28-e`）；patches/reseal/
    upstream verify 通过；B031 CLI/container 安装、clean index、report、
    headless Chrome 通过（`#test-release-2026-11-28-d`，AT068=partial：
    VSIX 因本机无 VS Code 记 blocked_external）；双平台二进制在
    `fd5c8758` 重建且 commit_consistency=true（`#package-release-2026-11-28-d`）。
  - 保留：Ubuntu GUI/VS Code host 与 macOS 为 R1 之外（不支持/未测试）；
    VSIX 已在本机 D: 的 VS Code 上真实安装/列出/卸载通过（AT068 passed）；
    agent reviewer pilot 已跑 12 个 pi durable session（B 6/6、A 3/6，
    A 有 2 个把 candidate 说成 resolved），证据
    `docs/evidence/reviewer-pilot-2026-11-28/`；这不是人类研究，仍需两名
    人类 reviewer 才能做人类结论；
    B000 Ubuntu 套件本轮未重跑（上游 pin 未变），沿用既有证据；
    full lane 以 --jobs 1 尝试：core+API 共 82 个测试二进制 0 failed，随后
    codegraph-server --lib 的 canonical source-RocksDB 编译因 16 GB 主机页面
    文件不足（os error 1455）中止；记 blocked_external，证据
    docs/evidence/full-lane-2026-11-28/，不声称 full lane 通过。

- 自分析复跑（2026-11-28，HEAD `e3f9ad2b`，快照
  `sha256:df7eb174e9700e0865843b6f05da7c0d466c20ee69beee8496e0ef0449143f15`）：
  在干净工作树上用 `fd5c8758` 构建的 release 二进制执行
  `index --include-dir examples` → `status` → `self_analysis_acceptance`，
  **24/24 passed，0 failed**。指标：2017 文件、11,286 entities、47,531
  relations、47 implements（25 deferred resolved，0 ambiguous）、69 个
  examples 实体、803 个解析文件（rust 576 / python 74 / typescript 53 /
  kotlin 39 / toml 49 / bash 8 / cpp 4）、0 diagnostics、3 个 Kotlin
  `jetbrains/` parser error 路径；index_mode=full_parse（首次），64.3 s；
  acceptance 19.9 s。证据 `docs/evidence/self-analysis-2026-11-28/`，命令
  `#self-analysis-2026-11-28-clean`。首次手工运行 22/24：examples 被默认
  exclude_dir 排除、status 看到 run_cmd 自身追加的 commands.ndjson；已由
  `tooling/self_analysis_run.py` 在干净树内先观察、再追加记录修正。

- 自架构审计（2026-11-28，HEAD `e3f9ad2b`）：结论是**功能无已知失败**
  （24/24 自分析、fast lane、B031/AT067 通过），但存在结构性债务：
  `Store` god object（`store/mod.rs` 1,567 行、44 个 pub 方法；store 外
  19 个文件共 87 处直接 SQL）；`cli.rs` 3,054 行/22 个顶层命令（25 个
  叶子）、`api/lib.rs` 1,862 行/57 handlers；`CoreError` 物理上曾位于
  `surface/error.rs`（本轮已移至 `src/error.rs`；42 个文件使用）；8 份
  `short_hash`、2 份 content-tree
  digest、三套 diff 摘要；
  233 个含 `Value` 的函数签名；10 个 300–650 行的核心函数；测试外 67 个
  `unwrap/expect`（context 10、runtime import 8、claims 8）。Rust
  `use crate::` 模块图**无环**（无 SCC），`evidence` 是 hub（ops 18、
  change 17、surface 14、analysis 9）；`static_call_candidate` 图出现的
  61 文件 SCC 含 `fs::rename → lsp::rename`、`drop` 等误配，不能当作架构
  环证据。详细证据与分级整改建议见
  `docs/assessments/SELF-ARCHITECTURE-AUDIT-2026-11-28.md`。

- 结构债整改 P0–P2（2026-11-28，ADR-071）：先修 **SCIP length-delimited
  整数溢出**（恶意 varint 可让导入进程 panic；现返回 `invalid input`），
  再把 `CoreError` 移到 `src/error.rs`、统一 `hash::short_*` 与
  `snapshot::content_tree_digest`、移除 `mem::forget` 无效调用，并加固
  runtime import / predicate / blueprint / context 的不可信输入 unwrap。
  `Store` 增加 idempotency、snapshot file、latest-revision 类型化入口，
  store 外 `INSERT INTO idempotency` 从 18 降到 0，单行 `store.conn` 从
  87 降到 71，`tx.*` 从 70 降到 61。入口拆分：`cli.rs` 3,054 → 64 行
  （`src/commands/<domain>.rs`），`api/lib.rs` 1,862 → 350 行
  （`src/routes/<resource>.rs`）；clap 命令树测试固定 22 个顶层命令与 7 个
  嵌套叶子。大函数：`check_rule` 626 → 32、`diff_snapshots` 427 → 106、
  `create_context_pack` 650 → 148、`change_brief` 531 → 228（160 行是
  警戒线，不作为硬门禁；剩余为输出组装与预算尾部，记入 REMAINING）。新增
  `tooling/check_architecture_debt.py` 并在 fast lane 做单调 ratchet；
  基线 `docs/assessments/DEBT-BASELINE-2026-11-28.json`。证据命令
  `debt-phase1-fast-2026-11-28`、`debt-phase2-fast-2026-11-28`、
  `debt-phase3-fast-2026-11-28`、`debt-phase4-fast-2026-11-28` 均在
  `baseline/commands.ndjson`。完整设计见
  `docs/adr/ADR-071-internal-structure-maintenance.md`。
  - 复核：evidence lane `debt-phase5-evidence-2026-11-28-b` 通过（B030
    四份 gate JSON 在新 HEAD 重跑，状态仍为 passed/verified）；clean-tree
    自分析 `debt-phase5-self-analysis-2026-11-28-f` 为 **24/24**
    （HEAD `95a83c73`，snapshot `sha256:ffcb025e…1a0a56`，2,078 files /
    11,405 entities / 47,895 relations，index 60.1 s，acceptance 21.5 s；
    证据 `docs/evidence/self-analysis-2026-11-28-f/`）。runner 最初在
    `status` 之前写证据文件、导致其把自身输出算作 added（b–d 为 23/24），
    已改为在 `status` 之后写并把最终产物放在 workspace 外；失败记录保留。
  - 公开快照：2026-11-28 从私有 `6ec79a37` 脱敏导出本切片（2,075 文件 /
    省略 43，`verify-export` passed、unclassified=0；私有数据集标识经未跟踪
    map 替换，SCIP 索引沿用上一份已中性化公开导出），作为单快照提交
    `8e69b716`（父 `bf6e4a6f`，tree `352019e6…`）推送到
    `public-snapshot-2026-11-28`；PR 4 以 merge commit `8582d17c` 合并进
    `origin/main`，合并后删除该分支，guard 与 PR review 均 success。证据
    `docs/release-evidence/PUBLIC-SNAPSHOT-2026-11-28.json`；命令
    `#public-snapshot-2026-11-28-merge`、`#public-snapshot-2026-11-28-remote`。
  - 暴露面结构分析（2026-11-28）：MCP 为 8 个只读工具（17 个契约工具中
    10 个需外部 grant、`approval_exposed=false`）；CLI 22 个顶层命令
    （无 approve/apply/gc/prune）；HTTP 62 条路由/65 个操作是唯一决策面。
    唯一被强制的“人类确认”边界是 `archmeld-serve` 的 bearer token，
    approval 只记录 `actor` 字符串，不验证身份。认知负担来源（帮助未分组、
    两个 capabilities 同名不同义、openapi 设计契约 43 个操作与现役 65 个
    操作不一致、scenario grant 为自述、token 全权、继承的上游工具文档
    并存）与建议 R1–R6 见 `docs/assessments/SURFACE-MAP-2026-11-28.md`；
    待办与关闭条件见 `docs/REMAINING_BLOCKERS.md` 第 1.3 节。本轮无代码与
    契约变更。
  - 暴露面社区调研（2026-11-28）：核验 MCP 规范（annotations 仅为
    hints，客户端须视为不可信）、Claude Code 六种权限模式（v2.1.283+
    交互式默认 auto + classifier，plan 模式强制）、GitHub Copilot（agent
    不能批准/合并自己的 PR，发起人也不能批准）、Stripe agent key（自动受
    approval rules 约束），并汇总 Terraform saved plan、K8s server
    dry-run、AWS 权限求交、Flyway checksum、NIST CM-5(4)、clig.dev 摩擦
    分级、GitHub MCP / Supabase / Cursor-Jira / mcp-remote CVE 等实践与
    事故。结论：ARCHMELD 的只读 MCP、工件绑定审批、handle 授权、dry-run
    默认已对齐；差距集中在决策凭证粒度——需要“读/写分凭证”和
    “批准者 ≠ 执行者”。详见
    `docs/assessments/SURFACE-PRACTICES-2026-11-28.md`；未验证项已在该文
    标注。仍无代码与契约变更。
  - 工具生态调研（2026-11-29）：按“代码证据工具”生态位核验 LSP（rename
    返回 WorkspaceEdit，applyEdit 是 server→client 且由客户端执行）、
    gopls MCP（8 个工具全只读，rename 也只返回 edits）、SCIP/Sourcegraph
    （索引工件与上传/发布分离，MCP 只读且需 mcp scope 与 MCP#ACCESS）、
    Semgrep（默认只扫描、--autofix 显式、MCP 无 autofix 且限制 workspace
    内路径）、filesystem/GitHub MCP（--read-only 从注册表摘除，且优先于
    显式工具选择）、Serena/Git MCP/Postgres（只读不是沙箱的反例）、CLI
    check/write 与退出码约定（prettier、git diff --exit-code、semgrep
    0/1/2、terraform plan -detailed-exitcode）。结论：ARCHMELD 形态接近
    gopls/SCIP，只读 MCP 与工件绑定审批正确；作为工具最缺的是 CI 退出
    契约（review-diff/map check/status），其次是启动时根绑定与 scenario
    门禁；token 分层仍要做但排在其后。详见
    `docs/assessments/TOOL-ECOSYSTEM-PRACTICES-2026-11-29.md`；待办与顺序
    见 `docs/REMAINING_BLOCKERS.md` 第 1.3 节。仍无代码与契约变更。
  - REA 案例研究（2026-11-29）：按用户指定的 morluto/rea（v6.10.1，MIT，
    TypeScript，2026-11-28 时 481,869 stars / 116,966 forks）核验其工具
    设计。要点：一个 CLI + 一个 MCP 共享 workflow；工具按 inspect/search/
    trace/compare/workflow/observe 分形状，不混 discovery/execution/mutation；
    效果以机器可读 flags 声明（readOnlyHint 含 session state、
    destructiveHint 覆盖 executesForeignCode/mutatesDevice、
    launchesProcess/writesFilesystem），并明确“不做逐调用授权，确认由 MCP
    宿主负责”；只有 setup 有 plan + 审批（`planned` 0、`cancelled` 0、
    `needs_confirmation` 1，检测不等于许可，写前再检查）；不可信目标内容在
    `_meta.provenance.untrusted_content` 标记且错误也带；结果返回 canonical
    Evidence + structuredContent + evidence_id；admission limit 与 delivery
    budget 分开；安全边界自述“不是 sandbox，也不是多租户授权服务”。
    对 ARCHMELD 的可采纳项 E1–E7（effect manifest、`_meta` 标记、检查类退出
    契约、init plan、admission/delivery 文档、非目标声明、structuredContent）
    见 `docs/assessments/REA-CASE-STUDY-2026-11-29.md`；待办已入
    `docs/REMAINING_BLOCKERS.md` 第 1.3 节。仍无代码与契约变更。
  - 只读 MCP 面评审（2026-11-29）：在真实账本（2,078 文件 / 11,405
    entities / 47,895 relations）上测量并对契约逐字段核对。架构合格
    （8 个只读工具、快照绑定、cursor 绑定、source 只读 CAS、context
    4k token 预算），但实现一致性不足：initialize 无条件返回 MCP
    2024-11-05 且传输为手写 JSON-RPC（契约却写官方 SDK + 协商）；
    source.max_bytes（schema 64k/default 4k vs MCP 默认 200k、core 上限
    1MiB）与 context.budget_tokens（schema 1MiB/default 200k vs core
    128..=64k）互相矛盾；inspect(snapshot) 一次返回 571,644 B（约 140k
    tokens），source 默认 200KB，query 无字节预算，status/review full
    绕过预算；错误结果不带不可信标记，_meta 无 provenance；inspect/review
    不能指定 project_id，next_actions 不带 scope；审计缺耗时/结果大小/
    scope/request id；整块读 blob。改进分 P0（协议协商、schema 单一来源、
    统一交付预算、_meta 标记）到 P2（文件窗口、范围读取、路径脱敏、
    进度/取消）。详见
    `docs/assessments/READ-ONLY-SURFACE-REVIEW-2026-11-29.md`；待办已入
    `docs/REMAINING_BLOCKERS.md` 第 1.3 节。仍无代码与契约变更。
  - 已实现未暴露盘点（2026-11-29）：静态比对 core/CLI/HTTP/MCP 四个面，
    发现 7 项高价值只读能力已实现且有测试但 MCP 拿不到：快照内文件窗口
    （`read_source_file` + `POST /v1/source/file`）、运行时时间线/摘要
    （HTTP，契约已声明 `runtime_run` 但 inspect 未接）、架构 check/diff
    （HTTP）、changeset diff（HTTP）、investigation 读取（HTTP）、
    map check/status（CLI）、持久化 review report 读取（CLI）。另有 9 项
    只读运维能力仅 HTTP（drift/retention/lease/interrupted/events/
    verifications 列表/changesets 列表/scenario get/provider capabilities），
    建议折进 status 或保留 HTTP。写/决策/执行/密钥面已在 core/CLI/HTTP
    实现但未进 MCP，判断为正确。发现契约过度声明：`archmeld_analyze`
    映射的 `startAnalysis` 在 core/CLI/HTTP 都没有实现，capabilities 却
    标为 `requires_grant` 并声称“via HTTP API or local CLI”；另
    `context.non_goals`/`changeset_id` 在 core 可用但 schema 未广告，
    `list_roots`/`list_sessions` 仅测试可达。建议 E1–E10（文件窗口、
    runtime run、review 扩展、arch 检查、investigation、map、report、
    roots/sessions、capabilities 真值、surface 覆盖测试）。详见
    `docs/assessments/IMPLEMENTED-NOT-EXPOSED-2026-11-29.md`；待办已入
    `docs/REMAINING_BLOCKERS.md` 第 1.3 节。仍无代码与契约变更。
  - 暴露面改进实现（2026-11-29，ADR-072）：MCP 升级为 dual-era——
    legacy `initialize`（2024-11-05 / 2025-06-18）+ modern `2026-07-28`
    （`_meta`、`server/discover`、`-32022`、`resultType`、`ttlMs`/
    `cacheScope`），成功与错误结果都带 `_meta.provenance.untrusted_content`；
    `structuredContent` 与 `outputSchema` 生效。`archmeld_context` 在 MCP
    下改为不写 CAS（保留 `context_digest`、省略 `pack_artifact`），
    `readOnlyHint`/`write_access=false` 现在为真。预算：`inspect` 默认
    summary + `max_items`/`max_bytes`/`cursor`，snapshot files 与 change
    operations 可分页；`status`/`review detail=full` 输出 effective 上限与
    truncated；`source` 默认 16,000 B；review diff 有总上限。能力：source
    支持快照相对 path/line 文件窗口；review 支持 candidate snapshot、
    changeset diff、report_id/list_reports；inspect 新增 investigation 与
    runtime_run；新增第 9 个只读工具 `archmeld_check`
    （architecture/architecture_diff/map）；status 增加 roots/sessions 与
    `include_ops`（lease/interrupted/drift/retention/events）。契约升到
    1.1（18 个声明工具、9 个实现、新 OpenAPI operation 与
    `surface-coverage.json`），`check_pack.py` 上限 20、S11 同步；
    `reseal_pack.py` 写入 137 文件并包含 manifest 校验和。
    `archmeld_analyze` 标为 `not_implemented_anywhere`。验证：
    `mcp_stdio` 3 项（含 dual-era、context 无 CAS、文件窗口、分页 inspect、
    review 来源、map check、status ops）、`security_mcp`、`onboard` 6 项、
    core `source_file_api`/`runtime_timeline`/`changeset_stage`/
    `context_pack`/`blueprint_rules`/`interpretation`/`cognition_map`
    全部通过；`check_surface_coverage.py` 通过（9 tools / 13 kinds / 34
    HTTP read ops）。`check_pack.py` 除遗留的 `AT067 passed`（HEAD 已存在，
    与本切片无关）外全部通过。命令
    `#mcp-surface-tests-2026-11-29`、`#surface-coverage-2026-11-29`、
    `#pack-reseal-check-2026-11-29`、`#surface-fast-lane-2026-11-29`。
    仍保留 REMAINING 第 1.3 节的 CI exit contract、approver 分离、help
    分组、contract-vs-router、token 分层等后续项。

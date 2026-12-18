# SQLite与对象库实现映射

这是逻辑schema/约束，不是已经部署的SQL。B003生成迁移，使用SQLite外键、WAL、单写队列，运行真实崩溃测试。JSON payload采用版本化Schema；查询高频字段单独列，不为方便把全部图只存一个大JSON。

| 表 | 主键/唯一性 | 关键列、索引与引用 |
|---|---|---|
| projects | project_id | mode,revision,current_snapshot_id,config_digest,root_mapping,state |
| snapshots | snapshot_id | project_id,config/environment/exclusions_digest,manifest_artifact,stable,created_at,payload_format；manifest_artifact 是新格式的压缩权威清单，payload_json 仅保留旧格式或小头部 |
| files | snapshot_id,path | blob_digest,size,role,origin,executable；FK snapshot、artifact |
| generations | project_id,snapshot_id,adapter_id,run_id | status staging/published/failed,final_seq,coverage；published完整scope不能被半批覆盖 |
| entities | project_id,snapshot_id,entity_id | config,kind,language,qualified_name,payload；新快照基础图在 snapshot_graphs，实体表只存 delta 行 |
| backend_mappings | project,snapshot,adapter,run,backend_id | entity_id；非全局唯一ID |
| entity_mappings | project,before_snapshot,after_snapshot,mapping_id | before/after实体、basis、evidence、候选冲突；跨版本映射不静默强合并 |
| evidence | project,snapshot,evidence_id | kind,producer,artifact_digest,coverage,freshness；原件不可变 |
| relations | project,snapshot,relation_id | source_id,target_id,kind,basis,resolution,config；双向邻接索引 |
| relation_evidence | project,snapshot,relation_id,evidence_id | 复合FK强制同快照；runtime跨记录引用保留其原来源 |
| claims / claim_support | project,claim_id,revision | snapshot,status,text,producer；support/counterevidence单独关联 |
| architecture_models / memberships | project,model_id,revision | layer,status,snapshot,model_artifact；组件/成员可多归属 |
| scenarios / runtime_runs | project,id | scenario版本/输入/runner；run的build/snapshot/binding/clock/raw artifact |
| contracts / plans | project,id,revision | contract_digest/frozen，plan_scope manifest digest/status |
| changesets | project,id | revision,base/result_snapshot,plan/step,contract_digest,state,prepared_digest |
| change_operations | project,change_id,sequence | op,path,destination,pre/post/content；记录每步应用状态 |
| approvals | project,id | target_kind,target_id,target_digest,actor,decision,capabilities,expiry；不原地改审批历史 |
| verification_runs / check_results | project,verification_id[,check_id] | exact snapshot,contract,toolchain,start/end,verdict；grant_id/cancel_requested_at 绑定撤销取消；check unique |
| artifacts / artifact_refs | digest / owner_type,owner_id,digest | size,type,encoding,created_at,artifact_kind；GC按refs、manifest子节点和活跃任务根遍历 |
| execution_grants | project_id,grant_id | kind,workspace_handle,snapshot_id,issued_by,reason,scope_json,created_at,expires_at,expires_source,policy_exception,renewed_from,revoked_at；TTL/管理员例外可审计 |
| scenario_runs | project_id,run_id | snapshot_id,config_digest,manifest_json,exit_code,timed_out,stdout/stderr,created_at,grant_id,state,cancel_requested_at；运行中可被撤销取消 |
| jobs / tool_runs | project,id | operation,state,revision,runner_digest,limits,exit,logs；stdout/stderr原件 |
| events | project,sequence | event_id唯一,type,payload,object refs；同业务写outbox事务 |
| idempotency | project,operation,key | request_digest,state,result；相同键异内容拒绝 |
| writer_leases | project | owner,fencing_token,expiry；fencing递增防旧持有者写入 |
| snapshot_graphs | project_id,snapshot_id | manifest_digest 与基础/overlay 计数；内容寻址图段清单 |
| working_copies | working_id | kind,project_id,owner,path,state,bytes,expires_at；生产工作树/失败沙箱的登记与过期回收 |
| storage_policy | scope,key | value_json；生命周期 TTL、缓存上限和可选状态预算 |

## 原子边界

导入：批次落staging与临时对象 → 校验全量来源/引用/coverage → 一事务发布generation和事件。对象先落稳定存储再引用；提交失败未引用对象后续GC。文件系统和DB不是同一事务，启动doctor检测孤儿/缺失，绝不能当正常完整。

应用：DB创建prepared与preimages → 审批登记 → 持久journal标apply intent → 每文件hash/link重查与替换、逐步记录 → 实际快照 → required验证 → acceptance。进程终止后根据journal检测中间状态，不能仅依据DB状态声称文件全部更新。

SQLite事务不执行长时间外部编译/模型请求，不持数据库锁等待Agent。source/Trace大对象不塞BLOB反复复制。backup走SQLite一致快照+引用对象manifest，不能在WAL工作中只复制主db文件。

FTS和后端RocksDB是可重建派生缓存，不影响核心证据权威。多版本数据访问受project+snapshot限定；即使entity_id一样也不能跨快照拼接。

## 产物生命周期与按需读取（2026-12-19）

- **产物注册表**：所有持久产物必须归入注册的 `artifact_kind`：`source_blob`、`snapshot_manifest`、`snapshot_file_index`、`graph_manifest`、`graph_chunk`、`graph_overlay`、`runtime_trace_manifest`、`runtime_chunk`、`runtime_native`、`export_proof`、`export_chunk`、`evidence_artifact`、`verification_artifact`、`report_bundle`、`backup_bundle`、`audit_export`、`working_copy`、`helper_cache`；未归类字节在 `storage status` 显式暴露。
- **唯一权威 + 共享视图**：新快照的完整文件清单只作为压缩 CAS manifest 权威；`snapshots.payload_json` 只存不含 `files` 的小头部，`files` 表是可从 manifest 重建的派生 SQL 索引。新快照图由 version-2 内容寻址段组成：实体/关系 chunk 规范化去重，per-bucket sidecar 与 bloom 定位信息写入清单，`summaries` 提供语言/类型/解析等聚合；热读使用按块 digest 共享的字节有界 LRU 缓存。
- **归一化 trace 与导出证明**：新导入的 runtime trace 只写一个 `runtime_trace_manifest`（`runtime_runs.artifact_format=manifest-v2`）及其 span/link/metric `runtime_chunk`，chunks 按 digest 跨 run 共享；`runtime_*_chunks` 表仅为旧行双读保留，新导入不再写入。bridge export proof 按稳定行边界做内容定义分块（`export_chunk`），manifest 记录顺序、偏移、总长与原始 NDJSON `content_digest`，未变化区域跨 run 共享；`evidence.artifact_digest` 指向 manifest，读取方经 `resolve_export_proof` 精确重组原始字节，旧压缩整包仍可读。
- **工作副本有生命周期**：ChangeSet staging、验证/场景 sandbox、report/index 临时树登记 `working_copies`，正常完成释放，失败保留带 TTL；维护命令仅删除登记在 state root 内且过期的路径。helper 缓存和审计导出由 `storage_policy` 的容量/TTL 控制。
- **生产方自闭环**：`import_batch` 成功发布或 abort 后自行 checkpoint/reclaim；`create_backup` 复制 `artifacts` 索引中的现有 CAS 对象（跳过未索引孤儿与不存在的非 CAS 摘要），保持完整账本备份语义；GC 通过 `artifact_kind` 展开 version-2 manifest 的 chunks/indexes。
- **执行授权与取消（schema 30）**：scenario 默认 TTL 1h/上限 7d，verification 默认 24h/上限 30d；超限或 no-expiry 需要 admin 能力并记录 `expires_source`/`policy_exception`，续期生成新 `grant_id` 并记录 `renewed_from`。`revoke` 在一个事务中标记 grant 并写入活跃 scenario/verification 运行的 `cancel_requested_at`，返回 `affected_runs`/`cancelled_count`；跨进程 watcher 轮询账本，先温和终止 2s 再强制清理进程树，被取消的验证检查绝不通过。
- **预算与账目**：`storage status` 由 registry 驱动，报告 `artifact_kinds`、`working_copies`、`unclassified_paths/bytes`、`graph_chunk_cache`、磁盘余量与阈值 warnings；`storage policy` 配置 TTL/缓存/可选硬预算；`storage maintain` 执行过期工作副本、audit export、超预算缓存、GC 和页回收。

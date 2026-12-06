# roq 开发守则

只读数据库查询 CLI（MySQL / Oracle 双引擎，Rust 单二进制）。安全是产品本体：**任何改动不得削弱三层只读保障**。
语言约定：CLI 可见文本、代码注释、CLAUDE.md、SKILL.md 一律中文；代码标识符英文；
**README 为双语对照**（`README.md` 英文默认门面 + `README.zh-CN.md` 中文版，顶部互链，改动必须两份同步）；
CHANGELOG 与 docs/ 下的说明文档默认英文；`docs/superpowers/` 是开发过程文档（设计/计划），**仅本地保留、不得提交**（已 gitignore，不要用 `-f` 加入），中文书写即可。

## 常用命令

- `cargo test` —— 改任何代码前先跑，提交前必须全绿（含闸门注入负例）
- `cargo install --path .` —— 更新本机 PATH 上的 roq（~/.cargo/bin；仓库根目录不放二进制副本，避免双份不同步）
- 发版：改 `Cargo.toml` 版本 → 推 tag 前先预演三平台（非 Windows 测试本机跑不到）→ `git tag vX.Y.Z` → push tag，CI 自动三平台构建并挂 GitHub Releases

## 红线（改动需最严格审查）

1. `gate.rs` 是安全核心，**fail-closed**：拿不准一律拒绝；修改闸门必须附带注入负例测试
2. 禁词扫描是词边界匹配（`update_time` 不误伤）；字符串字面量含禁词会被拒——这是有意行为
3. 多语句检测引号/注释感知；块注释一律拒绝（防 `/*! */` 版本注释注入）；`EXPLAIN ANALYZE` 拒绝（会真实执行）
4. 审计日志与结果存档**不可关闭**——这是只读工具的存在意义。有意例外：审计日志因环境原因（目录/文件被占用、磁盘满、取不到家目录）写入失败时，仅向 stderr 告警、查询照常执行（尽力而为，不 fail-closed），避免杀软/同步盘等偶发问题打断日常查询；不得借此新增任何关闭审计的开关
5. 快捷子命令（tables/schema/columns/explain）只生成 SQL，必须走同一条闸门+审计+存档链路，不得绕过；连接层 `RoqConn::query` / `query_first_string` 只接受 `GatedSql`（字段私有，仅 `gate()` 能构造），不得新增接受裸 `&str` 的查询入口
6. `skill/roq/SKILL.md` 由 `include_str!` 嵌入二进制，**不得写入本机路径或内网库拓扑**（仓库公开分发）

## 模块速览

| 文件 | 职责 |
| --- | --- |
| `cli.rs` | 参数解析与用法文本（手写解析，未知 flag 直接报用法错误） |
| `shortcut.rs` | 快捷子命令意图（`Shortcut`）与按引擎物化 SQL；只生成 SQL，生成后必须走闸门 |
| `config.rs` | profile 加载（`~/.roq/profiles.d` 一项目一文件，跨文件同名节报错） |
| `gate.rs` | 本地只读闸门（白名单/多语句/禁词/注释，按引擎分流方言），产出 `GatedSql` |
| `conn/` | 连接适配层：`mod.rs` 放 `RoqConn`、MySQL 建连与会话只读断言，`oracle.rs` 放 Oracle 建连与按列类型归一；对外只见 `RoqConn` |
| `query.rs` | 执行编排：取行、输出、存档与审计 |
| `dpapi.rs` | Windows DPAPI 密码加解密（仅 Windows 编译） |
| `render.rs` | tsv/json/csv 渲染与行数、单元格限额 |
| `audit.rs` | 审计日志（月度 jsonl），以具名字段的 `AuditEntry` 构造 |
| `archive.rs` | 查询结果全文存档（TSV，项目目录优先） |
| `cmd_config.rs` / `cmd_log.rs` / `cmd_skill.rs` / `cmd_diff.rs` | config / log / skill / diff 子命令 |
| `cmd_config_migrate.rs` | `config migrate`：历史明文密码就地转 DPAPI 密文（只改 `password=` 行、写前解密校验、幂等） |
| `skill/roq/SKILL.md` | AI 使用技能规范源，随二进制分发（`roq skill install`） |

## 约定

- 新子命令遵循 `cmd_*.rs` 模式：解析在 `cli.rs`、执行在 `cmd_*.rs`、`Result<String, String>` 统一出口打印
- 退出码：0 成功 / 1 用法配置错 / 2 闸门拒绝 / 3 连接执行错 / 4 diff 比对不一致
- 防覆盖类写操作（config add、skill install）一律拒绝静默覆盖，回读校验

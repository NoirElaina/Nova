# 第二阶段方案 A：Nova SSH 远程工作区计划（100% 对齐 `openai/codex` `exec-server` 架构）

> **状态**：规划归档（暂未实施）。

---

## 一、核心原则：严格对齐 `openai/codex` 分层

保留本地控制面（`history.db`、AES-256-GCM 加密 API Key、Skills、Agent Bundles、LLM 请求留在本地 `nova-core`，绝不向远端传密钥），完整复刻 `openai/codex`（`codex-rs`）的远端执行分离架构：

1. **执行与文件服务独立化（`crates/nova-exec-server-protocol` + `crates/nova-exec-server`）**：
   * 对应 Codex 的 `codex-exec-server-protocol`、`codex-exec-server` 与 `codex-exec-server-cli`。
   * 远端仅运行轻量纯执行二进制 `nova-exec-server`（无 SQLite、无 LLM HTTP、无 Keyring、无桌面依赖），支持 Codex 同款两种监听传输：
     * `--listen stdio` / `stdio://`
     * `--listen ws://IP:PORT`（支持 `resumeSessionId` 断线接回运行中进程）
   * 同步在 `crates/nova-cli` 挂载 `nova exec-server` 子命令，并独立产出跨平台静态可执行文件（如 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`）。
2. **复用系统 OpenSSH（`StdioCommand` + 可选 SSH 隧道）**：
   * 对应 Codex `ExecServerTransportParams::StdioCommand`（`program = "ssh"`、`args = [..., "<remote-bin> --listen stdio"]`）与 `WebSocketUrl`。
   * 桌面端通过**一条长驻 `ssh` 子进程**复用所有 `fs/*` 与 `process/*` JSON-RPC，兼容 `~/.ssh/config`、`ProxyJump`、`ssh-agent` 与 `known_hosts`。
3. **双 Trait 解耦 + `PathUri` 统一路径模型**：
   * **`ExecutorFileSystem`**：`LocalFileSystem` vs `RemoteFileSystem`（基于 `file://...` `PathUri`，区分 POSIX / Windows 规则）。
   * **`ExecBackend` / `ExecProcess`**：`LocalProcess` vs `RemoteProcess`（流式 `Output` / `Exited` / `Closed` 与按 `seq` 增量重放）。

---

## 二、模块改造拆分

### 1. `crates/nova-exec-server-protocol`（对应 `codex-exec-server-protocol` + `codex-utils-path-uri`）
* **`PathUri` 与 `PathConvention`（`Posix` / `Windows`）**：跨平台 `file:` URI 词法解析、盘符规范化、安全 `join`/`parent`/`basename`。
* **JSON-RPC 2.0 协议方法**：
  * 握手与环境：`initialize` / `initialized`、`environment/info`、`environment/status`
  * `EnvironmentInfo`：`executorVersion`、`platformOs`（`"linux" | "macos" | "windows"`）、`shell`（`{ name, path }`）、`cwd`、`userHomeDir`、`tempDir`、`rgPath`、`capabilities`
  * 文件原语（`fs/*`）：`fs/readFile`、`fs/writeFile`、`fs/open` / `fs/readBlock` / `fs/writeBlock` / `fs/close`、`fs/createDirectory`、`fs/getMetadata`、`fs/getMetadataBatch`、`fs/readDirectory`、`fs/walk`（有界深度/条数/大小）、`fs/remove`、`fs/copy`、`fs/canonicalize`
  * 进程与 PTY（`process/*`）：`process/start`（PTY / piped）、`process/read`、`process/write`（含 `writeId`）、`process/resize`、`process/signal`、`process/terminate` 及通知 `process/outputDelta`、`process/exited`、`process/closed`

### 2. `crates/nova-exec-server` + `nova exec-server`
* **服务端**：`LocalFileSystem`、`LocalProcess`（`portable-pty` + 进程输出循环缓存与退场 TTL）、`ConnectionProcessor`、`RequestDispatcher`、`SessionRegistry`。
* **客户端与环境管理（接入 `nova-core`）**：`ExecServerClient`、`RemoteFileSystem`、`RemoteProcess`、`EnvironmentManager`（管理 `Local` 与多远程 `Environment` 生命周期、状态订阅与元数据缓存）。

### 3. 全链路工具、上下文与 OS 告知 AI（对齐 Codex）
1. **文件工具与工作区浏览 → `ExecutorFileSystem`**：
   * `Read` / `Write` / `Edit` / `MultiEdit` / `apply_patch` 与 `crates/nova-core/src/services/workspace.rs` 统一走 `Environment::filesystem()`，保留 UTF-8/BOM/UTF-16 识别与原子校验。
2. **命令、检索、Git 与交互终端 → `ExecBackend`**：
   * `Grep` / `Glob`、`crates/nova-core/src/services/git_ops.rs`、`crates/nova-core/src/services/unified_exec/manager.rs`、`src-tauri/src/services/user_terminal/mod.rs` 统一接入 `ExecBackend`。
3. **远端 OS 与 Shell 告知 AI（修复当前本机写死）**：
   * 基于 `initialize` 返回的 `EnvironmentInfo`（`platformOs`、`shell`、`cwd`、`rgPath`）：
     * 对话上下文注入 `<environment_context>`（目标 `<cwd>`、`<shell>`、状态）；
     * `crates/nova-core/src/agent/utils/system_prompt.rs` 与 `system_prompt.md` 动态注入远端真实 `{{NOVA_PLATFORM}}`、`{{NOVA_WORKSPACE}}`、`{{RG_PATH}}`，移除非 Windows 目标时的 PowerShell/Windows 指导；
     * `crates/nova-core/src/agent/permissions/checks.rs` 与危险命令检查按 `platformOs` 切换 `Posix` / `Windows` 规则，且继续严禁 AI 访问本地 `~/.ssh`。

### 4. 数据库、契约与前端 UI
* `crates/nova-protocol/src/ssh.rs` 导出 `SshHostConfig`、`SshConnectionStatus` 等类型至 `src/lib/protocol.ts`（`npm run gen:bindings`）。
* `history.db` v4 迁移新增 `ssh_hosts` 表，关联一期 `projects(kind = 'ssh', path, ssh_host_id)`。
* 前端新增 SSH 配置、远端目录浏览器与 `EnvironmentBar.vue` 状态显示。

---

## 三、已知前提与实现难点（立项前必读）

1. **跨平台二进制构建分发**：
   * Windows 桌面包无法直接运行在 Linux 远端，需要在 CI（`.github/workflows/ci.yml`）中交叉编译/打包 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl` 等轻量静态 `nova-exec-server`（本地开发可借助本机 WSL2 `Ubuntu-24.04` 或 `Docker` 编译测试）；或要求远端预先安装。
2. **Windows `ssh.exe` 交互认证**：
   * 非免密/无 Agent 登录以及首次主机指纹确认需额外实现 Windows `SSH_ASKPASS` 回调桥接。

---

## 四、分阶段与验证规划

1. **2A**：`nova-exec-server-protocol` + `nova-exec-server` + 本地 `stdio`/`ws://` 集成测试（覆盖 `fs/*`、`process/*`、PTY resize、`resumeSessionId`）。
2. **2B**：`nova-core` 接入双 Trait 与 `EnvironmentManager` + 工具/Prompt/Git 适配 + `history.db` v4 + `npm run check:contract`。
3. **2C**：`src-tauri` 终端代理 + 前端 UI + 全量门禁（`npm test`、`npm run build`、`npm run test:e2e`、`cargo clippy --workspace --all-targets`、`cargo test --workspace`）与 WSL2/Docker `sshd` 端到端实测。

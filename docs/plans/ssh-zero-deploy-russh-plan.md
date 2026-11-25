# 第二阶段方案 B：Nova SSH 远程工作区计划（截图同款 `Open SSH Host` 弹窗 + `russh` 远端 0 部署）

> **状态**：规划归档（暂未实施）。  
> **适用诉求**：不向云服务器上传/部署任何 `nova-exec-server` 或辅助程序，只依赖目标机标准 OpenSSH `sshd`，直接通过 SSH 在远端运行命令，并通过 SFTP 保障文件安全读写；同时前端复刻干净直观的 `Open SSH Host` 连接体验。

---

## 一、架构总览（路线 A + 远端 0 部署）

* **本地保留**：`history.db`（本地与 SSH 项目全部会话历史）、AES-256-GCM 加密 API Key、Skills、Agents、本地 MCP 与 LLM 请求流全部留在本地 `nova-core`，**绝不向远端落盘密钥**。
* **远端 0 部署**：目标服务器只需标准 OpenSSH 服务端（Linux / macOS），不编译、不上传、不预装任何 `nova` 二进制。
* **为什么用 Rust `russh` + `russh-sftp` 替代频繁调 `ssh.exe`**：
  * Windows 内置 `ssh.exe` 不支持 `ControlMaster` Unix Socket 多路复用；每读一个文件、查一次 `git status` 就新起 `ssh.exe` 会触发重复 TCP/SSH 握手与反复口令输入；
  * `russh` 在单个 TCP 连接上可并发开启多个 **Exec 通道**（命令 / 搜索 / Git）、**PTY 通道**（交互终端）与 **SFTP 子系统通道**（文件读写与目录浏览），单次操作延迟低至数毫秒，且原生通过 Rust 异步回调向前端弹出主机指纹（TOFU）和口令/密码输入窗口。

---

## 二、后端改造拆分

### 1. 协议与数据持久化（`crates/nova-protocol` + `crates/nova-core`）
* **协议类型**（`crates/nova-protocol/src/ssh.rs`，通过 `npm run gen:bindings` 导出 `src/lib/protocol.ts`）：
  * `SshHostConfig`（`id`, `name`, `host`, `port`, `user`, `configPath`, `authMethod`: `agent | key | password`, `identityFile`, `proxyJump`, `knownHostFingerprint`, `createdAt`, `updatedAt`）
  * `SshConnectionStatus`（`hostId`, `state`: `disconnected | connecting | connected | error`, `remoteOs`, `remoteShell`, `rgPath`, `error`）
  * `SshAuthPrompt`（运行期主机指纹确认、Passphrase 或密码交互，仅存内存，不写明文库）
* **数据库（`history.db` v4 迁移）**：
  * 新增 `ssh_hosts` 表保存主机连接信息（不含明文密码/Passphrase），复用一期建好的 `projects(kind = 'ssh', path, ssh_host_id)`。
* **API & RPC**：
  * `list_ssh_hosts`、`save_ssh_host`、`delete_ssh_host`、`parse_ssh_config_hosts(configPath?)`
  * `connect_ssh_host`、`disconnect_ssh_host`、`get_ssh_host_statuses`、`respond_ssh_auth_prompt`
  * `ssh_list_directory`（供新建 SSH 项目浏览远端目录树）

### 2. 连接复用管理器（`crates/nova-core/src/services/remote_ssh/`）
* `SshManager`（挂载于 `Core` 上下文）：
  * 使用 `ssh2-config` 解析默认 `~/.ssh/config` 或用户指定 SSH config 文件；
  * 支持 Windows `\\.\pipe\openssh-ssh-agent` / Unix `SSH_AUTH_SOCK`、私钥文件 + Passphrase、密码认证与 `known_hosts` 校验；
  * 建连成功时自动探测并缓存远端信息：`uname -srm` + `/etc/os-release`（真实 OS/架构）、`$SHELL`、`$HOME`、远端 `rg` 与 `git` 可用路径；
  * 对外暴露统一原语：`sftp_read_bytes` / `sftp_write_bytes_atomic` / `sftp_stat` / `sftp_read_dir`、`exec_capture(cwd, program, args)`、`open_pty_session(...)`；心跳保活并在会话关闭时回收远端 PTY/进程。

### 3. `WorkspaceTarget` 抽象与全链路适配
`resolve_workspace_target(core, conversation_id)` → `Local(PathBuf) | Ssh { host_id, remote_root }`：

1. **工作区服务**（`crates/nova-core/src/services/workspace.rs`）：`workspace_list_directory`、`workspace_read_text_file` 适配 `Ssh` 目标（经 SFTP 实现，保留 1MB 上限与路径越界拦截）。
2. **Git 服务**（`crates/nova-core/src/services/git_ops.rs`）：`run_git`、`is_repo_initialized`、`collect_workspace_diff`、`get_repo_status`、`init_conversation_repo` 走远端 `git` exec 通道 + SFTP 读取未跟踪文件。
3. **远端 OS 告知 AI & Prompt 装配**：
   * `crates/nova-core/src/agent/utils/system_prompt.rs` & `system_prompt.md`：根据当前连接缓存的远端 OS 与 Shell 动态渲染 `{{NOVA_PLATFORM}}`（例如 `Linux · Ubuntu 24.04 (x86_64) via SSH, shell: /bin/bash`），替换写死的 `cfg!(target_os = "windows")` 与固定括号说明，`{{NOVA_WORKSPACE}}` 注入远端 POSIX 路径，`{{RG_PATH}}` 注入远端探测到的 `rg` 路径或明确声明回退；
   * `crates/nova-core/src/agent/context/assembler.rs`：工作区快照改为基于 `WorkspaceTarget` 生成远端目录树与 Git 摘要。
4. **核心工具**：
   * `Read` / `Write` / `Edit` / `MultiEdit` / `apply_patch`：统一面向 `FileBackend`（`Local` vs `Sftp`），保留编码探测（UTF-8/BOM/UTF-16）与两阶段原子校验；
   * `Grep` / `Glob`：远端 exec 通道优先执行 `rg --json` / `rg --files`，缺失 `rg` 时回退 `grep -rnE` / `find`；
   * `unified_exec/manager.rs`：支持经 `SshManager` 打开远端 exec/PTY 通道（支持 `write_stdin`、输出 token 截断、取消和自动清理）。
5. **桌面用户交互终端**（`src-tauri/src/services/user_terminal/mod.rs`）：
   * SSH 项目下桥接远端 SSH PTY 通道至前端 `TerminalTab.vue`（输入/输出/Resize/Stop）。
6. **安全与权限**：
   * `crates/nova-core/src/agent/permissions/checks.rs` 继续严格禁止 AI 工具访问本地 `~/.ssh`；
   * `EnvironmentBar` 与审批界面明确显示 **`SSH 远端执行（受远端用户权限约束）`**。

---

## 三、前端 UI 改造（复刻 `Open SSH Host` 交互流程）

1. **启用侧边栏 `SSH 远程主机...` 入口并弹出 `Open SSH Host` 弹窗**（在 `src/components/layout/ProjectDialogs.vue` 与新组件实现）：
   * 顶部标题 `Open SSH Host`，说明文案支持输入 `[user@]host[:port]` 或从下方 SSH 配置列表点选；
   * 输入栏：`[user@]host[:port]` 输入框 + `Connect` 主按钮；
   * Config 源选择：`SSH config: ~/.ssh/config (default)` + `Choose File...` 按钮（支持选取任意 SSH 配置文件）；
   * 自动列举所选 config 文件中的 `Host` 条目（为空时显示提示）；
   * 认证期间按需弹出 `SshAuthDialog`（主机指纹 TOFU 确认 / Passphrase / 密码）；
   * 建连成功后弹出**远端目录选择器**，选中目录即可创建 `kind = 'ssh'` 项目并出现在 `Projects` 列表下。
2. **主区环境栏与工作区抽屉**（`src/components/chat/EnvironmentBar.vue`）：
   * 动态展示 `Local` 或 `SSH · <HostName>`（附连接状态绿/黄/红点、远端 OS 提示、手动断开/重连入口）；
   * 抽屉「文件」「审查」「终端」自动切换为远端视角。

---

## 四、测试与验证标准

* **Rust 单元测试**：`ssh2-config` 解析、POSIX 路径边界防护、`history.db` v3→v4 迁移、系统提示词远端 OS 注入、工具路由切换。
* **真实 SSH 集成测试**：基于本机 WSL2 / Docker 启动临时 `sshd`，验证 SFTP 读写、`apply_patch`、`Grep`/`Glob`、`git diff`、`unified_exec`、PTY Resize 与断线状态上报。
* **全量门禁**：`npm run check:contract`、`npm test`、`npm run build`、`npm run test:e2e`、`cargo clippy --workspace --all-targets`、`cargo test --workspace`。

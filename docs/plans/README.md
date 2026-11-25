# Nova 项目分组与 SSH 远程工作区规划

本目录保存 Nova 侧边栏项目改造与第二阶段 SSH 远程工作区规划文档。

## 当前进度

- **第一阶段（已完成）**：
  - 侧边栏已重构为 `Projects` 项目分组布局（顶栏 `N` 图标 + 折叠 + 后退/前进 + 搜索、`+ 新对话`、三大导航入口、置顶无项目独立会话、可折叠项目组、`See all (N)` 展开收起、项目操作与设置/删除弹窗）。
  - 数据库 `history.db` v3 已建好 `projects` 表及 `conversations.project_id` 字段，并已预留 `kind = 'local' | 'ssh'` 与 `ssh_host_id` 契约（见 [crates/nova-protocol/src/session.rs](../../crates/nova-protocol/src/session.rs) 与 [crates/nova-core/src/agent/session/projects.rs](../../crates/nova-core/src/agent/session/projects.rs)）。
- **第二阶段：SSH 远程工作区（暂缓实施）**：
  - 侧边栏 `📁+ → SSH 远程主机...` 菜单按钮已置为 `disabled` 不可点击状态（见 [src/components/layout/Sidebar.vue](../../src/components/layout/Sidebar.vue)）。

---

## 主流 Agent / IDE 远程 SSH 实现调研结论

1. **轻服务端 / 代理下发派**
   - **`openai/codex`**：`codex-core` 留本地，通过 `ssh <host> "codex exec-server --listen stdio"` 或 `ws://` 连接远端轻量 `codex exec-server`，走结构化 JSON-RPC（`ExecutorFileSystem` + `ExecBackend` + `PathUri`）。
   - **Cline Desktop / OpenCode Desktop**：连接时向远端下发单文件 helper / CLI，走 SSH `-L` 端口转发与 HTTP/SSE 通信；Cline 将历史与 API Key 保留在本地。
   - **VS Code Remote-SSH / Cursor / Zed**：本地渲染 UI，远端自动下发并驻留 `vscode-server` / `cursor-server` / `zed`（musl 静态二进制），以承载重度插件、LSP 与断线保活。
2. **远端安装 CLI 派**
   - **Claude Code 典型远程用法**：用户直接 `ssh` 登录远端并在 `tmux`/`screen` 中运行装在远端上的 `claude`。
3. **远端 0 部署直连派**
   - **MCP SSH 工具链（`claude-ssh-remote`、`remote-shell-mcp` 等）**：远端只需标准 `sshd`，不上传任何自定义程序；通过原生 SSH Exec / PTY 通道执行命令，通过 SFTP 通道读写文件。

---

## 本目录规划文档索引

两种可行实现方案均已完整沉淀，后续重启第二阶段时择一直接推进：

| 方案文档 | 架构定位 | 适用前提与取舍 |
| :--- | :--- | :--- |
| [ssh-codex-exec-server-plan.md](./ssh-codex-exec-server-plan.md) | **100% 对齐 `openai/codex` `exec-server` 架构** | 结构化 RPC、支持 `ws://` 断线保活，但需跨平台构建 Linux `musl` 二进制并处理 Windows `SSH_ASKPASS` 认证桥接 |
| [ssh-zero-deploy-russh-plan.md](./ssh-zero-deploy-russh-plan.md) | **截图同款 `Open SSH Host` 弹窗 + `russh` 远端 0 部署直连** | 远端 0 上传、单 TCP 长连接并发 Exec/PTY/SFTP、Windows 原生交互弹窗，但断网后远端运行中命令会随会话结束 |

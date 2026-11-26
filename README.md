<p align="center">
  <img src="src-tauri/icons/icon-512.png" width="120" alt="Nova Logo" />
</p>

<h1 align="center">Nova</h1>

<p align="center">
  <strong>本地桌面 AI 编码助手 · 可控自动化 · 人机协同工作流</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Vue-3.5-4FC08D?logo=vue.js" alt="Vue 3.5" />
  <img src="https://img.shields.io/badge/Tauri-2.0-FFC131?logo=tauri" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?logo=rust" alt="Rust" />
  <img src="https://img.shields.io/badge/TypeScript-5.6-3178C6?logo=typescript" alt="TypeScript" />
</p>

---

## 📖 简介

**Nova** 是一款专为开发者设计的本地桌面 AI 编码助手，采用微内核与极薄桌面宿主解耦架构，由 Vue 3 前端、Tauri 2 桌面壳以及纯 Rust 构建的 Headless 核心引擎与独立 CLI/TUI 组成。

Nova 专为实现高可控性的 AI 自动化、人工审批干预及端到端工程任务设计。所有工具执行、文件读写、沙箱隔离与终端会话均在本地执行，核心数据与 API Key 均持久化于本机，不依赖任何第三方云端代理。

---

## ✨ 特性亮点

| 类别 | 能力说明 |
|------|----------|
| 🤖 **多协议多模型** | 支持 Anthropic Claude、OpenAI Chat Completions、OpenAI Responses 规范及任意 OpenAI 兼容端点（DeepSeek、Kimi、智谱 GLM、硅基流动、Ollama、OpenRouter 等），支持端点模型列表动态拉取。 |
| 🛡️ **双平台系统沙箱** | **Windows**：基于受限令牌（Restricted Token）、合成 SID、ACL 访问控制与作业对象（JobObject）实现细粒度写隔离；<br>**Linux**：基于 `bubblewrap` (bwrap) 隔离命名空间与文件系统写入。 |
| 🔍 **静态安全与权限** | 集成 `tree-sitter-bash` 对终端命令进行 AST 语法分析，识别敏感路径、反弹 Shell 与高危命令混淆，严格遵循 fail-closed 静态拦截与人机审批。 |
| 🔌 **现代 MCP 协议栈** | 基于 `rmcp` 现代协议栈实现，全面支持 stdio、SSE 与 Streamable HTTP 三种传输协议，内置能力协商、取消传播、OAuth 2.1 鉴权及 Elicitation 交互。 |
| 🖥️ **微内核与多宿主** | 解耦为 `nova-protocol`、`nova-core`、`nova-client` 与 `nova-cli`。除 Tauri 桌面端外，同时提供独立命令行工具及全功能 Ratatui 终端 TUI。 |
| 🛠️ **内置工具套件** | 提供统一 Shell 执行、代码补丁（`apply_patch`）、内置 ripgrep 极速搜索、Web 抓取/搜索、浏览器自动化、定时任务、多智能体协同等 26+ 核心内置工具。 |
| 🧩 **技能系统 (Skills)** | 遵循 `SKILL.md` 标准的可插拔技能包体系（内置 30+ 常用开发技能），支持按需启用/停用，停用后对模型完全不可见，零额外上下文开销。 |
| 🤖 **智能体套件 (Bundles)** | 自定义系统提示词 + 专属工具/技能/MCP 装备清单，支持会话级挂载与隔离，支持在不同场景快速切换专职 Agent。 |
| 🪝 **生命周期钩子** | 覆盖 `pre_tool_use`、`post_tool_use`、`subagent_start` 等 12 个生命周期切入点，支持注入上下文消息、阻断流程或重定向执行。 |
| 🌐 **内置 Nova Browser** | 原生 WebView2 自动化窗口，支持 URL 导航、页面渲染快照、元素标注、文本输入与点击交互。 |
| ⏰ **Cron 定时自动化** | 基于 `croner` 的 5 字段标准 Cron 自动化任务调度，支持会话级与持久化任务，配备可视化时间选择器。 |
| 🧠 **两阶段结构化记忆** | 阶段 1 并发抽取空闲会话（最多 5,000 条）+ 阶段 2 全局单例每日整理（24 小时冷却，无新增自动跳过且零 Token 消耗）；支持 V2/V1 模式、隔离沙箱整理、引用加权检索与密钥脱敏。 |
| 🔐 **本地凭证加密** | 用户 API Key 统一经由 AES-256-GCM 本地加密保存，解密主密钥仅存于本机受保护目录。 |
| 📁 **工作区项目分组** | 侧边栏支持按项目文件夹分组管理会话、内置项目创建/设置/删除弹窗，兼容多工作区独立上下文持久化。 |

---

## 🏗️ 技术栈

### 前端 (Web & Desktop UI)

| 分类 | 技术栈 |
|------|--------|
| 核心框架 | Vue 3.5 + Pinia 3 + VueUse 14 + Vue Router 4 |
| 构建工具 | Vite 6 + TypeScript 5.6 + vue-tsc |
| 样式与组件 | TailwindCSS 4 + Reka UI + shadcn/ui (Vue) + Lucide Icons |
| 终端模拟 | @xterm/xterm 6.0 + @xterm/addon-fit |
| 文本渲染 | markdown-it + KaTeX (数学公式) + highlight.js (语法高亮) |
| 图表可视化 | Apache ECharts 6 |

### 后端与核心引擎 (Rust Cargo Workspace)

| 分类 | 技术栈 |
|------|--------|
| 架构体系 | Cargo Workspace 微内核架构（Edition 2021, Rust 1.85+） |
| 桌面框架 | Tauri 2 (包含 Windows NSIS 安装包、WebView2 宿主与进程守护) |
| 异步运行时 | Tokio (全异步事件驱动) + futures-util |
| 类型契约生成 | ts-rs (自动由 Rust 结构体生成前端 TypeScript 类型定义) |
| 进程 IPC 通讯 | stdio 子进程管道 / UDS (Unix Domain Socket / Windows 命名管道) + WebSocket |
| 终端与 TUI | portable-pty (跨平台 PTY) + Ratatui 0.29 + Crossterm 0.28 |
| 沙箱与安全 | Windows Restricted Token + JobObject / Linux Bubblewrap (bwrap) |
| AST 语法分析 | tree-sitter 0.25 + tree-sitter-bash (静态分析终端命令语义) |
| 现代 MCP | rmcp 3.9 (stdio, SSE, Streamable HTTP, OAuth 2.1, Elicitation) |
| 搜索引擎 | ripgrep (集成 rg 二进制 + grep-regex 运行时) |
| 任务调度 | croner 3.0 (Cron 表达式解析与定时调度器) |
| 数据持久化 | SQLite 3 (sqlx 异步数据库驱动) |
| Token 估算 | tiktoken-rs (o200k_base / cl100k_base BPE) |
| 数据加密 | aes-gcm (AES-256-GCM 本地敏感密钥加密) |

---

## 🚀 快速开始

### 前置要求

- **Node.js**: 18.0 或更高版本
- **Rust**: 1.85.0 或更高版本（需安装 `clippy` 组件）
- **Tauri CLI**: 2.0+ (`npm install -g @tauri-apps/cli` 或使用项目自带依赖)
- **C/C++ 构建工具**:
  - Windows: Visual Studio C++ 生成工具 (MSVC)
  - Linux: `build-essential`, `libwebkit2gtk-4.1-dev`, `libssl-dev` 等依赖

### 安装步骤

```bash
# 克隆仓库
git clone https://github.com/NoirElaina/Nova.git
cd Nova

# 安装前端依赖
npm install
```

### 常用开发与构建命令

| 命令 | 说明 |
|------|------|
| `npm run dev` | 启动前端本地开发服务器（端口 1420） |
| `npm run tauri` | 启动完整的 Tauri 桌面端应用（支持前后端热重载） |
| `npm run build:cli` | 编译独立的 `nova-cli` Release 可执行文件 |
| `npm run sync:cli` | 自动编译并将 `nova-cli` 二进制同步至桌面端打包目录 `src-tauri/bin/` |
| `npm run gen:bindings` | 提取 Rust 协议结构并更新 TypeScript 类型契约 (`src/lib/protocol.ts`) |
| `npm run check:contract` | 校验前后端类型契约一致性（CI 强制门禁） |
| `npm test` | 执行 Vitest 前端单元测试 |
| `npm run test:e2e` | 运行 Playwright 桌面 UI 冒烟测试 |
| `npm run build` | 执行前端类型检查 (`vue-tsc`) 与生产构建 (`vite build`) |
| `npm run tauri:build` | 桌面应用生产打包（根据当前平台自动检测打包格式） |
| `npm run tauri:win:build` | 显式针对 Windows 目标平台打包 (`x86_64-pc-windows-msvc`) |
| `npm run tauri:linux:build` | 显式针对 Linux 目标平台打包 (`x86_64-unknown-linux-gnu`) |

### Rust 代码检查与测试

```bash
# 规范检查：禁止未处理的 unwrap 与 expect，禁止所有 warning
cargo clippy --workspace --all-targets -- -D clippy::unwrap_used -D clippy::expect_used -D warnings

# 执行全工作区单元测试与集成测试
cargo test --workspace --no-fail-fast
```

---

## 📁 项目结构

```
Nova/
├── crates/
│   ├── nova-protocol/            # 核心通信协议契约（ts-rs 强类型导出与共享 RPC 契约）
│   ├── nova-core/                # Headless Agent 核心引擎（完全无 GUI 依赖）
│   │   ├── src/agent/            #   执行引擎、会话状态机、工具系统
│   │   │   ├── capabilities/     #   MCP 适配、两阶段结构化记忆 (memory_dir)、技能动态加载、上下文紧凑
│   │   │   ├── lifecycle/        #   生命周期拦截钩子系统 (Hooks)
│   │   │   ├── orchestration/    #   多智能体协作看板 (Board) 与子智能体编排
│   │   │   ├── permissions/      #   tree-sitter-bash AST 静态命令分析与审批规则
│   │   │   ├── sandbox/          #   Windows 受限令牌沙箱与 Linux Bubblewrap 驱动
│   │   │   ├── session/          #   SQLite 会话/项目分组持久化、事件投影与历史记录
│   │   │   └── tools/            #   内置工具套件 (apply_patch, grep, unified_exec, memory_tools 等)
│   │   ├── src/api/              #   引擎公开外部调用接口 (Settings, Shell, MCP, Cron 等)
│   │   ├── src/provider/         #   多模型 Provider 适配器 (Claude, OpenAI, Responses)
│   │   └── src/services/         #   常驻后台服务 (UnifiedExec, Cron 调度, GitOps)
│   ├── nova-client/              # 跨进程通信客户端（支持 stdio 单会话 / UDS+WebSocket 多窗口共享）
│   └── nova-cli/                 # 独立 CLI 命令行、Ratatui 全屏终端 TUI 与守护进程服务 (nova serve)
├── src-tauri/                    # Tauri 2 极薄桌面壳
│   ├── src/
│   │   ├── command/              #   桌面特权能力 IPC 派发层
│   │   ├── services/             #   原生窗口控制与 WebView2 独立浏览器会话
│   │   └── supervisor/           #   后台内核守护进程看门狗 (Supervisor)
│   ├── nsis/                     #   Windows NSIS 安装脚本与升级/卸载进程挂钩
│   └── capabilities/             #   Tauri 2 窗口与系统操作权限声明
├── src/                          # Vue 3 前端应用
│   ├── components/               #   业务组件（Chat 对话面板、工作区抽屉、设置面板、基础 UI）
│   ├── composables/              #   Vue 组合式函数（滚动追踪、键盘快捷键、会话交互）
│   ├── features/                 #   特性模块（Nova Browser 浏览器自动化、会话控制）
│   ├── stores/                   #   Pinia 状态存储 (agentSession 等)
│   └── lib/                      #   TypeScript 协议绑定、Markdown/KaTeX 渲染工具
├── docs/
│   └── plans/                    # 阶段性架构规划与调研归档（如二期 SSH 远程工作区方案）
├── scripts/                      # 契约生成与自动化构建脚本 (check-contract / gen-bindings / sync-cli)
└── .github/                      # CI/CD 自动化流水线
    └── workflows/
        ├── ci.yml                #   跨平台单元测试、类型契约校验与 Clippy 严格规范检查
        └── release.yml           #   版本打标签自动发布与签署安装包打包
```

---

## 🏛️ 架构概览

```
┌─────────────────────────────────────────────────────────────────┐
│                        Vue 3 Frontend                           │
│  ┌──────────┐  ┌──────────┐  ┌──────────┐  ┌──────────────┐   │
│  │ Chat UI  │  │Workspace │  │ Browser  │  │  Settings    │   │
│  └────┬─────┘  └────┬─────┘  └────┬─────┘  └──────┬───────┘   │
└───────┼──────────────┼──────────────┼───────────────┼───────────┘
        │              │              │               │
        ▼              ▼              ▼               ▼
┌─────────────────── Tauri Desktop Shell (Thin) ──────────────────┐
│  - 原生窗口生命周期管理     - WebView2 Nova Browser 自动化        │
│  - 自动更新与系统托盘       - 守护进程看门狗 (Supervisor)         │
└─────────────────────────────┬───────────────────────────────────┘
                              │
            (nova-client: stdio / UDS + WebSocket)
                              │
┌─────────────────────────────▼───────────────────────────────────┐
│              nova-core / nova-daemon (Headless Core)            │
│  ┌───────────────────────┐  ┌────────────────────────────────┐  │
│  │   Agent Session Engine│  │      Multi-Provider Adapters   │  │
│  │ (State Machine, Steer)│  │(Anthropic / OpenAI / Responses)│  │
│  └───────────┬───────────┘  └────────────────┬───────────────┘  │
│              │                               │                  │
│  ┌───────────▼───────────┐  ┌────────────────▼───────────────┐  │
│  │   Tools Suite (26+)   │  │    Modern MCP Stack (rmcp)     │  │
│  │(apply_patch, grep...) │  │ (stdio / SSE / Streamable HTTP)│  │
│  └───────────┬───────────┘  └────────────────┬───────────────┘  │
│              │                               │                  │
│  ┌───────────▼───────────┐  ┌────────────────▼───────────────┐  │
│  │ Security & Sandbox    │  │    Storage & State Persistence │  │
│  │ (AST Check, Win Token,│  │   (SQLite SQLx, Memory, Hooks, │  │
│  │  Linux Bubblewrap)    │  │    Cron Scheduler, Tiktoken)   │  │
│  └───────────────────────┘  └────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────┘
```

---

## 🧩 核心机制详解

### 1. LLM 协议适配 (`crates/nova-core/src/provider/adapters/`)

流式事件统一规范化为共享 `Delta` 数据结构，提供端到端一致的思考过程与工具调用解析：

- `anthropic`: 支持 Claude 原生协议、Extended Thinking 与 Stop Sequences。
- `openai`: 支持 OpenAI Chat Completions 协议及主流兼容平台（DeepSeek、Kimi、GLM 等）。
- `responses`: 支持 OpenAI Responses API。

### 2. 双平台安全沙箱 (`crates/nova-core/src/agent/sandbox/`)

- **Windows**: 采用受限令牌 (`CreateRestrictedToken`) 剥离管理员特权，结合合成受限 SID、精确 ACL 目录白名单与 Windows 作业对象 (`JobObject`) 限制子进程资源。
- **Linux**: 驱动 `bubblewrap` (bwrap)，对文件系统写入进行隔离绑定，保护敏感系统路径。
- **静态命令检查**: 利用 `tree-sitter-bash` 在命令执行前进行 AST 语法树解析，智能拦截命令管道混淆、动态执行注入与越权访问。

### 3. 工具系统 (`crates/nova-core/src/agent/tools/`)

涵盖 26+ 核心内置工具：
- **文件操作**: `read_tool`, `write_tool`, `edit_tool`, `multi_edit_tool`, `apply_patch`
- **代码检索**: `grep_tool` (内置 ripgrep 极速正则检索), `glob_tool`
- **终端执行**: `unified_exec_tool` (受控 PTY 统一终端命令执行与会话复用)
- **网络与浏览器**: `web_search_tool`, `web_fetch_tool`, `browser_tool` (Nova Browser 原生操作)
- **流程与多智能体**: `ask_user_question_tool`, `write_plan_tool`, `todo_write_tool`, `spawn_agent_tool`, `board_tool`
- **记忆、MCP 与技能**: `memory_tools` (`memory_list`, `memory_read`, `memory_search`, `memory_add_ad_hoc_note`), `mcp_auth_tool`, `list_mcp_resources_tool`, `read_mcp_resource_tool`, `skill_tool`

### 4. 现代 MCP 协议栈 (`crates/nova-core/src/agent/capabilities/mcp/`)

基于 `rmcp` 现代标准实现，全面覆盖：
- 支持 **stdio**, **SSE (Server-Sent Events)** 与 **Streamable HTTP** 三种通信连接。
- 支持 MCP 服务端能力动态协商与客户端取消信号即时传播。
- 内置 **OAuth 2.1** 认证流程及用户交互输入拉取（Elicitation）。

### 5. 两阶段结构化记忆系统 (`crates/nova-core/src/agent/capabilities/memory_dir/`)

采用异步后台抽取与按需检索相结合的结构化记忆架构，数据落盘于全局记忆目录及 SQLite（`stage1_outputs`、`memory_jobs`、`consolidation_progress`）：
- **阶段 1（并发会话抽取）**：自动扫描最近空闲会话（上限 `5,000` 条、最近 `30` 天、`8` 路并发），按上下文窗口 `70%` 预算截取并脱敏会话记录，抽取结构化摘要后持久化。
- **阶段 2（全局每日整理）**：采用分布式/防重入租约与 `90` 秒心跳，默认 **24 小时**成功冷却期；若无新增或变更内容则自动跳过且不消耗任何 LLM Token，也可在 **设置 → 记忆** 或通过 `/memory consolidate` 手动触发。
- **V2 / V1 双模式与随手记**：默认 **V2**（索引摘要 `memory_summary.md` + `rollout_summaries/` 分片文件，系统提示词按 Token/字节上限截断注入），可按需切换至 **V1**（`raw_memories.md`、`MEMORY.md` 与 `skills/`），并支持随手记 (`extensions/ad_hoc/notes`) 与独立的记忆模型 (`memory_model`) 配置。
- **隔离沙箱与引用闭环**：整理任务在专用虚拟会话 `mem-consolidate:<uuid>` 中运行，路径严格锁定在全局记忆目录内（拒绝 `.git`、符号链接与路径逃逸），并执行 `redact_secrets` 密钥脱敏与严格威胁扫描；模型回复中的 `<nova-mem-citation>` 标签会在流式输出阶段自动过滤隐藏，同时回写引用频次用于阶段 2 Top-200 候选排序。

---

## 🔧 扩展指南

### 添加新技能 (Skill)

在技能目录创建 `my-skill/SKILL.md`：

```markdown
---
name: my-skill
description: 简明描述何时应当触发和使用该技能
---

# 技能指引

编写该技能针对特定领域的最佳实践、工作流指引或专属提示模板。
```

### 添加新 LLM 服务商

无需修改代码，直接在桌面端或 CLI 配置中添加：
1. 打开 **设置 → 模型 → 添加提供商**。
2. 填写服务商的 `Base URL` 与 `API Key`。
3. 选择协议规范（`OpenAI`、`Anthropic` 或 `Responses`），即可一键拉取可用模型。

---

## 💻 系统要求

| 项目 | 推荐要求 |
|------|----------|
| 操作系统 | Windows 10/11 (x64), Linux (glibc 2.31+, 如 Ubuntu 20.04+), macOS 11+ |
| 内存 | ≥ 4 GB RAM |
| 磁盘空间 | ≥ 1 GB 可用空间（包含本地依赖缓存与运行日志） |

---

<p align="center">
  <sub>Built with ❤️ by the Nova Team · Powered by Vue 3 + Tauri 2 + Rust</sub>
</p>

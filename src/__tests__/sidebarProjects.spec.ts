import { describe, expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import Sidebar from "@/components/layout/Sidebar.vue";
import {
  buildSidebarProjectsView,
  formatRelativeTime,
} from "@/features/projects/project-grouping";
import type { ConversationMeta, ProjectMeta } from "@/lib/chat-types";

const makeProject = (overrides: Partial<ProjectMeta> & { id: string; name: string }): ProjectMeta => ({
  id: overrides.id,
  name: overrides.name,
  kind: overrides.kind ?? "local",
  path: overrides.path ?? `/code/${overrides.name}`,
  sshHostId: overrides.sshHostId ?? null,
  pinnedAt: overrides.pinnedAt ?? null,
  createdAt: overrides.createdAt ?? 100,
  updatedAt: overrides.updatedAt ?? 100,
});

const makeConversation = (
  overrides: Partial<ConversationMeta> & { id: string; title: string },
): ConversationMeta => ({
  id: overrides.id,
  title: overrides.title,
  updatedAt: overrides.updatedAt ?? 100,
  pinnedAt: overrides.pinnedAt ?? null,
  workspacePath: overrides.workspacePath ?? null,
  projectId: overrides.projectId ?? null,
  activeAgentId: overrides.activeAgentId ?? null,
});

describe("project-grouping helpers", () => {
  it("formats compact relative times accurately", () => {
    const now = 1_700_000_000;
    expect(formatRelativeTime(now - 20, now)).toBe("now");
    expect(formatRelativeTime(now - 5 * 60, now)).toBe("5m");
    expect(formatRelativeTime(now - 22 * 3600, now)).toBe("22h");
    expect(formatRelativeTime(now - 5 * 86400, now)).toBe("5d");
    expect(formatRelativeTime(now - 45 * 86400, now)).toBe("1mo");
  });

  it("places ungrouped conversations at top and sorts project groups by recent or name", () => {
    const projects = [
      makeProject({ id: "p-beta", name: "Beta", updatedAt: 500 }),
      makeProject({ id: "p-alpha", name: "Alpha", updatedAt: 200 }),
    ];
    const conversations = [
      makeConversation({ id: "c-iso", title: "Isolated chat", updatedAt: 400, projectId: null }),
      makeConversation({ id: "c-a1", title: "Alpha old", updatedAt: 250, projectId: "p-alpha" }),
      makeConversation({ id: "c-a2", title: "Alpha latest", updatedAt: 900, projectId: "p-alpha" }),
      makeConversation({ id: "c-b1", title: "Beta task", updatedAt: 300, projectId: "p-beta" }),
    ];

    const byRecent = buildSidebarProjectsView({
      projects,
      conversations,
      sortOrder: "recent",
    });
    expect(byRecent.ungrouped.map((c) => c.id)).toEqual(["c-iso"]);
    // Alpha 内部有 updatedAt=900 的新会话，因此最近活跃排在 Beta 前面
    expect(byRecent.groups.map((g) => g.project.id)).toEqual(["p-alpha", "p-beta"]);
    expect(byRecent.groups[0].conversations.map((c) => c.id)).toEqual(["c-a2", "c-a1"]);

    const byName = buildSidebarProjectsView({
      projects,
      conversations,
      sortOrder: "name",
    });
    expect(byName.groups.map((g) => g.project.id)).toEqual(["p-alpha", "p-beta"]);

    const searched = buildSidebarProjectsView({
      projects,
      conversations,
      keyword: "Beta",
    });
    expect(searched.ungrouped).toEqual([]);
    expect(searched.groups.map((g) => g.project.id)).toEqual(["p-beta"]);
  });
});

describe("Sidebar layout and project interactions", () => {
  it("renders top controls, three nav items without chat, ungrouped section, and See all toggle", async () => {
    const projects = [
      makeProject({ id: "p-nova", name: "Nova", updatedAt: 1000 }),
    ];
    const conversations: ConversationMeta[] = [
      makeConversation({ id: "c-ungrouped", title: "Scratchpad", updatedAt: 950, projectId: null }),
      ...Array.from({ length: 8 }, (_, idx) =>
        makeConversation({
          id: `c-nova-${idx + 1}`,
          title: `Nova Chat ${idx + 1}`,
          updatedAt: 900 - idx,
          projectId: "p-nova",
        }),
      ),
    ];

    const wrapper = mount(Sidebar, {
      props: {
        recents: conversations,
        projects,
        activeConversationId: "c-nova-1",
        activeMainView: "chat",
        exportingConversationId: null,
        exportingFormat: null,
        canGoBack: true,
        canGoForward: false,
      },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    });

    // 一级导航仅保留智能体、定时任务、挂钩，不含「聊天」
    const text = wrapper.text();
    expect(text).toContain("智能体");
    expect(text).toContain("定时任务");
    expect(text).toContain("挂钩");
    expect(text).not.toContain("Recents");
    expect(wrapper.findAll("button").some((b) => b.text().trim() === "聊天")).toBe(false);

    // 默认折叠超过 6 条的项目会话，展示 See all (8)
    expect(text).toContain("Scratchpad");
    expect(text).toContain("Nova Chat 1");
    expect(text).toContain("Nova Chat 6");
    expect(text).not.toContain("Nova Chat 7");
    expect(text).toContain("See all (8)");

    // 点击项目下 "+" 触发在该项目新建对话
    await wrapper.get('button[aria-label="在该项目下新建对话"]').trigger("click");
    expect(wrapper.emitted("new-chat-in-project")?.[0]?.[0]).toMatchObject({ id: "p-nova" });

    // 点击顶部后退与折叠侧边栏按钮
    await wrapper.get('button[aria-label="后退"]').trigger("click");
    expect(wrapper.emitted("go-back")).toHaveLength(1);

    await wrapper.get('button[aria-label="收起侧边栏"]').trigger("click");
    expect(wrapper.emitted("toggle-sidebar")).toHaveLength(1);

    // 打开 "+" 新建项目菜单：新建本地项目可用，SSH 远程主机项处于禁用不可点击态
    await wrapper.get('button[aria-label="新建项目"]').trigger("click");
    const sshButton = wrapper.findAll("button").find((b) => b.text().includes("SSH 远程主机..."));
    expect(sshButton).toBeDefined();
    expect(sshButton?.attributes("disabled")).toBeDefined();
    expect(sshButton?.attributes("aria-disabled")).toBe("true");
  });
});

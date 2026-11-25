<script setup lang="ts">
import { computed } from "vue";
import { useRouter, useRoute } from "vue-router";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Button } from "@/components/ui/button";
import Sidebar from "@/components/layout/Sidebar.vue";
import { useChatController } from "@/features/chat/controllers/useChatController";
import { useLayoutStore } from "@/stores/layout";
import { useProjectsStore } from "@/stores/projects";
import { useConversationExport } from "@/features/chat/composables/useConversationExport";
import type { ProjectMeta } from "@/lib/chat-types";
import { emitToast, emitErrorToast } from "@/lib/toast";

const router = useRouter();
const route = useRoute();
const layoutStore = useLayoutStore();
const projectsStore = useProjectsStore();

const {
  conversations,
  activeConversationId,
  activeWorkspacePath,
  activeProjectId,
  isSidebarOpen,
  handleNewChat,
  handleNewChatInProject,
  handleSelectConversation,
  handleDeleteConversation,
  handleDeleteProject,
  handlePinConversation,
} = useChatController();

const {
  exportingConversationId,
  exportingFormat,
  handleExportConversation,
} = useConversationExport(conversations);

const currentMainView = computed(() => (route.name as any) || "chat");

const activeProject = computed(
  () => projectsStore.projects.find((p) => p.id === activeProjectId.value) ?? null,
);

const activeConversation = computed(
  () => conversations.value.find((c) => c.id === activeConversationId.value) ?? null,
);

const activeWorkspaceName = computed(() => {
  if (activeProject.value) {
    return activeProject.value.name;
  }
  const path = activeWorkspacePath.value?.trim();
  if (!path) return "";
  const parts = path.replace(/\\/g, "/").split("/");
  const last = parts[parts.length - 1] || "";
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(last)) {
    return "默认工作区";
  }
  return last;
});

async function onNewChat() {
  await handleNewChat();
  if (route.name !== "chat" || route.params.conversationId) {
    await router.push("/chat");
  }
}

async function onNewChatInProject(project: ProjectMeta) {
  await handleNewChatInProject(project);
  if (route.name !== "chat" || route.params.conversationId) {
    await router.push("/chat");
  }
}

async function onSelectConversation(id: string) {
  await handleSelectConversation(id);
  if (route.name !== "chat" || route.params.conversationId !== id) {
    await router.push(`/chat/${id}`);
  }
}

async function onDeleteConversation(id: string) {
  await handleDeleteConversation(id);
  if (!activeConversationId.value && route.name === "chat") {
    await router.push("/chat");
  } else if (activeConversationId.value && route.name === "chat" && route.params.conversationId !== activeConversationId.value) {
    await router.push(`/chat/${activeConversationId.value}`);
  }
}

async function onChangeMainView(view: string) {
  if (view === "settings") {
    await router.push("/settings");
  } else if (view === "chat") {
    const target = activeConversationId.value ? `/chat/${activeConversationId.value}` : "/chat";
    await router.push(target);
  } else {
    await router.push(`/${view}`);
  }
}

async function onGoBack() {
  const target = layoutStore.stepBackTarget();
  if (target) {
    await router.push(target);
  }
}

async function onGoForward() {
  const target = layoutStore.stepForwardTarget();
  if (target) {
    await router.push(target);
  }
}

async function onCreateLocalProject() {
  try {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: "选择项目目录",
    });
    const path = Array.isArray(selected) ? selected[0] : selected;
    if (!path || typeof path !== "string") return;

    const project = await projectsStore.createProject({ kind: "local", path });
    emitToast({
      variant: "success",
      source: "create-project",
      message: `已添加项目：${project.name}`,
    });
    await onNewChatInProject(project);
  } catch (err) {
    emitErrorToast("创建项目失败", err, "create-project");
  }
}

async function onRenameProject(projectId: string, name: string) {
  try {
    await projectsStore.renameProject(projectId, name);
    emitToast({
      variant: "success",
      source: "rename-project",
      message: "项目设置已更新。",
    });
  } catch (err) {
    emitErrorToast("更新项目失败", err, "rename-project");
  }
}

async function onDeleteProject(projectId: string, deleteConversations: boolean) {
  const ok = await handleDeleteProject(projectId, deleteConversations);
  if (!ok) return;

  emitToast({
    variant: "success",
    source: "delete-project",
    message: deleteConversations ? "已删除项目及其会话。" : "已移除项目分组。",
  });

  if (route.name === "chat") {
    if (!activeConversationId.value) {
      await router.push("/chat");
    } else if (route.params.conversationId !== activeConversationId.value) {
      await router.push(`/chat/${activeConversationId.value}`);
    }
  }
}
</script>

<template>
  <div class="flex h-full w-full overflow-hidden">
    <!-- 侧边栏：由 isSidebarOpen 响应式控制显示/隐藏 -->
    <Sidebar
      v-if="isSidebarOpen"
      :recents="conversations"
      :projects="projectsStore.projects"
      :activeConversationId="activeConversationId"
      :activeProjectId="activeProjectId"
      :activeMainView="currentMainView"
      :exportingConversationId="exportingConversationId"
      :exportingFormat="exportingFormat"
      :width="layoutStore.sidebarWidth"
      :canGoBack="layoutStore.canGoBack"
      :canGoForward="layoutStore.canGoForward"
      :sortOrder="projectsStore.sortOrder"
      :collapsedProjectIds="projectsStore.collapsedById"
      :expandedAllProjectIds="projectsStore.expandedAllById"
      @new-chat="onNewChat"
      @new-chat-in-project="onNewChatInProject"
      @select-conversation="onSelectConversation"
      @delete-conversation="onDeleteConversation"
      @pin-conversation="handlePinConversation"
      @export-conversation="handleExportConversation"
      @change-main-view="onChangeMainView"
      @toggle-sidebar="isSidebarOpen = !isSidebarOpen"
      @go-back="onGoBack"
      @go-forward="onGoForward"
      @create-local-project="onCreateLocalProject"
      @rename-project="onRenameProject"
      @delete-project="onDeleteProject"
      @toggle-project-collapsed="projectsStore.toggleCollapsed"
      @toggle-project-expanded-all="projectsStore.toggleExpandedAll"
      @toggle-sort-order="projectsStore.toggleSortOrder"
      @resize="layoutStore.handleSidebarResize"
      @resize-end="layoutStore.handleSidebarResizeEnd"
    />

    <!-- 主工作区内容 -->
    <main class="relative flex h-full min-w-0 flex-1 overflow-hidden">
      <!-- 统一的顶部控制条 -->
      <header class="h-14 flex items-center justify-between px-4 absolute top-0 w-full z-10 pointer-events-none">
        <div class="flex items-center gap-2 pointer-events-auto min-w-0">
          <Button
            v-if="!isSidebarOpen"
            variant="ghost"
            size="icon-sm"
            class="h-8 w-8 shrink-0 text-muted-foreground hover:bg-black/5 dark:hover:bg-white/5"
            title="展开侧边栏"
            @click="isSidebarOpen = true"
          >
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2" ry="2"/><line x1="9" y1="3" x2="9" y2="21"/></svg>
          </Button>
          <div
            v-if="currentMainView === 'chat' && (activeWorkspaceName || activeConversation)"
            class="flex items-center gap-1.5 text-[12.5px] text-[#64748b] dark:text-[#9ca3af] min-w-0"
          >
            <span
              v-if="activeWorkspaceName"
              class="truncate max-w-[180px] font-medium text-[#475569] dark:text-[#cbd5e1]"
              :title="activeWorkspacePath"
            >{{ activeWorkspaceName }}</span>
            <span v-if="activeWorkspaceName && activeConversation" class="text-[#cbd5e1] dark:text-[#52525b]">/</span>
            <span
              v-if="activeConversation"
              class="truncate max-w-[260px]"
              :title="activeConversation.title"
            >{{ activeConversation.title || '新对话' }}</span>
          </div>
        </div>

        <div v-if="currentMainView === 'chat'" class="flex items-center gap-2 pointer-events-auto">
          <Button
            variant="ghost"
            size="icon-sm"
            class="h-8 w-8 rounded-md text-[#4f5f73] hover:bg-black/5 dark:text-[#d5dbe3] dark:hover:bg-white/5"
            :class="{ 'bg-black/5 dark:bg-white/10': layoutStore.isDrawerOpen }"
            title="工作区面板"
            @click="layoutStore.isDrawerOpen = !layoutStore.isDrawerOpen"
          >
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <rect x="3" y="3" width="18" height="18" rx="2"/>
              <line x1="15" y1="3" x2="15" y2="21"/>
            </svg>
          </Button>
        </div>
      </header>

      <!-- 嵌套路由插槽（Chat / Agent / Schedule / Hooks） -->
      <RouterView />
    </main>
  </div>
</template>

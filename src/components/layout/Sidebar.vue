<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  ArrowLeft,
  ArrowRight,
  Bot,
  Clock,
  Copy,
  Download,
  Folder,
  FolderOpen,
  FolderPlus,
  ListFilter,
  MoreHorizontal,
  MoreVertical,
  PanelLeft,
  Pin,
  Plus,
  Search,
  Settings,
  TerminalSquare,
  Trash2,
  Webhook,
} from "lucide-vue-next";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ProjectDialogs from "@/components/layout/ProjectDialogs.vue";
import type { ConversationMeta, ProjectMeta } from "@/lib/chat-types";
import type { ProjectSortOrder } from "@/stores/projects";
import {
  buildSidebarProjectsView,
  formatRelativeTime,
} from "@/features/projects/project-grouping";
import { emitToast } from "@/lib/toast";

type MainView = "chat" | "hooks" | "agent" | "schedule" | "settings";
type ConversationExportFormat = "json" | "pdf";

const DEFAULT_VISIBLE_PROJECT_CHATS = 6;

const props = defineProps<{
  recents: ConversationMeta[];
  projects: ProjectMeta[];
  activeConversationId: string;
  activeProjectId?: string;
  activeMainView?: MainView;
  exportingConversationId: string | null;
  exportingFormat: ConversationExportFormat | null;
  width?: number;
  canGoBack?: boolean;
  canGoForward?: boolean;
  sortOrder?: ProjectSortOrder;
  collapsedProjectIds?: Record<string, boolean>;
  expandedAllProjectIds?: Record<string, boolean>;
}>();

const emit = defineEmits<{
  (e: "toggle-sidebar"): void;
  (e: "go-back"): void;
  (e: "go-forward"): void;
  (e: "new-chat"): void;
  (e: "new-chat-in-project", project: ProjectMeta): void;
  (e: "select-conversation", id: string): void;
  (e: "delete-conversation", id: string): void;
  (e: "pin-conversation", id: string, pinned: boolean): void;
  (e: "export-conversation", id: string, format: ConversationExportFormat): void;
  (e: "change-main-view", view: MainView): void;
  (e: "create-local-project"): void;
  (e: "rename-project", projectId: string, name: string): void;
  (e: "delete-project", projectId: string, deleteConversations: boolean): void;
  (e: "toggle-project-collapsed", projectId: string): void;
  (e: "toggle-project-expanded-all", projectId: string): void;
  (e: "toggle-sort-order"): void;
  (e: "resize", width: number): void;
  (e: "resize-end"): void;
}>();

const sidebarRef = ref<HTMLElement | null>(null);
const scrollAreaRef = ref<HTMLElement | null>(null);

// 浮层菜单定位状态（Teleport 到 body，避免被侧边栏滚动区裁切）
const openActionMenuId = ref<string | null>(null);
const openProjectMenuId = ref<string | null>(null);
const isAddProjectMenuOpen = ref(false);
const menuCoords = ref<{ top: number; left: number }>({ top: 0, left: 0 });

const exportDialogConversationId = ref<string | null>(null);
const settingsProject = ref<ProjectMeta | null>(null);
const deleteProjectTarget = ref<{ project: ProjectMeta; conversationCount: number } | null>(null);

const isSearchOpen = ref(false);
const searchKeyword = ref("");
const searchInputRef = ref<unknown>(null);

const normalizedSearchKeyword = computed(() => searchKeyword.value.trim().toLocaleLowerCase());
const hasActiveSearch = computed(() => normalizedSearchKeyword.value.length > 0);

const projectsView = computed(() =>
  buildSidebarProjectsView({
    projects: props.projects,
    conversations: props.recents,
    keyword: searchKeyword.value,
    sortOrder: props.sortOrder ?? "recent",
  }),
);

const firstVisibleConversation = computed<ConversationMeta | null>(() => {
  if (projectsView.value.ungrouped.length > 0) {
    return projectsView.value.ungrouped[0];
  }
  for (const group of projectsView.value.groups) {
    if (group.conversations.length > 0) {
      return group.conversations[0];
    }
  }
  return null;
});

const totalMatchedConversations = computed(() => {
  const inGroups = projectsView.value.groups.reduce(
    (sum, g) => sum + g.conversations.length,
    0,
  );
  return projectsView.value.ungrouped.length + inGroups;
});

const activeActionConversation = computed(
  () => props.recents.find((item) => item.id === openActionMenuId.value) ?? null,
);

const activeMenuProjectGroup = computed(
  () => projectsView.value.groups.find((g) => g.project.id === openProjectMenuId.value) ?? null,
);

const resolveSearchInputElement = (): HTMLInputElement | null => {
  const refValue = searchInputRef.value as {
    $el?: unknown;
    focus?: () => void;
    select?: () => void;
  } | null;

  if (!refValue) return null;
  if (refValue instanceof HTMLInputElement) return refValue;
  if (refValue.$el instanceof HTMLInputElement) return refValue.$el;
  return null;
};

const focusSearchInput = async () => {
  await nextTick();
  const input = resolveSearchInputElement();
  input?.focus();
  input?.select();
};

const openSearch = async () => {
  isSearchOpen.value = true;
  await focusSearchInput();
};

const closeSearch = () => {
  searchKeyword.value = "";
  isSearchOpen.value = false;
};

const toggleSearch = async () => {
  if (isSearchOpen.value) {
    closeSearch();
    return;
  }
  await openSearch();
};

const clearSearch = async () => {
  searchKeyword.value = "";
  await focusSearchInput();
};

const selectFirstSearchResult = () => {
  const first = firstVisibleConversation.value;
  if (!first) return;
  emit("select-conversation", first.id);
};

const closeAllMenus = () => {
  openActionMenuId.value = null;
  openProjectMenuId.value = null;
  isAddProjectMenuOpen.value = false;
};

const computeMenuCoords = (
  anchorEl: HTMLElement | null,
  menuWidth: number,
  estimatedHeight: number,
  alignRightEdge = false,
) => {
  if (!anchorEl || typeof window === "undefined") {
    return { top: 64, left: 16 };
  }
  const rect = anchorEl.getBoundingClientRect();
  const margin = 8;
  let left = alignRightEdge ? rect.right - menuWidth : rect.right + 4;
  if (left + menuWidth > window.innerWidth - margin) {
    left = Math.max(margin, window.innerWidth - menuWidth - margin);
  }
  if (left < margin) {
    left = margin;
  }
  let top = alignRightEdge ? rect.bottom + 4 : rect.top;
  if (top + estimatedHeight > window.innerHeight - margin) {
    top = Math.max(margin, window.innerHeight - estimatedHeight - margin);
  }
  return { top, left };
};

const toggleRecentActionMenu = (event: MouseEvent, id: string) => {
  if (openActionMenuId.value === id) {
    closeAllMenus();
    return;
  }
  closeAllMenus();
  menuCoords.value = computeMenuCoords(event.currentTarget as HTMLElement | null, 152, 128, true);
  openActionMenuId.value = id;
};

const toggleProjectActionMenu = (event: MouseEvent, projectId: string) => {
  if (openProjectMenuId.value === projectId) {
    closeAllMenus();
    return;
  }
  closeAllMenus();
  menuCoords.value = computeMenuCoords(event.currentTarget as HTMLElement | null, 176, 160, false);
  openProjectMenuId.value = projectId;
};

const toggleAddProjectMenu = (event: MouseEvent) => {
  if (isAddProjectMenuOpen.value) {
    closeAllMenus();
    return;
  }
  closeAllMenus();
  menuCoords.value = computeMenuCoords(event.currentTarget as HTMLElement | null, 168, 84, false);
  isAddProjectMenuOpen.value = true;
};

const isPinnedConversation = (item: ConversationMeta) => Boolean(item.pinnedAt);

const isProjectCollapsed = (projectId: string) =>
  !hasActiveSearch.value && Boolean(props.collapsedProjectIds?.[projectId]);

const isProjectExpandedAll = (projectId: string) =>
  hasActiveSearch.value || Boolean(props.expandedAllProjectIds?.[projectId]);

const visibleProjectConversations = (projectId: string, items: ConversationMeta[]) => {
  if (isProjectExpandedAll(projectId) || items.length <= DEFAULT_VISIBLE_PROJECT_CHATS) {
    return items;
  }
  return items.slice(0, DEFAULT_VISIBLE_PROJECT_CHATS);
};

const exportDialogConversation = computed(
  () => props.recents.find((item) => item.id === exportDialogConversationId.value) ?? null,
);

const isExportingDialogConversation = computed(() =>
  Boolean(
    exportDialogConversationId.value &&
      props.exportingConversationId === exportDialogConversationId.value,
  ),
);

const activeExportFormat = computed(() =>
  isExportingDialogConversation.value ? props.exportingFormat : null,
);

const sidebarItemClass =
  "h-8 w-full justify-start gap-2.5 rounded-md px-2.5 text-left text-[13px] font-normal transition-colors";
const sidebarItemActiveClass =
  "bg-white text-[#111827] shadow-[0_1px_1px_rgba(15,23,42,0.04)] ring-1 ring-[#e5e7eb] dark:bg-[#2b2b2b] dark:text-[#f5f5f5] dark:ring-[#383838]";
const sidebarItemIdleClass =
  "text-[#475569] hover:bg-white/70 hover:text-[#111827] dark:text-[#c8c8c8] dark:hover:bg-[#2a2a2a] dark:hover:text-[#f5f5f5]";

const topIconButtonClass =
  "flex h-7 w-7 items-center justify-center rounded-md text-[#64748b] transition-colors hover:bg-white/80 hover:text-[#111827] disabled:pointer-events-none disabled:opacity-35 dark:text-[#9ca3af] dark:hover:bg-[#2b2b2b] dark:hover:text-[#f5f5f5]";

const handlePinConversation = (item: ConversationMeta) => {
  emit("pin-conversation", item.id, !isPinnedConversation(item));
  closeAllMenus();
};

const openExportDialog = (id: string) => {
  exportDialogConversationId.value = id;
  closeAllMenus();
};

const closeExportDialog = () => {
  if (isExportingDialogConversation.value) return;
  exportDialogConversationId.value = null;
};

const handleExportConversation = (id: string, format: ConversationExportFormat) => {
  if (isExportingDialogConversation.value) return;
  emit("export-conversation", id, format);
};

const handleDeleteConversation = (id: string) => {
  emit("delete-conversation", id);
  closeAllMenus();
};

const handleCopyProjectName = async (project: ProjectMeta) => {
  closeAllMenus();
  try {
    await navigator.clipboard.writeText(project.name);
    emitToast({
      variant: "success",
      source: "project-copy",
      message: `已复制项目名称：${project.name}`,
    });
  } catch {
    emitToast({
      variant: "error",
      source: "project-copy",
      message: "复制项目名称失败。",
    });
  }
};

const handleOpenProjectSettings = (project: ProjectMeta) => {
  closeAllMenus();
  settingsProject.value = project;
};

const handleSaveProjectSettings = (projectId: string, name: string) => {
  emit("rename-project", projectId, name);
  settingsProject.value = null;
};

const handleShowInExplorer = async (project: ProjectMeta) => {
  closeAllMenus();
  if (project.kind !== "local") return;
  try {
    await revealItemInDir(project.path);
  } catch (err) {
    console.error("Failed to reveal project dir:", err);
    emitToast({
      variant: "error",
      source: "project-reveal",
      message: "无法在文件管理器中打开该项目目录。",
    });
  }
};

const handleRequestDeleteProject = (project: ProjectMeta, conversationCount: number) => {
  closeAllMenus();
  deleteProjectTarget.value = { project, conversationCount };
};

const handleConfirmDeleteProject = (projectId: string, deleteConversations: boolean) => {
  emit("delete-project", projectId, deleteConversations);
  deleteProjectTarget.value = null;
};

const handleCreateLocalProject = () => {
  closeAllMenus();
  emit("create-local-project");
};

const onSearchKeyDown = (event: KeyboardEvent) => {
  if (event.key === "Escape") {
    event.preventDefault();
    if (searchKeyword.value) {
      searchKeyword.value = "";
      return;
    }
    closeSearch();
    return;
  }

  if (event.key === "Enter") {
    event.preventDefault();
    selectFirstSearchResult();
  }
};

const onGlobalKeyDown = (event: KeyboardEvent) => {
  const key = event.key.toLocaleLowerCase();
  const target = event.target as HTMLElement | null;
  const tagName = target?.tagName.toLocaleLowerCase() ?? "";
  const isEditable =
    target?.isContentEditable ||
    tagName === "input" ||
    tagName === "textarea" ||
    tagName === "select";

  if (event.key === "Escape" && exportDialogConversationId.value) {
    event.preventDefault();
    closeExportDialog();
    return;
  }

  if (event.key === "Escape" && (openActionMenuId.value || openProjectMenuId.value || isAddProjectMenuOpen.value)) {
    event.preventDefault();
    closeAllMenus();
    return;
  }

  if ((event.ctrlKey || event.metaKey) && key === "k") {
    event.preventDefault();
    void openSearch();
    return;
  }

  if (!isEditable && !event.ctrlKey && !event.metaKey && !event.altKey && key === "/") {
    event.preventDefault();
    void openSearch();
  }
};

const onDocumentMouseDown = (event: MouseEvent) => {
  if (!openActionMenuId.value && !openProjectMenuId.value && !isAddProjectMenuOpen.value) {
    return;
  }

  const target = event.target as HTMLElement | null;
  if (target?.closest("[data-sidebar-popover]")) {
    return;
  }

  closeAllMenus();
};

const onSidebarScroll = () => {
  if (openActionMenuId.value || openProjectMenuId.value || isAddProjectMenuOpen.value) {
    closeAllMenus();
  }
};

onMounted(() => {
  window.addEventListener("keydown", onGlobalKeyDown);
  document.addEventListener("mousedown", onDocumentMouseDown);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", onGlobalKeyDown);
  document.removeEventListener("mousedown", onDocumentMouseDown);
});

watch(
  () => props.exportingConversationId,
  (current, previous) => {
    if (!current && previous && exportDialogConversationId.value === previous) {
      exportDialogConversationId.value = null;
    }
  },
);

const isResizing = ref(false);
let resizeStartX = 0;
let resizeStartWidth = 0;

const sidebarWidthStyle = computed(() => ({
  width: `${props.width ?? 250}px`,
}));

const onResizeMove = (event: PointerEvent) => {
  if (!isResizing.value) return;
  event.preventDefault();
  emit("resize", resizeStartWidth + (event.clientX - resizeStartX));
};

const stopResize = () => {
  if (!isResizing.value) return;
  isResizing.value = false;
  document.body.style.cursor = "";
  document.body.style.userSelect = "";
  emit("resize-end");
};

const startResize = (event: PointerEvent) => {
  event.preventDefault();
  (event.currentTarget as HTMLElement | null)?.setPointerCapture?.(event.pointerId);
  resizeStartX = event.clientX;
  resizeStartWidth = props.width ?? 250;
  isResizing.value = true;
  document.body.style.cursor = "col-resize";
  document.body.style.userSelect = "none";
};

onBeforeUnmount(() => {
  stopResize();
});
</script>

<template>
  <aside
    ref="sidebarRef"
    class="relative z-20 shrink-0 flex flex-col bg-[#f4f7fb] dark:bg-[#1f1f1f] border-r border-[#dfe6ee] dark:border-[#333]"
    :class="isResizing ? '' : 'transition-all duration-300'"
    :style="sidebarWidthStyle"
  >
    <!-- 顶部工具条：Logo + 折叠侧边栏 + 后退/前进 + 搜索 -->
    <div class="flex items-center justify-between px-2.5 pt-2.5 pb-1.5">
      <div class="flex items-center gap-1">
        <button
          type="button"
          class="flex h-7 w-7 items-center justify-center rounded-md text-[#111827] transition-colors hover:bg-white/80 dark:text-[#f5f5f5] dark:hover:bg-[#2b2b2b]"
          title="Nova"
          @click="emit('change-main-view', 'chat')"
        >
          <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M6 19V5l12 14V5" />
          </svg>
        </button>
        <button
          type="button"
          :class="topIconButtonClass"
          title="收起侧边栏"
          aria-label="收起侧边栏"
          @click="emit('toggle-sidebar')"
        >
          <PanelLeft class="h-4 w-4" />
        </button>
        <button
          type="button"
          :class="topIconButtonClass"
          title="后退"
          aria-label="后退"
          :disabled="!canGoBack"
          @click="emit('go-back')"
        >
          <ArrowLeft class="h-4 w-4" />
        </button>
        <button
          type="button"
          :class="topIconButtonClass"
          title="前进"
          aria-label="前进"
          :disabled="!canGoForward"
          @click="emit('go-forward')"
        >
          <ArrowRight class="h-4 w-4" />
        </button>
        <button
          type="button"
          :class="[topIconButtonClass, isSearchOpen ? 'bg-white text-[#111827] shadow-xs ring-1 ring-[#e5e7eb] dark:bg-[#2b2b2b] dark:text-[#f5f5f5] dark:ring-[#383838]' : '']"
          title="搜索 (Ctrl/Cmd + K)"
          aria-label="搜索"
          @click="toggleSearch"
        >
          <Search class="h-4 w-4" />
        </button>
      </div>
    </div>

    <!-- 主行动按钮 & 导航 & 项目列表滚动区 -->
    <div
      ref="scrollAreaRef"
      class="flex flex-1 flex-col gap-0.5 overflow-y-auto px-2 pb-2 custom-scrollbar"
      @scroll="onSidebarScroll"
    >
      <!-- + 新对话 主按钮 -->
      <div class="pb-1.5 pt-0.5">
        <Button
          variant="ghost"
          class="h-8 w-full justify-start gap-2 rounded-lg border border-[#dbe3ea] bg-white/85 px-2.5 text-[13px] font-medium text-[#111827] shadow-[0_1px_1px_rgba(15,23,42,0.03)] hover:bg-white dark:border-[#383838] dark:bg-[#262626] dark:text-[#f5f5f5] dark:hover:bg-[#2f2f2f]"
          @click="emit('new-chat')"
        >
          <Plus class="h-4 w-4 text-[#64748b] dark:text-[#a1a1aa]" />
          <span>新对话</span>
        </Button>
      </div>

      <!-- 搜索输入栏 -->
      <div v-if="isSearchOpen" class="px-0.5 pb-1.5 pt-0.5">
        <div class="relative">
          <Input
            ref="searchInputRef"
            v-model="searchKeyword"
            class="h-8 w-full rounded-lg border border-[#dbe3ea] bg-white px-8 pr-7 text-[13px] text-[#111827] outline-none focus:border-[#94a3b8] dark:border-[#3a3a3a] dark:bg-[#272727] dark:text-[#ececec] dark:focus:border-[#666]"
            placeholder="搜索会话或项目（Enter 打开）"
            @keydown="onSearchKeyDown"
          />
          <Search class="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[#94a3b8]" />
          <Button
            v-if="searchKeyword"
            variant="ghost"
            size="icon-sm"
            class="absolute right-1.5 top-1/2 h-5 w-5 -translate-y-1/2 rounded-md text-[#94a3b8] hover:bg-[#eef2f7] hover:text-[#334155] dark:hover:bg-[#3a3a3a]"
            title="清除搜索"
            @click="clearSearch"
          >
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"><path d="M18 6 6 18M6 6l12 12" stroke-linecap="round"/></svg>
          </Button>
        </div>
        <div class="mt-1 px-1 text-[11px] text-[#8a94a3] dark:text-[#858585]">
          <span v-if="hasActiveSearch">匹配 {{ totalMatchedConversations }} 条会话</span>
          <span v-else>快捷键：Ctrl/Cmd + K</span>
        </div>
      </div>

      <!-- 一级导航（已按确认方案移除「聊天」，保留三项） -->
      <Button
        variant="ghost"
        :class="[sidebarItemClass, props.activeMainView === 'agent' ? sidebarItemActiveClass : sidebarItemIdleClass]"
        @click="emit('change-main-view', 'agent')"
      >
        <Bot class="h-4 w-4 shrink-0 text-[#64748b] dark:text-[#9ca3af]" />
        <span>智能体</span>
      </Button>
      <Button
        variant="ghost"
        :class="[sidebarItemClass, props.activeMainView === 'schedule' ? sidebarItemActiveClass : sidebarItemIdleClass]"
        @click="emit('change-main-view', 'schedule')"
      >
        <Clock class="h-4 w-4 shrink-0 text-[#64748b] dark:text-[#9ca3af]" />
        <span>定时任务</span>
      </Button>
      <Button
        variant="ghost"
        :class="[sidebarItemClass, props.activeMainView === 'hooks' ? sidebarItemActiveClass : sidebarItemIdleClass]"
        @click="emit('change-main-view', 'hooks')"
      >
        <Webhook class="h-4 w-4 shrink-0 text-[#64748b] dark:text-[#9ca3af]" />
        <span>挂钩</span>
      </Button>

      <!-- Projects 分组头 -->
      <div class="mt-2.5 flex items-center justify-between px-2 pb-1 pt-1.5">
        <span class="text-[11px] font-medium tracking-[0.03em] text-[#8a94a3] dark:text-[#858585]">
          Projects
        </span>
        <div class="flex items-center gap-0.5">
          <button
            type="button"
            class="flex h-6 w-6 items-center justify-center rounded-md text-[#8a94a3] transition-colors hover:bg-white/70 hover:text-[#111827] dark:text-[#858585] dark:hover:bg-[#2a2a2a] dark:hover:text-[#f5f5f5]"
            :title="props.sortOrder === 'name' ? '当前：按名称排序（点击切换为最近活跃）' : '当前：按最近活跃排序（点击切换为按名称）'"
            @click="emit('toggle-sort-order')"
          >
            <ListFilter class="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            data-sidebar-popover
            class="flex h-6 w-6 items-center justify-center rounded-md text-[#8a94a3] transition-colors hover:bg-white/70 hover:text-[#111827] dark:text-[#858585] dark:hover:bg-[#2a2a2a] dark:hover:text-[#f5f5f5]"
            :class="isAddProjectMenuOpen ? 'bg-white text-[#111827] dark:bg-[#2b2b2b] dark:text-[#f5f5f5]' : ''"
            title="新建项目"
            aria-label="新建项目"
            @click.stop="toggleAddProjectMenu"
          >
            <FolderPlus class="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <!-- 置顶无项目（默认独立工作区）会话 -->
      <div
        v-for="recent in projectsView.ungrouped"
        :key="recent.id"
        role="button"
        tabindex="0"
        :aria-label="recent.title || '新对话'"
        class="group relative flex h-8 w-full cursor-pointer select-none items-center gap-2 rounded-md px-2.5 text-left text-[13px] transition-colors"
        :class="recent.id === props.activeConversationId
          ? sidebarItemActiveClass
          : 'text-[#334155] hover:bg-white/70 hover:text-[#111827] dark:text-[#ccc] dark:hover:bg-[#2a2a2a]'"
        @click="emit('select-conversation', recent.id)"
        @keydown.enter="emit('select-conversation', recent.id)"
        @keydown.space.prevent="emit('select-conversation', recent.id)"
      >
        <span class="block min-w-0 flex-1 truncate">{{ recent.title || "新对话" }}</span>
        <span
          v-if="isPinnedConversation(recent)"
          class="h-1.5 w-1.5 flex-shrink-0 rounded-full bg-[#c87b57]"
          aria-label="已置顶"
          title="已置顶"
        />
        <span
          v-if="formatRelativeTime(recent.updatedAt)"
          class="shrink-0 text-[11px] tabular-nums text-[#94a3b8] dark:text-[#787878]"
          :class="openActionMenuId === recent.id ? 'hidden' : 'group-hover:hidden'"
        >
          {{ formatRelativeTime(recent.updatedAt) }}
        </span>
        <Button
          variant="ghost"
          size="icon-sm"
          data-sidebar-popover
          class="h-6 w-6 shrink-0 rounded-md p-1 text-[#94a3b8] transition-all hover:bg-[#eef2f7] hover:text-[#334155] dark:hover:bg-[#3a3a3a]"
          :class="openActionMenuId === recent.id ? 'flex bg-white shadow-sm dark:bg-[#3a3a3a]' : 'hidden group-hover:flex focus:flex'"
          title="会话操作"
          @click.stop="toggleRecentActionMenu($event, recent.id)"
        >
          <MoreHorizontal class="h-3.5 w-3.5" />
        </Button>
      </div>

      <!-- 项目文件夹分组列表 -->
      <div v-for="group in projectsView.groups" :key="group.project.id" class="mt-1">
        <!-- 项目头部行 -->
        <div
          class="group flex h-8 w-full cursor-pointer select-none items-center gap-1.5 rounded-md px-2 text-[13px] transition-colors"
          :class="props.activeProjectId === group.project.id && !props.activeConversationId
            ? sidebarItemActiveClass
            : 'text-[#475569] hover:bg-white/70 hover:text-[#111827] dark:text-[#b4b4b4] dark:hover:bg-[#2a2a2a] dark:hover:text-[#f5f5f5]'"
          :title="group.project.path"
          @click="emit('toggle-project-collapsed', group.project.id)"
        >
          <TerminalSquare
            v-if="group.project.kind === 'ssh'"
            class="h-3.5 w-3.5 shrink-0 text-[#64748b] dark:text-[#9ca3af]"
          />
          <Folder
            v-else-if="isProjectCollapsed(group.project.id)"
            class="h-3.5 w-3.5 shrink-0 text-[#64748b] dark:text-[#9ca3af]"
          />
          <FolderOpen
            v-else
            class="h-3.5 w-3.5 shrink-0 text-[#64748b] dark:text-[#9ca3af]"
          />

          <span class="min-w-0 flex-1 truncate font-medium">{{ group.project.name }}</span>

          <!-- Hover 时显示：⋮ 项目菜单 + 新建项目内对话 -->
          <div
            class="flex shrink-0 items-center gap-0.5"
            :class="openProjectMenuId === group.project.id ? 'opacity-100' : 'opacity-0 group-hover:opacity-100 focus-within:opacity-100'"
          >
            <button
              type="button"
              data-sidebar-popover
              class="flex h-5 w-5 items-center justify-center rounded text-[#64748b] hover:bg-[#e8edf5] hover:text-[#111827] dark:text-[#9ca3af] dark:hover:bg-[#3a3a3a] dark:hover:text-[#f5f5f5]"
              title="项目操作"
              aria-label="项目操作"
              @click.stop="toggleProjectActionMenu($event, group.project.id)"
            >
              <MoreVertical class="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              class="flex h-5 w-5 items-center justify-center rounded text-[#64748b] hover:bg-[#e8edf5] hover:text-[#111827] dark:text-[#9ca3af] dark:hover:bg-[#3a3a3a] dark:hover:text-[#f5f5f5]"
              title="在该项目下新建对话"
              aria-label="在该项目下新建对话"
              @click.stop="emit('new-chat-in-project', group.project)"
            >
              <Plus class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        <!-- 项目内会话列表 -->
        <div v-if="!isProjectCollapsed(group.project.id)" class="space-y-0.5">
          <div
            v-for="recent in visibleProjectConversations(group.project.id, group.conversations)"
            :key="recent.id"
            role="button"
            tabindex="0"
            :aria-label="recent.title || '新对话'"
            class="group relative flex h-8 w-full cursor-pointer select-none items-center gap-2 rounded-md pl-6 pr-2 text-left text-[13px] transition-colors"
            :class="recent.id === props.activeConversationId
              ? sidebarItemActiveClass
              : 'text-[#334155] hover:bg-white/70 hover:text-[#111827] dark:text-[#ccc] dark:hover:bg-[#2a2a2a]'"
            @click="emit('select-conversation', recent.id)"
            @keydown.enter="emit('select-conversation', recent.id)"
            @keydown.space.prevent="emit('select-conversation', recent.id)"
          >
            <span class="block min-w-0 flex-1 truncate">{{ recent.title || "新对话" }}</span>
            <span
              v-if="isPinnedConversation(recent)"
              class="h-1.5 w-1.5 flex-shrink-0 rounded-full bg-[#c87b57]"
              aria-label="已置顶"
              title="已置顶"
            />
            <span
              v-if="formatRelativeTime(recent.updatedAt)"
              class="shrink-0 text-[11px] tabular-nums text-[#94a3b8] dark:text-[#787878]"
              :class="openActionMenuId === recent.id ? 'hidden' : 'group-hover:hidden'"
            >
              {{ formatRelativeTime(recent.updatedAt) }}
            </span>
            <Button
              variant="ghost"
              size="icon-sm"
              data-sidebar-popover
              class="h-6 w-6 shrink-0 rounded-md p-1 text-[#94a3b8] transition-all hover:bg-[#eef2f7] hover:text-[#334155] dark:hover:bg-[#3a3a3a]"
              :class="openActionMenuId === recent.id ? 'flex bg-white shadow-sm dark:bg-[#3a3a3a]' : 'hidden group-hover:flex focus:flex'"
              title="会话操作"
              @click.stop="toggleRecentActionMenu($event, recent.id)"
            >
              <MoreHorizontal class="h-3.5 w-3.5" />
            </Button>
          </div>

          <button
            v-if="!hasActiveSearch && group.conversations.length > DEFAULT_VISIBLE_PROJECT_CHATS"
            type="button"
            class="flex h-7 w-full items-center rounded-md pl-6 pr-2 text-left text-[12px] text-[#8a94a3] transition-colors hover:bg-white/60 hover:text-[#334155] dark:text-[#858585] dark:hover:bg-[#2a2a2a] dark:hover:text-[#d4d4d4]"
            @click="emit('toggle-project-expanded-all', group.project.id)"
          >
            {{ isProjectExpandedAll(group.project.id) ? "收起" : `See all (${group.conversations.length})` }}
          </button>
        </div>
      </div>

      <div
        v-if="projectsView.ungrouped.length === 0 && projectsView.groups.length === 0"
        class="px-2.5 py-2 text-[12.5px] text-[#8a94a3] dark:text-[#858585]"
      >
        {{ hasActiveSearch ? "未找到匹配会话或项目" : "暂无历史会话" }}
      </div>
    </div>

    <!-- 底部设置栏（按确认方案保留原样式） -->
    <div
      class="flex cursor-pointer items-center justify-between border-t border-[#dfe6ee] px-2.5 py-2 transition-colors hover:bg-white/70 dark:border-[#333] dark:hover:bg-[#2d2d2d]"
      @click="emit('change-main-view', 'settings')"
    >
      <div class="flex items-center gap-2">
        <div class="flex h-7 w-7 items-center justify-center rounded-full bg-[#2f343b] text-[13px] font-medium text-white">N</div>
        <div class="flex flex-col">
          <span class="text-[13px] font-medium leading-tight text-[#111827] dark:text-[#ececec]">Nova</span>
        </div>
      </div>
      <div class="flex items-center gap-1">
        <Button variant="ghost" size="icon-sm" class="h-7 w-7 rounded-md text-[#64748b] hover:bg-white dark:hover:bg-[#444]">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </Button>
        <Button variant="ghost" size="icon-sm" class="h-7 w-7 rounded-md text-[#64748b] hover:bg-white dark:hover:bg-[#444]">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none"><path d="M8 9l4-4 4 4M16 15l-4 4-4-4" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>
        </Button>
      </div>
    </div>

    <!-- Teleported 浮层菜单：新建项目 / SSH Host -->
    <Teleport to="body">
      <div
        v-if="isAddProjectMenuOpen"
        data-sidebar-popover
        class="fixed z-[90] w-52 rounded-lg border border-[#e5e7eb] bg-white p-1 text-[12.5px] shadow-[0_8px_24px_rgba(15,23,42,0.12)] dark:border-[#3b3b3b] dark:bg-[#252525]"
        :style="{ top: `${menuCoords.top}px`, left: `${menuCoords.left}px` }"
        @click.stop
      >
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="handleCreateLocalProject"
        >
          <FolderPlus class="h-3.5 w-3.5 text-[#64748b] dark:text-[#9ca3af]" />
          <span>新建项目...</span>
        </button>
        <button
          type="button"
          disabled
          aria-disabled="true"
          title="SSH 远程主机功能暂未开放"
          class="flex w-full cursor-not-allowed items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#94a3b8] opacity-60 dark:text-[#6b7280]"
        >
          <TerminalSquare class="h-3.5 w-3.5 shrink-0" />
          <span class="flex-1 truncate">SSH 远程主机...</span>
          <span class="text-[10.5px]">暂未开放</span>
        </button>
      </div>

      <!-- Teleported 浮层菜单：项目操作 ⋮ -->
      <div
        v-if="activeMenuProjectGroup"
        data-sidebar-popover
        class="fixed z-[90] w-48 rounded-lg border border-[#e5e7eb] bg-white p-1 text-[12.5px] shadow-[0_8px_24px_rgba(15,23,42,0.12)] dark:border-[#3b3b3b] dark:bg-[#252525]"
        :style="{ top: `${menuCoords.top}px`, left: `${menuCoords.left}px` }"
        @click.stop
      >
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="handleCopyProjectName(activeMenuProjectGroup.project)"
        >
          <Copy class="h-3.5 w-3.5 text-[#64748b] dark:text-[#9ca3af]" />
          <span>复制项目名称</span>
        </button>
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="handleOpenProjectSettings(activeMenuProjectGroup.project)"
        >
          <Settings class="h-3.5 w-3.5 text-[#64748b] dark:text-[#9ca3af]" />
          <span>项目设置</span>
        </button>
        <button
          v-if="activeMenuProjectGroup.project.kind === 'local'"
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="handleShowInExplorer(activeMenuProjectGroup.project)"
        >
          <FolderOpen class="h-3.5 w-3.5 text-[#c88a32]" />
          <span>在文件管理器中显示</span>
        </button>
        <div class="my-0.5 h-px bg-[#eef0f3] dark:bg-[#3a3a3a]" />
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[#dc2626] hover:bg-[#fef2f2] dark:hover:bg-[#3a2924]"
          @click="handleRequestDeleteProject(activeMenuProjectGroup.project, activeMenuProjectGroup.totalCount)"
        >
          <Trash2 class="h-3.5 w-3.5" />
          <span>删除项目</span>
        </button>
      </div>

      <!-- Teleported 浮层菜单：会话操作 ... -->
      <div
        v-if="activeActionConversation"
        data-sidebar-popover
        class="fixed z-[90] w-36 rounded-lg border border-[#e5e7eb] bg-white p-1 text-[12px] shadow-[0_6px_20px_rgba(15,23,42,0.10)] dark:border-[#3b3b3b] dark:bg-[#252525]"
        :style="{ top: `${menuCoords.top}px`, left: `${menuCoords.left}px` }"
        @click.stop
      >
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2 py-1 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="handlePinConversation(activeActionConversation)"
        >
          <Pin class="h-3.5 w-3.5" />
          <span>{{ isPinnedConversation(activeActionConversation) ? "取消置顶" : "置顶" }}</span>
        </button>
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2 py-1 text-left text-[#334155] hover:bg-[#f3f6fa] dark:text-[#ececec] dark:hover:bg-[#333]"
          @click="openExportDialog(activeActionConversation.id)"
        >
          <Download class="h-3.5 w-3.5" />
          <span>导出</span>
        </button>
        <div class="my-0.5 h-px bg-[#eef0f3] dark:bg-[#3a3a3a]" />
        <button
          type="button"
          class="flex w-full items-center gap-2 rounded-md px-2 py-1 text-left text-[#dc2626] hover:bg-[#fef2f2] dark:hover:bg-[#3a2924]"
          @click="handleDeleteConversation(activeActionConversation.id)"
        >
          <Trash2 class="h-3.5 w-3.5" />
          <span>删除</span>
        </button>
      </div>
    </Teleport>

    <!-- 导出格式选择弹窗 -->
    <Teleport to="body">
      <Transition name="export-backdrop">
        <div
          v-if="exportDialogConversation"
          class="fixed inset-0 z-[95] flex items-center justify-center bg-[rgba(28,22,14,0.34)] px-5 backdrop-blur-[3px]"
          @click.self="closeExportDialog"
        >
          <Transition name="export-card">
            <div
              v-if="exportDialogConversation"
              class="w-full max-w-[430px] rounded-[24px] border border-[#e3d9ca] bg-[#fffdf8] p-5 shadow-[0_24px_80px_rgba(42,32,19,0.18)] dark:border-[#3c3933] dark:bg-[#272522]"
            >
              <div class="flex items-start justify-between gap-4">
                <div class="min-w-0">
                  <div class="text-[18px] font-semibold text-[#26221b] dark:text-[#f4efe7]">导出会话</div>
                  <div class="mt-1 truncate text-[13px] text-[#8a8072] dark:text-[#aaa197]">
                    {{ exportDialogConversation.title || "新对话" }}
                  </div>
                </div>
                <button
                  type="button"
                  class="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-[#8c8172] transition-colors hover:bg-[#f0e9df] hover:text-[#2f2921] dark:hover:bg-[#393631] dark:hover:text-white"
                  aria-label="关闭导出选择"
                  @click="closeExportDialog"
                >
                  <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                    <path d="M6 6l12 12M18 6 6 18" stroke-linecap="round"/>
                  </svg>
                </button>
              </div>

              <div class="mt-5 grid gap-3">
                <button
                  type="button"
                  class="group flex w-full items-center gap-3 rounded-2xl border border-[#e6ddcf] bg-[#faf6ee] px-4 py-3 text-left transition-all hover:-translate-y-0.5 hover:border-[#cdbca5] hover:bg-[#fffaf2] hover:shadow-[0_12px_30px_rgba(92,70,42,0.12)] disabled:cursor-wait disabled:opacity-75 disabled:hover:translate-y-0 disabled:hover:shadow-none dark:border-[#454037] dark:bg-[#302d28] dark:hover:border-[#6a5e50] dark:hover:bg-[#36322c]"
                  :disabled="isExportingDialogConversation"
                  @click="handleExportConversation(exportDialogConversation.id, 'json')"
                >
                  <span class="flex h-10 w-10 items-center justify-center rounded-xl bg-white text-[#8a6243] shadow-sm dark:bg-[#24221f] dark:text-[#e0c0a0]">
                    <span
                      v-if="activeExportFormat === 'json'"
                      class="h-4 w-4 animate-spin rounded-full border-2 border-[#c8b99f] border-t-[#8a6243]"
                    />
                    <svg v-else width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/>
                      <path d="M14 2v6h6"/>
                      <path d="M8 13h8M8 17h5"/>
                    </svg>
                  </span>
                  <span class="min-w-0 flex-1">
                    <span class="block text-[15px] font-semibold text-[#2d271f] dark:text-[#f3eee7]">JSON 原始数据</span>
                    <span class="mt-0.5 block text-[12px] text-[#8c8172] dark:text-[#aaa197]">
                      {{ activeExportFormat === 'json' ? '正在写出会话数据...' : '适合备份、排查和后续导入处理' }}
                    </span>
                  </span>
                </button>

                <button
                  type="button"
                  class="group flex w-full items-center gap-3 rounded-2xl border border-[#e6ddcf] bg-[#faf6ee] px-4 py-3 text-left transition-all hover:-translate-y-0.5 hover:border-[#cdbca5] hover:bg-[#fffaf2] hover:shadow-[0_12px_30px_rgba(92,70,42,0.12)] disabled:cursor-wait disabled:opacity-75 disabled:hover:translate-y-0 disabled:hover:shadow-none dark:border-[#454037] dark:bg-[#302d28] dark:hover:border-[#6a5e50] dark:hover:bg-[#36322c]"
                  :disabled="isExportingDialogConversation"
                  @click="handleExportConversation(exportDialogConversation.id, 'pdf')"
                >
                  <span class="flex h-10 w-10 items-center justify-center rounded-xl bg-white text-[#b55941] shadow-sm dark:bg-[#24221f] dark:text-[#f0a38e]">
                    <span
                      v-if="activeExportFormat === 'pdf'"
                      class="h-4 w-4 animate-spin rounded-full border-2 border-[#e3b8aa] border-t-[#b55941]"
                    />
                    <svg v-else width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                      <path d="M14 2H7a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V7z"/>
                      <path d="M14 2v5h5"/>
                      <path d="M8 16h8M8 12h8"/>
                    </svg>
                  </span>
                  <span class="min-w-0 flex-1">
                    <span class="block text-[15px] font-semibold text-[#2d271f] dark:text-[#f3eee7]">PDF 阅读版</span>
                    <span class="mt-0.5 block text-[12px] text-[#8c8172] dark:text-[#aaa197]">
                      {{ activeExportFormat === 'pdf' ? '正在渲染并生成 PDF...' : '使用当前 Markdown 渲染效果生成' }}
                    </span>
                  </span>
                </button>
              </div>
            </div>
          </Transition>
        </div>
      </Transition>
    </Teleport>

    <!-- 项目设置 / 删除项目弹窗 -->
    <ProjectDialogs
      :settings-project="settingsProject"
      :delete-target="deleteProjectTarget"
      @close-settings="settingsProject = null"
      @save-settings="handleSaveProjectSettings"
      @close-delete="deleteProjectTarget = null"
      @confirm-delete="handleConfirmDeleteProject"
    />

    <!-- 右缘拖拽手柄：调整侧边栏宽度 -->
    <div
      class="absolute -right-1.5 top-0 z-40 h-full w-3 cursor-col-resize"
      title="拖动调整侧边栏宽度"
      @pointerdown="startResize"
      @pointermove="onResizeMove"
      @pointerup="stopResize"
      @pointercancel="stopResize"
    >
      <div
        class="absolute left-1/2 top-0 h-full w-[2px] -translate-x-1/2 transition-colors"
        :class="isResizing ? 'bg-[#94a3b8]/70' : 'bg-transparent hover:bg-[#94a3b8]/40'"
      />
    </div>
  </aside>
</template>

<style scoped>
.custom-scrollbar::-webkit-scrollbar {
  width: 6px;
  height: 6px;
}
.custom-scrollbar::-webkit-scrollbar-track {
  background: transparent;
}
.custom-scrollbar::-webkit-scrollbar-thumb {
  background-color: var(--color-border, #e5e5e5);
  border-radius: 10px;
}
.dark .custom-scrollbar::-webkit-scrollbar-thumb {
  background-color: #444;
}

.export-backdrop-enter-active,
.export-backdrop-leave-active {
  transition: opacity 0.18s ease;
}

.export-backdrop-enter-from,
.export-backdrop-leave-to {
  opacity: 0;
}

.export-card-enter-active {
  transition: opacity 0.2s ease, transform 0.2s ease;
}

.export-card-leave-active {
  transition: opacity 0.14s ease, transform 0.14s ease;
}

.export-card-enter-from,
.export-card-leave-to {
  opacity: 0;
  transform: translateY(8px) scale(0.98);
}
</style>

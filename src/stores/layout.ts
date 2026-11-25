import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  getStoredSidebarWidth,
  setStoredSidebarWidth,
  SIDEBAR_MIN_WIDTH,
  SIDEBAR_MAX_WIDTH,
  getStoredDrawerWidth,
  setStoredDrawerWidth,
  clampDrawerWidth,
} from "@/lib/ui-preferences";

export type WorkspaceTabId = "files" | "diff" | "collab" | "terminal" | "browser" | "trace";

export const useLayoutStore = defineStore("layout", () => {
  const isDrawerOpen = ref(false);
  const activeWorkspaceTab = ref<WorkspaceTabId>("files");
  const isPlanPanelOpen = ref(false);
  const terminalBgFocusKey = ref(0);

  const sidebarWidth = ref(getStoredSidebarWidth());
  const drawerWidth = ref(getStoredDrawerWidth());

  // 轻量导航历史栈，驱动侧边栏顶部 ← / → 按钮
  const navStack = ref<string[]>([]);
  const navIndex = ref(-1);
  let pendingHistoryJump: string | null = null;

  const canGoBack = computed(() => navIndex.value > 0);
  const canGoForward = computed(() => navIndex.value >= 0 && navIndex.value < navStack.value.length - 1);

  const recordRouteVisit = (fullPath: string) => {
    const normalized = fullPath || "/chat";
    if (pendingHistoryJump !== null) {
      const expected = pendingHistoryJump;
      pendingHistoryJump = null;
      if (normalized === expected) {
        return;
      }
    }

    if (navIndex.value >= 0 && navStack.value[navIndex.value] === normalized) {
      return;
    }

    const next = navStack.value.slice(0, navIndex.value + 1);
    next.push(normalized);
    if (next.length > 50) {
      next.shift();
    }
    navStack.value = next;
    navIndex.value = next.length - 1;
  };

  const stepBackTarget = (): string | null => {
    if (!canGoBack.value) return null;
    navIndex.value -= 1;
    const target = navStack.value[navIndex.value];
    pendingHistoryJump = target;
    return target;
  };

  const stepForwardTarget = (): string | null => {
    if (!canGoForward.value) return null;
    navIndex.value += 1;
    const target = navStack.value[navIndex.value];
    pendingHistoryJump = target;
    return target;
  };

  const pruneConversationFromHistory = (conversationId: string) => {
    const id = conversationId.trim();
    if (!id || navStack.value.length === 0) return;
    const targetPath = `/chat/${id}`;
    const currentPath = navIndex.value >= 0 ? navStack.value[navIndex.value] : null;
    const filtered: string[] = [];
    let nextIndex = -1;
    for (let i = 0; i < navStack.value.length; i += 1) {
      const entry = navStack.value[i];
      if (entry === targetPath) continue;
      if (filtered.length > 0 && filtered[filtered.length - 1] === entry) continue;
      if (i <= navIndex.value) {
        nextIndex = filtered.length;
      }
      filtered.push(entry);
    }
    if (filtered.length === 0 && currentPath === targetPath) {
      navStack.value = ["/chat"];
      navIndex.value = 0;
    } else {
      navStack.value = filtered;
      navIndex.value = Math.max(0, Math.min(nextIndex, filtered.length - 1));
    }
  };

  const openCollaborationTab = () => {
    activeWorkspaceTab.value = "collab";
    isDrawerOpen.value = true;
  };

  const openTerminalTab = () => {
    activeWorkspaceTab.value = "terminal";
    isDrawerOpen.value = true;
  };

  const openBackgroundJobs = () => {
    activeWorkspaceTab.value = "terminal";
    isDrawerOpen.value = true;
    terminalBgFocusKey.value += 1;
  };

  const toggleCollaborationTab = () => {
    if (isDrawerOpen.value && activeWorkspaceTab.value === "collab") {
      isDrawerOpen.value = false;
    } else {
      openCollaborationTab();
    }
  };

  const handleSidebarResize = (width: number) => {
    sidebarWidth.value = Math.min(Math.max(width, SIDEBAR_MIN_WIDTH), SIDEBAR_MAX_WIDTH);
  };

  const handleSidebarResizeEnd = () => {
    setStoredSidebarWidth(sidebarWidth.value);
  };

  const handleDrawerResize = (width: number) => {
    drawerWidth.value = clampDrawerWidth(width);
  };

  const handleDrawerResizeEnd = () => {
    setStoredDrawerWidth(drawerWidth.value);
  };

  return {
    isDrawerOpen,
    activeWorkspaceTab,
    isPlanPanelOpen,
    terminalBgFocusKey,
    sidebarWidth,
    drawerWidth,
    canGoBack,
    canGoForward,
    recordRouteVisit,
    stepBackTarget,
    stepForwardTarget,
    pruneConversationFromHistory,
    handleSidebarResize,
    handleSidebarResizeEnd,
    handleDrawerResize,
    handleDrawerResizeEnd,
    openCollaborationTab,
    toggleCollaborationTab,
    openTerminalTab,
    openBackgroundJobs,
  };
});

import { defineStore } from "pinia";
import { ref } from "vue";
import type { ProjectKind, ProjectMeta } from "@/lib/chat-types";
import { emitErrorToast } from "@/lib/toast";
import {
  createProject as apiCreateProject,
  deleteProject as apiDeleteProject,
  listProjects as apiListProjects,
  updateProject as apiUpdateProject,
} from "@/features/projects/projects-api";

export type ProjectSortOrder = "recent" | "name";

const COLLAPSED_STORAGE_KEY = "nova.ui.collapsedProjects";
const SORT_ORDER_STORAGE_KEY = "nova.ui.projectSortOrder";

function readCollapsedMap(): Record<string, boolean> {
  if (typeof window === "undefined") return {};
  try {
    const raw = window.localStorage.getItem(COLLAPSED_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as Record<string, boolean>;
    }
  } catch {
    // 忽略损坏的本地 UI 状态
  }
  return {};
}

function writeCollapsedMap(value: Record<string, boolean>) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(COLLAPSED_STORAGE_KEY, JSON.stringify(value));
  } catch {
    // 忽略存储空间异常
  }
}

function readSortOrder(): ProjectSortOrder {
  if (typeof window === "undefined") return "recent";
  const raw = window.localStorage.getItem(SORT_ORDER_STORAGE_KEY);
  return raw === "name" ? "name" : "recent";
}

function writeSortOrder(order: ProjectSortOrder) {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(SORT_ORDER_STORAGE_KEY, order);
  } catch {
    // 忽略存储异常
  }
}

export const useProjectsStore = defineStore("projects", () => {
  const projects = ref<ProjectMeta[]>([]);
  const collapsedById = ref<Record<string, boolean>>(readCollapsedMap());
  const expandedAllById = ref<Record<string, boolean>>({});
  const sortOrder = ref<ProjectSortOrder>(readSortOrder());
  const isLoading = ref(false);

  async function loadProjects() {
    isLoading.value = true;
    try {
      const items = await apiListProjects();
      projects.value = Array.isArray(items) ? items : [];
    } catch (err) {
      console.error("Failed to load projects:", err);
      projects.value = [];
      emitErrorToast("加载项目分组失败（请确认 nova 内核已重新编译并重启）", err, "load-projects");
    } finally {
      isLoading.value = false;
    }
  }

  async function createProject(params: {
    name?: string | null;
    kind?: ProjectKind;
    path: string;
    sshHostId?: string | null;
  }): Promise<ProjectMeta> {
    const created = await apiCreateProject(params);
    const idx = projects.value.findIndex((p) => p.id === created.id);
    if (idx >= 0) {
      projects.value.splice(idx, 1, created);
    } else {
      projects.value.unshift(created);
    }
    // 新建/重加项目默认展开，方便用户立刻看到入口
    if (collapsedById.value[created.id]) {
      const next = { ...collapsedById.value };
      delete next[created.id];
      collapsedById.value = next;
      writeCollapsedMap(next);
    }
    return created;
  }

  async function renameProject(projectId: string, name: string): Promise<ProjectMeta> {
    const updated = await apiUpdateProject({ projectId, name });
    const idx = projects.value.findIndex((p) => p.id === updated.id);
    if (idx >= 0) {
      projects.value.splice(idx, 1, updated);
    }
    return updated;
  }

  async function removeProject(projectId: string, deleteConversations = false) {
    await apiDeleteProject(projectId, deleteConversations);
    projects.value = projects.value.filter((p) => p.id !== projectId);
    if (collapsedById.value[projectId] !== undefined) {
      const next = { ...collapsedById.value };
      delete next[projectId];
      collapsedById.value = next;
      writeCollapsedMap(next);
    }
    if (expandedAllById.value[projectId] !== undefined) {
      const next = { ...expandedAllById.value };
      delete next[projectId];
      expandedAllById.value = next;
    }
  }

  function isCollapsed(projectId: string): boolean {
    return Boolean(collapsedById.value[projectId]);
  }

  function toggleCollapsed(projectId: string) {
    const next = {
      ...collapsedById.value,
      [projectId]: !collapsedById.value[projectId],
    };
    collapsedById.value = next;
    writeCollapsedMap(next);
  }

  function isExpandedAll(projectId: string): boolean {
    return Boolean(expandedAllById.value[projectId]);
  }

  function toggleExpandedAll(projectId: string) {
    expandedAllById.value = {
      ...expandedAllById.value,
      [projectId]: !expandedAllById.value[projectId],
    };
  }

  function setSortOrder(order: ProjectSortOrder) {
    sortOrder.value = order;
    writeSortOrder(order);
  }

  function toggleSortOrder() {
    setSortOrder(sortOrder.value === "recent" ? "name" : "recent");
  }

  return {
    projects,
    collapsedById,
    expandedAllById,
    sortOrder,
    isLoading,
    loadProjects,
    createProject,
    renameProject,
    removeProject,
    isCollapsed,
    toggleCollapsed,
    isExpandedAll,
    toggleExpandedAll,
    setSortOrder,
    toggleSortOrder,
  };
});

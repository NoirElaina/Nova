import type { ConversationMeta, ProjectMeta } from "@/lib/chat-types";
import type { ProjectSortOrder } from "@/stores/projects";

export interface ProjectGroupView {
  project: ProjectMeta;
  conversations: ConversationMeta[];
  totalCount: number;
  latestActivityAt: number;
  matchedByName: boolean;
}

export interface SidebarProjectsView {
  ungrouped: ConversationMeta[];
  groups: ProjectGroupView[];
}

export function formatRelativeTime(
  timestampSeconds: number,
  nowSeconds: number = Math.floor(Date.now() / 1000),
): string {
  if (!Number.isFinite(timestampSeconds) || timestampSeconds <= 0) {
    return "";
  }
  const diff = Math.max(0, Math.floor(nowSeconds - timestampSeconds));
  if (diff < 60) return "now";
  const mins = Math.floor(diff / 60);
  if (mins < 60) return `${mins}m`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h`;
  const days = Math.floor(hours / 24);
  if (days < 30) return `${days}d`;
  const months = Math.floor(days / 30);
  if (months < 12) return `${months}mo`;
  const years = Math.floor(months / 12);
  return `${years}y`;
}

export function sortConversationsByActivity(items: ConversationMeta[]): ConversationMeta[] {
  return [...items].sort((a, b) => {
    const aPinned = a.pinnedAt ?? null;
    const bPinned = b.pinnedAt ?? null;
    if (aPinned !== null && bPinned === null) return -1;
    if (aPinned === null && bPinned !== null) return 1;
    if (aPinned !== null && bPinned !== null && aPinned !== bPinned) {
      return bPinned - aPinned;
    }
    return b.updatedAt - a.updatedAt;
  });
}

export function buildSidebarProjectsView(params: {
  projects: ProjectMeta[];
  conversations: ConversationMeta[];
  keyword?: string;
  sortOrder?: ProjectSortOrder;
}): SidebarProjectsView {
  const normalizedKeyword = (params.keyword ?? "").trim().toLocaleLowerCase();
  const hasSearch = normalizedKeyword.length > 0;
  const sortOrder = params.sortOrder ?? "recent";

  const projectById = new Map<string, ProjectMeta>();
  for (const project of params.projects) {
    projectById.set(project.id, project);
  }

  const ungroupedRaw: ConversationMeta[] = [];
  const convsByProject = new Map<string, ConversationMeta[]>();

  for (const conv of params.conversations) {
    const pid = conv.projectId?.trim() || "";
    if (pid && projectById.has(pid)) {
      const bucket = convsByProject.get(pid);
      if (bucket) {
        bucket.push(conv);
      } else {
        convsByProject.set(pid, [conv]);
      }
    } else {
      ungroupedRaw.push(conv);
    }
  }

  const matchesTitle = (conv: ConversationMeta) =>
    !hasSearch || (conv.title || "新对话").toLocaleLowerCase().includes(normalizedKeyword);

  const ungrouped = sortConversationsByActivity(ungroupedRaw).filter(matchesTitle);

  const groups: ProjectGroupView[] = [];
  for (const project of params.projects) {
    const allInProject = sortConversationsByActivity(convsByProject.get(project.id) ?? []);
    const matchedByName =
      hasSearch &&
      (project.name.toLocaleLowerCase().includes(normalizedKeyword) ||
        project.path.toLocaleLowerCase().includes(normalizedKeyword));

    const visibleConversations = hasSearch
      ? matchedByName
        ? allInProject
        : allInProject.filter(matchesTitle)
      : allInProject;

    if (hasSearch && !matchedByName && visibleConversations.length === 0) {
      continue;
    }

    const latestConvUpdated = allInProject.reduce(
      (max, c) => (c.updatedAt > max ? c.updatedAt : max),
      0,
    );
    const latestActivityAt = Math.max(project.updatedAt, latestConvUpdated);

    groups.push({
      project,
      conversations: visibleConversations,
      totalCount: allInProject.length,
      latestActivityAt,
      matchedByName,
    });
  }

  groups.sort((a, b) => {
    const aPinned = a.project.pinnedAt ?? null;
    const bPinned = b.project.pinnedAt ?? null;
    if (aPinned !== null && bPinned === null) return -1;
    if (aPinned === null && bPinned !== null) return 1;
    if (aPinned !== null && bPinned !== null && aPinned !== bPinned) {
      return bPinned - aPinned;
    }

    if (sortOrder === "name") {
      const cmp = a.project.name.localeCompare(b.project.name, undefined, { sensitivity: "base" });
      if (cmp !== 0) return cmp;
    }

    if (b.latestActivityAt !== a.latestActivityAt) {
      return b.latestActivityAt - a.latestActivityAt;
    }
    return a.project.name.localeCompare(b.project.name, undefined, { sensitivity: "base" });
  });

  return {
    ungrouped,
    groups,
  };
}

import { ipcInvoke } from "@/lib/ipc";
import type { ProjectKind, ProjectMeta } from "@/lib/chat-types";

export async function listProjects(): Promise<ProjectMeta[]> {
  const items = await ipcInvoke<ProjectMeta[]>("list_projects");
  return items || [];
}

export async function createProject(params: {
  name?: string | null;
  kind?: ProjectKind;
  path: string;
  sshHostId?: string | null;
}): Promise<ProjectMeta> {
  return ipcInvoke<ProjectMeta>("create_project", {
    name: params.name ?? null,
    kind: params.kind ?? "local",
    path: params.path,
    sshHostId: params.sshHostId ?? null,
  });
}

export async function updateProject(params: {
  projectId: string;
  name?: string | null;
  pinned?: boolean | null;
}): Promise<ProjectMeta> {
  return ipcInvoke<ProjectMeta>("update_project", {
    projectId: params.projectId,
    name: params.name ?? null,
    pinned: params.pinned ?? null,
  });
}

export async function deleteProject(
  projectId: string,
  deleteConversations = false,
): Promise<void> {
  await ipcInvoke("delete_project", {
    projectId,
    deleteConversations,
  });
}

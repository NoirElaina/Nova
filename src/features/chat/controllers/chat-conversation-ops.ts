import { ref, type Ref } from "vue";
import { emitToast } from "../../../lib/toast";
import type {
  AgentMode,
  ChatMessage,
  ConversationMeta,
  ProjectMeta,
} from "../../../lib/chat-types";
import {
  appendPlainChatMessage,
  createConversation,
  deleteConversation,
  listSessionFiles,
  listConversations,
  setConversationPinned,
  type SessionFileMeta,
} from "../services/chat-api";
import { clearBrowserTabState } from "../../browser/browser-tab-state";
import { clearSubagents } from "../services/subagents";
import { isScheduledConversationTitle } from "./chat-controller-types";
import { useAgentSessionStore } from "@/stores/agentSession";
import { useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useProjectsStore } from "@/stores/projects";

export type ConversationOpsDeps = {
  activeConversationId: Ref<string>;
  activeWorkspacePath: Ref<string>;
  activeProjectId: Ref<string>;
  agentMode: Ref<AgentMode>;
  conversations: Ref<ConversationMeta[]>;
  conversationFiles: Ref<SessionFileMeta[]>;
  hasConversationContent: () => boolean;
};

export function createConversationOperations(deps: ConversationOpsDeps) {
  const {
    activeConversationId,
    activeWorkspacePath,
    activeProjectId,
    conversations,
    conversationFiles,
    hasConversationContent,
  } = deps;

  const sessionStore = useAgentSessionStore();
  const composerStore = useComposerStore();
  const layoutStore = useLayoutStore();
  const projectsStore = useProjectsStore();
  const isCreatingNewChat = ref(false);

  async function refreshConversationFiles(conversationId: string) {
    if (!conversationId) {
      conversationFiles.value = [];
      return;
    }

    try {
      conversationFiles.value = await listSessionFiles(conversationId);
    } catch (err) {
      console.error("Failed to load conversation files:", err);
      conversationFiles.value = [];
    }
  }

  async function refreshActiveConversationFiles() {
    await refreshConversationFiles(activeConversationId.value);
  }

  async function refreshConversations() {
    try {
      const items = await listConversations();
      conversations.value = (items || []).filter(
        (item) => !isScheduledConversationTitle(item.title),
      );
      if (activeConversationId.value) {
        const activeMeta = conversations.value.find((c) => c.id === activeConversationId.value);
        if (activeMeta) {
          if (!activeWorkspacePath.value && activeMeta.workspacePath) {
            activeWorkspacePath.value = activeMeta.workspacePath;
          }
          if (!activeProjectId.value && activeMeta.projectId) {
            activeProjectId.value = activeMeta.projectId;
          }
        }
      }
    } catch (err) {
      console.error("Failed to list conversations:", err);
    }
  }

  async function createNewConversation(seedTitle?: string): Promise<string | null> {
    try {
      const conv = await createConversation(seedTitle, activeWorkspacePath.value || undefined);
      activeWorkspacePath.value = conv.workspacePath || "";
      activeProjectId.value = conv.projectId || "";
      await Promise.all([refreshConversations(), projectsStore.loadProjects()]);
      return conv.id;
    } catch (err) {
      console.error("Failed to create conversation:", err);
      return null;
    }
  }

  let conversationLoadSequence = 0;

  async function loadConversation(id: string) {
    const targetConversationId = id.trim();
    if (!targetConversationId) {
      return;
    }

    const loadToken = ++conversationLoadSequence;
    const isStaleLoad = () =>
      loadToken !== conversationLoadSequence ||
      activeConversationId.value !== targetConversationId;

    activeConversationId.value = targetConversationId;
    const conversationMeta = conversations.value.find((c) => c.id === targetConversationId);
    activeWorkspacePath.value = conversationMeta?.workspacePath || "";
    activeProjectId.value = conversationMeta?.projectId || "";
    composerStore.clearUploads();

    try {
      await sessionStore.loadConversationMessages(targetConversationId);
      if (isStaleLoad()) return;

      await refreshConversationFiles(targetConversationId);
    } catch (err) {
      console.error("Failed to load conversation messages:", err);
      if (isStaleLoad()) return;
      conversationFiles.value = [];
    }
  }

  async function persistMessage(message?: ChatMessage, conversationId = activeConversationId.value) {
    if (!conversationId || !message) {
      return;
    }
    try {
      await appendPlainChatMessage(
        conversationId,
        message.role === "assistant" ? "assistant" : "user",
        message.content,
      );
      await refreshConversations();
    } catch (err) {
      console.error("Failed to persist message:", err);
    }
  }

  function clearAllSessionState() {
    activeConversationId.value = "";
    activeWorkspacePath.value = "";
    activeProjectId.value = "";
    composerStore.clearUploads();
    conversationFiles.value = [];
    sessionStore.clearActiveTurnRuntime();
  }

  async function handleNewChat() {
    if (isCreatingNewChat.value) return;

    if (!activeConversationId.value && sessionStore.activeSession.messages.length === 0 && !hasConversationContent()) {
      clearAllSessionState();
      return;
    }

    isCreatingNewChat.value = true;
    try {
      clearAllSessionState();
    } finally {
      isCreatingNewChat.value = false;
    }
  }

  async function handleNewChatInProject(project: ProjectMeta) {
    if (isCreatingNewChat.value) return;

    isCreatingNewChat.value = true;
    try {
      clearAllSessionState();
      activeProjectId.value = project.id;
      activeWorkspacePath.value = project.path;
    } finally {
      isCreatingNewChat.value = false;
    }
  }

  async function handleSelectConversation(id: string) {
    if (!id || id === activeConversationId.value) return;
    await loadConversation(id);
  }

  async function handleDeleteConversation(id: string) {
    if (!id) return;
    if (sessionStore.isConversationGenerating(id)) {
      emitToast({
        variant: "info",
        source: "delete-conversation",
        message: "该会话正在回复中，请先停止后再删除。",
      });
      return;
    }

    sessionStore.deleteSession(id);
    void clearBrowserTabState(id);

    const isCurrentActive = activeConversationId.value === id;
    if (isCurrentActive) {
      clearAllSessionState();
    }

    try {
      await deleteConversation(id);
      clearSubagents(id);
      layoutStore.pruneConversationFromHistory(id);
      await Promise.all([refreshConversations(), projectsStore.loadProjects()]);

      if (isCurrentActive) {
        const remaining = conversations.value.filter((item) => item.id !== id);
        if (remaining.length > 0) {
          await loadConversation(remaining[0].id);
        } else {
          clearAllSessionState();
        }
      }
    } catch (err) {
      console.error("Failed to delete conversation:", err);
      emitToast({
        variant: "error",
        source: "delete-conversation",
        message: "删除会话失败，请重试。",
      });
    }
  }

  async function handlePinConversation(id: string, pinned: boolean) {
    try {
      await setConversationPinned(id, pinned);
      await refreshConversations();
    } catch (err) {
      console.error("Failed to toggle pin for conversation:", err);
      emitToast({
        variant: "error",
        source: "pin-conversation",
        message: "固定/取消固定会话失败，请重试。",
      });
    }
  }

  async function handleHistoryCleared(event: CustomEvent<{ conversationId?: string }>) {
    const clearedId = event.detail?.conversationId;
    if (sessionStore.hasAnyGenerating) {
      emitToast({
        variant: "warning",
        source: "clear-history",
        message: "会话正在生成中，已在后台清空历史，生成结束后生效。",
      });
      return;
    }

    if (!clearedId || clearedId === activeConversationId.value) {
      if (activeConversationId.value) {
        await sessionStore.loadConversationMessages(activeConversationId.value);
      }
      sessionStore.clearActiveTurnRuntime();
    }
    await Promise.all([refreshConversations(), projectsStore.loadProjects()]);
  }

  async function handleDeleteProject(projectId: string, deleteConversations: boolean): Promise<boolean> {
    const targetId = projectId.trim();
    if (!targetId) return false;

    const affected = conversations.value.filter((c) => c.projectId === targetId);
    if (deleteConversations) {
      const busy = affected.find((c) => sessionStore.isConversationGenerating(c.id));
      if (busy) {
        emitToast({
          variant: "info",
          source: "delete-project",
          message: "该项目下有会话正在回复中，请先停止后再删除。",
        });
        return false;
      }
    }

    const activeWasAffected = affected.some((c) => c.id === activeConversationId.value);
    if (deleteConversations) {
      for (const conv of affected) {
        sessionStore.deleteSession(conv.id);
        void clearBrowserTabState(conv.id);
        clearSubagents(conv.id);
        layoutStore.pruneConversationFromHistory(conv.id);
      }
      if (activeWasAffected) {
        clearAllSessionState();
      }
    } else if (activeProjectId.value === targetId) {
      activeProjectId.value = "";
    }

    try {
      await projectsStore.removeProject(targetId, deleteConversations);
      await Promise.all([refreshConversations(), projectsStore.loadProjects()]);

      if (deleteConversations && activeWasAffected) {
        if (conversations.value.length > 0) {
          await loadConversation(conversations.value[0].id);
        } else {
          clearAllSessionState();
        }
      }
      return true;
    } catch (err) {
      console.error("Failed to delete project:", err);
      emitToast({
        variant: "error",
        source: "delete-project",
        message: "删除项目失败，请重试。",
      });
      return false;
    }
  }

  return {
    refreshConversationFiles,
    refreshActiveConversationFiles,
    refreshConversations,
    createNewConversation,
    loadConversation,
    persistMessage,
    handleNewChat,
    handleNewChatInProject,
    handleSelectConversation,
    handleDeleteConversation,
    handleDeleteProject,
    handlePinConversation,
    handleHistoryCleared,
  };
}

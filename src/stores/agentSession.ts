import { defineStore } from "pinia";
import { computed, reactive } from "vue";
import type {
  AssistantTranscriptSegment,
  ChatMessage,
  ContextCompactSummary,
  ContextUsage,
  ConversationUsageSummary,
  NeedsUserInputPayload,
  ToolExecutionEntry,
  TurnCost,
} from "@/lib/chat-types";
import type { LiveTurnStage } from "@/features/chat/controllers/chat-controller-types";
import {
  getConversationUsage,
  loadConversationHistory,
  loadConversationToolLogs,
} from "@/features/chat/services/chat-api";
import { sanitizeConsecutiveAssistantMessages } from "@/features/chat/controllers/chat-message-helpers";
import { parseNeedsUserInput } from "@/lib/chat-payloads";
import {
  appendTranscriptReasoning,
  appendTranscriptText,
  appendTranscriptTool,
} from "@/features/chat/utils/assistant-transcript";
import { useConversationStore } from "./conversation";
import type { NovaErrorInfo } from "@/lib/protocol";
import type { JsonValue } from "@/lib/serde_json/JsonValue";

export interface SessionRuntimeState {
  conversationId: string;
  messages: ChatMessage[];
  isGenerating: boolean;
  currentStage: LiveTurnStage;
  cognitiveState?: string;
  assistantResponse: string;
  assistantReasoning: string;
  assistantSegments: AssistantTranscriptSegment[];
  assistantTokenUsage?: number;
  assistantTurnCost?: TurnCost;
  toolExecutionLogs: ToolExecutionEntry[];
  pendingQuestion: NeedsUserInputPayload | null;
  pendingPermissionRequestId: string | null;
  currentTurnStartedAt: number | null;
  contextUsage?: ContextUsage;
  contextCompacts: ContextCompactSummary[];
  contextTokens: number;
  conversationUsage: ConversationUsageSummary | null;
  chatError: string | null;
  chatErrorInfo?: NovaErrorInfo | null;
  isCompacting: boolean;
  queuedCount: number;
  activeTurnId: string | null;
}

export function createInitialSessionState(conversationId: string): SessionRuntimeState {
  return {
    conversationId,
    messages: [],
    isGenerating: false,
    currentStage: "processing",
    cognitiveState: "idle",
    assistantResponse: "",
    assistantReasoning: "",
    assistantSegments: [],
    assistantTokenUsage: undefined,
    assistantTurnCost: undefined,
    toolExecutionLogs: [],
    pendingQuestion: null,
    pendingPermissionRequestId: null,
    currentTurnStartedAt: null,
    contextUsage: undefined,
    contextCompacts: [],
    contextTokens: 0,
    conversationUsage: null,
    chatError: null,
    chatErrorInfo: null,
    isCompacting: false,
    queuedCount: 0,
    activeTurnId: null,
  };
}

export const useAgentSessionStore = defineStore("agentSession", () => {
  const conversationStore = useConversationStore();
  const sessions = reactive<Record<string, SessionRuntimeState>>({});

  function getSession(convId?: string | null): SessionRuntimeState {
    const id = (convId ?? "").trim() || "__draft__";
    if (!sessions[id]) {
      sessions[id] = createInitialSessionState(id);
    }
    return sessions[id];
  }

  const activeSession = computed<SessionRuntimeState>(() => {
    return getSession(conversationStore.activeConversationId);
  });

  async function loadConversationMessages(conversationId: string) {
    if (!conversationId) return;
    const session = getSession(conversationId);
    try {
      const [saved, savedToolLogs] = await Promise.all([
        loadConversationHistory(conversationId),
        loadConversationToolLogs(conversationId).catch(() => []),
      ]);

      session.messages = sanitizeConsecutiveAssistantMessages(
        (saved || [])
          .filter(
            (msg) =>
              (msg.role === "user" || msg.role === "assistant") &&
              (!!msg.content || !!msg.reasoning || (msg.attachments?.length ?? 0) > 0 || (msg.cost?.transcriptSegments?.length ?? 0) > 0),
          )
          .map((msg, index) => ({
            id:
              msg.id != null && msg.id > 0
                ? String(msg.id)
                : `hist-${conversationId}-${index}`,
            role: msg.role as "user" | "assistant",
            content: msg.content,
            reasoning: msg.reasoning,
            attachments: msg.attachments,
            tokenUsage: msg.tokenUsage,
            cost: msg.cost,
            transcriptSegments: msg.cost?.transcriptSegments,
          })),
      );

      const logMap = new Map<string, ToolExecutionEntry>();
      for (const log of session.toolExecutionLogs) {
        logMap.set(log.id, log);
      }
      for (const log of (savedToolLogs || [])) {
        const existing = logMap.get(log.id);
        if (!existing || existing.status === "running" || log.status !== "running") {
          logMap.set(log.id, log);
        }
      }
      session.toolExecutionLogs = Array.from(logMap.values());

      try {
        session.conversationUsage = await getConversationUsage(conversationId);
      } catch {
        // non-blocking
      }

      // 从最近一条 assistant 消息恢复上下文窗口已用令牌
      for (let i = session.messages.length - 1; i >= 0; i--) {
        const msg = session.messages[i];
        if (msg.role === "assistant") {
          const promptTokens = (msg.cost?.inputTokens ?? 0) || (msg.tokenUsage ?? 0);
          if (promptTokens > 0) {
            session.contextTokens = promptTokens;
            session.contextUsage = {
              usedTokens: promptTokens,
              source: "actual",
            };
            break;
          }
        }
      }
    } catch (err) {
      console.error(`Failed to load history for conversation ${conversationId}:`, err);
    }
  }

  const turnToConversation = new Map<string, string>();

  function getSessionByTurnOrConv(turnOrConvId?: string): SessionRuntimeState {
    if (!turnOrConvId) return activeSession.value;
    const mapped = turnToConversation.get(turnOrConvId) || turnOrConvId;
    return getSession(mapped);
  }

  function handleTurnStarted(turnId: string, convId: string) {
    turnToConversation.set(turnId, convId);
    const session = getSession(convId);
    session.activeTurnId = turnId;
    session.isGenerating = true;
    session.queuedCount = Math.max(0, session.queuedCount - 1);
    session.currentStage = "processing";
    session.cognitiveState = "assembling_context";
    session.assistantResponse = "";
    session.assistantReasoning = "";
    session.assistantSegments = [];
    session.currentTurnStartedAt = Date.now();
    session.chatError = null;
  }

  function handleStateChanged(state: string, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.cognitiveState = state;
    if (
      state === "assembling_context" ||
      state === "model_inference" ||
      state === "executing_tool" ||
      state === "verifying_workspace" ||
      state === "reflecting"
    ) {
      session.isGenerating = true;
    } else if (state === "turn_complete" || state === "failed" || state === "idle") {
      session.isGenerating = false;
    }
  }

  function handleThinkingDelta(delta: string, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.assistantReasoning += delta;
    appendTranscriptReasoning(session.assistantSegments, delta);
  }

  function handleTextDelta(delta: string, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.assistantResponse += delta;
    appendTranscriptText(session.assistantSegments, delta);
  }

  function handleToolRequested(callId: string, toolName: string, args: JsonValue, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.toolExecutionLogs.push({
      id: callId,
      toolName,
      status: "running",
      input: typeof args === "string" ? args : JSON.stringify(args, null, 2),
      result: "",
      startedAt: Date.now(),
    });
    appendTranscriptTool(session.assistantSegments, callId);
  }

  function handleToolCompleted(callId: string, _toolName: string, output: string, isError: boolean, _durationMs: number, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    const entry = session.toolExecutionLogs.find((e) => e.id === callId);
    if (entry) {
      entry.status = isError ? "error" : "completed";
      entry.result = output;
      entry.finishedAt = Date.now();
    }
    if (!isError && output) {
      const needsUserInput = parseNeedsUserInput(output);
      if (needsUserInput) {
        session.pendingQuestion = needsUserInput;
      }
    }
  }

  function handleTokenUsage(usage: { input: number; output: number }, turnOrConvId?: string) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.assistantTokenUsage = usage.input + usage.output;
    if (usage.input > 0) {
      session.contextTokens = usage.input;
      session.contextUsage = {
        usedTokens: usage.input,
        source: "actual",
      };
    }
  }

  async function handleTurnFinished(turnId: string, _stopReason: string, turnOrConvId?: string) {
    const targetId = turnToConversation.get(turnId) || turnOrConvId || conversationStore.activeConversationId;
    turnToConversation.delete(turnId);
    const session = getSession(targetId);
    session.isGenerating = false;
    session.currentStage = "processing";
    session.cognitiveState = "idle";
    for (const tool of session.toolExecutionLogs) {
      if (tool.status === "running") {
        tool.status = _stopReason === "cancelled" ? "cancelled" : "error";
      }
    }
    try {
      if (targetId && targetId !== "__draft__") {
        await loadConversationMessages(targetId);
      }
    } finally {
      // 等历史消息落到 session.messages 后再清空实时流缓冲区，避免出现一帧空白导致列表高度骤缩、滚动条上跳
      const noNewerTurnStarted =
        !session.isGenerating && (!session.activeTurnId || session.activeTurnId === turnId);
      if (noNewerTurnStarted) {
        session.assistantResponse = "";
        session.assistantReasoning = "";
        session.assistantSegments = [];
        session.activeTurnId = null;
      }
    }
  }

  function handleTurnError(
    error: string,
    turnOrConvId?: string,
    errorInfo?: NovaErrorInfo | null,
  ) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    if (turnOrConvId) turnToConversation.delete(turnOrConvId);
    session.isGenerating = false;
    session.chatError = error;
    session.chatErrorInfo = errorInfo ?? null;
  }

  function dismissChatError(convId?: string) {
    const session = convId ? getSession(convId) : activeSession.value;
    session.chatError = null;
    session.chatErrorInfo = null;
  }

  function handlePermissionRequested(
    requestId: string,
    _toolName: string,
    payload: string,
    turnOrConvId?: string,
  ) {
    const session = getSessionByTurnOrConv(turnOrConvId);
    session.pendingPermissionRequestId = requestId;
    session.currentStage = "awaiting_approval";
    session.pendingQuestion = parseNeedsUserInput(payload);
  }

  function clearActiveTurnRuntime(convId?: string) {
    const session = convId ? getSession(convId) : activeSession.value;
    session.isGenerating = false;
    session.currentStage = "processing";
    session.assistantResponse = "";
    session.assistantReasoning = "";
    session.assistantSegments = [];
    session.assistantTokenUsage = undefined;
    session.assistantTurnCost = undefined;
    session.pendingQuestion = null;
    session.pendingPermissionRequestId = null;
    session.currentTurnStartedAt = null;
    session.queuedCount = 0;
    session.activeTurnId = null;
  }

  return {
    sessions,
    getSession,
    activeSession,
    loadConversationMessages,
    handleTurnStarted,
    handleStateChanged,
    handleThinkingDelta,
    handleTextDelta,
    handleToolRequested,
    handleToolCompleted,
    handleTokenUsage,
    handlePermissionRequested,
    handleTurnFinished,
    handleTurnError,
    dismissChatError,
    clearActiveTurnRuntime,
    hasAnyGenerating: computed(() => Object.values(sessions).some((s) => s.isGenerating)),
    isConversationGenerating(convId: string) {
      return !!sessions[convId]?.isGenerating;
    },
    deleteSession(convId: string) {
      delete sessions[convId];
    },
    clearAllSessions() {
      for (const k in sessions) {
        delete sessions[k];
      }
    },
  };
});


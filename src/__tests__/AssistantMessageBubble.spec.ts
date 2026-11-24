import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import AssistantMessageBubble from "../components/chat/messages/AssistantMessageBubble.vue";
import type { ChatMessage } from "../lib/chat-types";

function makeAssistantMessage(stopReason?: string): ChatMessage {
  return {
    id: "msg-1",
    role: "assistant",
    content: "",
    cost: {
      inputTokens: 100,
      outputTokens: 20,
      toolCalls: 1,
      toolDurationMs: 500,
      contextCompacts: [],
      stopReason,
      transcriptSegments: [{ type: "reasoning", text: "先看看工作区" }],
    },
  };
}

describe("AssistantMessageBubble", () => {
  it("renders interrupted notice when stopReason is cancelled or interrupted", () => {
    const cancelled = mount(AssistantMessageBubble, {
      props: {
        message: makeAssistantMessage("cancelled"),
        index: 0,
        copied: false,
        conversationTokenUsage: 120,
      },
    });
    expect(cancelled.get('[data-testid="turn-interrupted-notice"]').text()).toContain("回答已被取消");

    const interrupted = mount(AssistantMessageBubble, {
      props: {
        message: makeAssistantMessage("interrupted"),
        index: 0,
        copied: false,
        conversationTokenUsage: 120,
      },
    });
    expect(interrupted.get('[data-testid="turn-interrupted-notice"]').text()).toContain("连接或进程中断");
  });

  it("hides interrupted notice when turn completed normally", () => {
    const wrapper = mount(AssistantMessageBubble, {
      props: {
        message: makeAssistantMessage("end_turn"),
        index: 0,
        copied: false,
        conversationTokenUsage: 120,
      },
    });
    expect(wrapper.find('[data-testid="turn-interrupted-notice"]').exists()).toBe(false);
  });
});

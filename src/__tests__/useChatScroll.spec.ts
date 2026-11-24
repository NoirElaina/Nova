import { computed, ref } from "vue";
import { describe, expect, it } from "vitest";
import { useChatScroll } from "@/composables/useChatScroll";
import type { ChatMessage } from "@/lib/chat-types";

describe("useChatScroll", () => {
  it("keeps stickToBottom pinned and ignores programmatic scroll events when height grows", async () => {
    let scrollTopVal = 400;
    let scrollHeightVal = 1000;
    const clientHeightVal = 600;

    const el = {
      get scrollTop() {
        return scrollTopVal;
      },
      set scrollTop(v: number) {
        scrollTopVal = Math.max(0, Math.min(v, scrollHeightVal - clientHeightVal));
      },
      get scrollHeight() {
        return scrollHeightVal;
      },
      get clientHeight() {
        return clientHeightVal;
      },
      getBoundingClientRect: () => ({ top: 0 }),
      querySelectorAll: () => [],
      scrollTo: () => {},
    } as unknown as HTMLElement;

    const chatAreaRef = ref<HTMLElement | null>(el);
    const virtualRowsCount = computed(() => 2);
    const rowVirtualizer = ref({ scrollToIndex: () => {} });
    const messages = computed<ChatMessage[]>(() => []);
    const userTimelineItems = computed(() => []);

    const {
      stickToBottom,
      showScrollToBottom,
      pinToBottomIfSticky,
      handleChatScroll,
      handleChatWheel,
    } = useChatScroll({
      chatAreaRef,
      virtualRowsCount,
      rowVirtualizer,
      messages,
      userTimelineItems,
    });

    // 模拟新消息/测量完成使列表高度从 1000 涨到 1600
    scrollHeightVal = 1600;
    pinToBottomIfSticky();

    expect(stickToBottom.value).toBe(true);
    expect(showScrollToBottom.value).toBe(false);
    expect(scrollTopVal).toBe(1000);

    // 在 rAF 尚未复位 isProgrammaticScroll 前，即便触发一次 scroll 事件也不应误判取消贴底
    handleChatScroll();
    expect(stickToBottom.value).toBe(true);

    // 用户主动向上滚轮时应立即解除贴底
    handleChatWheel({ deltaY: -100 } as WheelEvent);
    expect(stickToBottom.value).toBe(false);
  });
});

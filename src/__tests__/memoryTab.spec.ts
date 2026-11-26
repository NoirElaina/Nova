import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";
import type { MemoryOverview } from "@/lib/protocol";

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
}));

import MemoryTab from "@/components/settings/tabs/MemoryTab.vue";

const baseOverview: MemoryOverview = {
  enabled: true,
  version: "v2",
  memoryRoot: "C:/Users/demo/.nova/memory",
  memorySummary: "v1\n\n## User Profile\n- Rust & Vue developer",
  memoryDoc: "# Knowledge\n- Prefers concise answers",
  rawMemoriesDoc: null,
  summaryBytes: 42,
  adHocNotes: [
    {
      relativePath: "extensions/ad_hoc/notes/2026-11-26-reply-lang.md",
      title: "Reply Language",
      updatedAt: 1700000000,
      sizeBytes: 64,
      preview: "Always reply in Chinese",
    },
  ],
  rolloutSummaries: [
    {
      conversationId: "12345678-aaaa-bbbb-cccc-000000000001",
      relativePath: "rollout_summaries/2026-11-26-demo-12345678.md",
      rolloutSlug: "demo-task",
      sourceUpdatedAt: 1700000000,
      generatedAt: 1700000010,
      selectedForPhase2: true,
      usageCount: 3,
      lastUsage: 1700000050,
      summaryPreview: "Verified cargo clippy & vitest workflow",
    },
  ],
  skills: ["rust-check"],
  stats: {
    stage1CompletedCount: 12,
    stage1PendingCount: 2,
    stage1RunningCount: 0,
    stage1ErrorCount: 0,
    phase2Running: false,
    lastConsolidationAt: 1700000100,
    lastConsolidationError: null,
    lastCompletedWatermark: 1700000000,
    cooldownRemainingSecs: 3600,
  },
};

describe("MemoryTab", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "get_settings") {
        return {
          memoryEnabled: true,
          memoryVersion: "v2",
          memoryModel: null,
        };
      }
      if (cmd === "get_memory_overview") {
        return baseOverview;
      }
      if (cmd === "trigger_memory_consolidation") {
        return {
          triggered: true,
          skippedReason: null,
          stage1Processed: 2,
          phase2Ran: true,
          error: null,
        };
      }
      if (cmd === "read_memory_file") {
        return `# File: ${String(args?.relativePath ?? "")}\nContent preview`;
      }
      return null;
    });
  });

  it("renders memory overview stats, summary, ad-hoc notes, and triggers consolidation", async () => {
    const wrapper = mount(MemoryTab);
    await flushPromises();

    expect(wrapper.text()).toContain("12");
    expect(wrapper.text()).toContain("42 / 10000 bytes");
    expect(wrapper.text()).toContain("Rust & Vue developer");
    expect(wrapper.text()).toContain("Reply Language");
    expect(wrapper.text()).toContain("demo-task");
    expect(wrapper.text()).toContain("rust-check");

    const consolidateBtn = wrapper
      .findAll("button")
      .find((b) => b.text().includes("立即整理记忆") || b.text().includes("Consolidate Now"));
    expect(consolidateBtn).toBeDefined();
    await consolidateBtn!.trigger("click");
    await flushPromises();

    expect(invokeMock).toHaveBeenCalledWith("trigger_memory_consolidation", { force: true });

    const viewBtns = wrapper
      .findAll("button")
      .filter((b) => b.text().trim() === "查看" || b.text().trim() === "View");
    expect(viewBtns.length).toBeGreaterThan(0);
    await viewBtns[0].trigger("click");
    await flushPromises();

    expect(invokeMock).toHaveBeenCalledWith("read_memory_file", {
      relativePath: "extensions/ad_hoc/notes/2026-11-26-reply-lang.md",
    });
    expect(wrapper.text()).toContain("Content preview");
  });
});

<script setup lang="ts">
import { ref, watch } from "vue";
import { Copy, Check, FolderOpen, TerminalSquare } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Checkbox } from "@/components/ui/checkbox";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import type { ProjectMeta } from "@/lib/chat-types";
import { emitToast } from "@/lib/toast";

const props = defineProps<{
  settingsProject: ProjectMeta | null;
  deleteTarget: { project: ProjectMeta; conversationCount: number } | null;
  busy?: boolean;
}>();

const emit = defineEmits<{
  (e: "close-settings"): void;
  (e: "save-settings", projectId: string, name: string): void;
  (e: "close-delete"): void;
  (e: "confirm-delete", projectId: string, deleteConversations: boolean): void;
}>();

const editingName = ref("");
const copiedPath = ref(false);
const deleteWithConversations = ref(false);

watch(
  () => props.settingsProject,
  (project) => {
    editingName.value = project?.name ?? "";
    copiedPath.value = false;
  },
  { immediate: true },
);

watch(
  () => props.deleteTarget,
  () => {
    deleteWithConversations.value = false;
  },
);

const submitSettings = () => {
  if (!props.settingsProject) return;
  const trimmed = editingName.value.trim();
  if (!trimmed) {
    emitToast({
      variant: "warning",
      source: "project-settings",
      message: "项目名称不能为空。",
    });
    return;
  }
  emit("save-settings", props.settingsProject.id, trimmed);
};

const copyPath = async () => {
  if (!props.settingsProject?.path) return;
  try {
    await navigator.clipboard.writeText(props.settingsProject.path);
    copiedPath.value = true;
    emitToast({
      variant: "success",
      source: "project-settings",
      message: "已复制项目路径。",
    });
    setTimeout(() => {
      copiedPath.value = false;
    }, 1500);
  } catch {
    emitToast({
      variant: "error",
      source: "project-settings",
      message: "复制路径失败。",
    });
  }
};
</script>

<template>
  <!-- 项目设置弹窗 -->
  <ConfirmDialog
    :model-value="Boolean(settingsProject)"
    title="项目设置"
    description="管理该项目分组的显示名称与关联工作区目录。"
    confirm-text="保存"
    cancel-text="取消"
    :busy="busy"
    @update:model-value="(open) => { if (!open) emit('close-settings'); }"
    @confirm="submitSettings"
  >
    <div v-if="settingsProject" class="mt-2 space-y-3.5 text-left">
      <div>
        <label class="mb-1.5 block text-[12px] font-medium text-[#475569] dark:text-[#cbd5e1]">
          项目名称
        </label>
        <Input
          v-model="editingName"
          class="h-9 w-full rounded-lg border-[#dbe3ea] bg-white text-[13px] text-[#111827] dark:border-[#3a3a3a] dark:bg-[#1e1e1e] dark:text-[#ececec]"
          placeholder="输入项目显示名称"
          @keydown.enter.prevent="submitSettings"
        />
      </div>

      <div>
        <div class="mb-1.5 flex items-center justify-between">
          <span class="text-[12px] font-medium text-[#475569] dark:text-[#cbd5e1]">
            {{ settingsProject.kind === "ssh" ? "远端目录路径" : "工作区目录" }}
          </span>
          <span class="inline-flex items-center gap-1 rounded bg-[#eef2f7] px-1.5 py-0.5 text-[11px] text-[#475569] dark:bg-[#333] dark:text-[#cbd5e1]">
            <TerminalSquare v-if="settingsProject.kind === 'ssh'" class="h-3 w-3" />
            <FolderOpen v-else class="h-3 w-3" />
            {{ settingsProject.kind === "ssh" ? "SSH" : "Local" }}
          </span>
        </div>
        <div class="flex items-center gap-1.5 rounded-lg border border-[#e5e7eb] bg-[#f8fafc] px-2.5 py-2 text-[12px] text-[#475569] dark:border-[#383838] dark:bg-[#1b1b1b] dark:text-[#b4b4b4]">
          <span class="min-w-0 flex-1 break-all font-mono">{{ settingsProject.path }}</span>
          <Button
            variant="ghost"
            size="icon-sm"
            class="h-6 w-6 shrink-0 text-[#64748b] hover:text-[#111827] dark:hover:text-white"
            title="复制路径"
            @click="copyPath"
          >
            <Check v-if="copiedPath" class="h-3.5 w-3.5 text-emerald-600" />
            <Copy v-else class="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
    </div>
  </ConfirmDialog>

  <!-- 删除项目确认弹窗 -->
  <ConfirmDialog
    :model-value="Boolean(deleteTarget)"
    :title="deleteTarget ? `删除项目「${deleteTarget.project.name}」` : '删除项目'"
    description="删除项目分组后，不会影响硬盘上的原始项目文件。"
    confirm-text="确认删除"
    cancel-text="取消"
    destructive
    :busy="busy"
    @update:model-value="(open) => { if (!open) emit('close-delete'); }"
    @confirm="() => { if (deleteTarget) emit('confirm-delete', deleteTarget.project.id, deleteWithConversations); }"
  >
    <div v-if="deleteTarget && deleteTarget.conversationCount > 0" class="mt-2">
      <label class="flex cursor-pointer items-center gap-2 rounded-lg border border-[#e5e7eb] bg-[#f8fafc] px-3 py-2 text-[12.5px] text-[#334155] dark:border-[#3a3a3a] dark:bg-[#1e1e1e] dark:text-[#d4d4d4]">
        <Checkbox
          :model-value="deleteWithConversations"
          @update:model-value="(val) => { deleteWithConversations = val === true; }"
        />
        <span>同时永久删除该项目下的 {{ deleteTarget.conversationCount }} 条历史会话</span>
      </label>
      <p v-if="!deleteWithConversations" class="mt-1.5 text-[11.5px] text-[#64748b] dark:text-[#9ca3af]">
        未勾选时，仅移除项目分组，原有会话将保留在顶部未分组列表中。
      </p>
    </div>
  </ConfirmDialog>
</template>

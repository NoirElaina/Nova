<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emitToast } from '@/lib/toast'
import type { MemoryConsolidationOutcome, MemoryOverview } from '@/lib/protocol'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/checkbox'
import { ConfirmDialog } from '@/components/ui/confirm-dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import {
  getStoredUiLanguage,
  normalizeUiLanguage,
  type UiLanguage,
} from '@/lib/ui-preferences'

const uiLanguage = ref<UiLanguage>(getStoredUiLanguage())
const isLoading = ref(false)
const isSavingSettings = ref(false)
const isConsolidating = ref(false)
const isSavingNote = ref(false)
const isClearingMemory = ref(false)
const deletingNotePath = ref<string | null>(null)
const confirmDialogOpen = ref(false)

const overview = ref<MemoryOverview | null>(null)
const memoryEnabled = ref(true)
const memoryVersion = ref<'v2' | 'v1'>('v2')
const memoryModel = ref('')
const newNoteContent = ref('')
const activeDocTab = ref<'summary' | 'memory' | 'raw'>('summary')

const previewPath = ref<string | null>(null)
const previewContent = ref<string>('')
const isLoadingPreview = ref(false)

const localeTexts = {
  'zh-CN': {
    settingsTitle: '跨会话记忆系统（双阶段异步架构）',
    settingsDesc: '自动在后台从历史空闲会话抽取摘要，并每日（24 小时冷却）按 Git/哈希增量整理全局记忆（若无新增内容自动跳过，零额外 Token 消耗）。',
    enableLabel: '启用全局记忆与自动整理',
    enableDesc: '关闭后不再向提示词注入 memory_summary.md，也不会在后台运行阶段一/二提取。',
    versionLabel: '提取与整理版本',
    versionV2: 'V2 — 精选摘要索引 + 按需查阅（推荐）',
    versionV1: 'V1 — 完整原始记忆 + 技能沉淀 + 知识库',
    modelLabel: '后台提取专用模型（可选）',
    modelPlaceholder: '留空则默认复用当前对话主模型',
    saveModelBtn: '保存模型配置',
    consolidateBtn: '立即整理记忆',
    consolidating: '整理中...',
    refreshBtn: '刷新',
    clearBtn: '清空全部记忆',
    clearing: '清空中...',
    completedLabel: '已提取会话',
    pendingLabel: '待提取会话',
    runningLabel: '提取中',
    errorLabel: '失败待重试',
    lastRunLabel: '上次整理：',
    neverRun: '尚未执行过整理',
    cooldownLabel: '每日冷却剩余：',
    cooldownReady: '已就绪（有新内容即整理）',
    phase2Running: '阶段二整理运行中...',
    storageRootLabel: '存储目录：',
    docsTitle: '记忆索引与知识库',
    docsDesc: '每次会话启动仅把精简后的 memory_summary.md（上限 10,000 字节 / 2,500 tokens）注入上下文，其余细节按需通过 memory_read / memory_search 检索。',
    tabSummary: '摘要索引 (memory_summary.md)',
    tabMemory: '完整知识 (MEMORY.md)',
    tabRaw: '原始任务集 (raw_memories.md)',
    skillsLabel: '沉淀技能：',
    emptyDoc: '暂无已生成的记忆文档（有真实对话历史或添加便签后点「立即整理记忆」即可生成）。',
    notesTitle: '即时记忆便签 (extensions/ad_hoc/notes/)',
    notesDesc: '当你明确告诉 AI「记住/忘掉/更正」，或在此手动添加后，会立即落盘并在下次整理合并进全局记忆。',
    notePlaceholder: '例如：默认用中文回复；修改 Rust 代码后需跑 cargo check 与单元测试。',
    addNoteBtn: '添加便签',
    addingNote: '保存中...',
    noNotes: '暂无即时记忆便签。',
    viewBtn: '查看',
    deleteBtn: '删除',
    closePreview: '收起预览',
    rolloutsTitle: '会话抽取摘录 (rollout_summaries/)',
    rolloutsDesc: '按 AI 实际回答末尾的记忆引用热度排序；长期未被引用或已删除的会话会在下次整理时自动淘汰。',
    noRollouts: '暂无历史会话抽取记录。',
    selectedBadge: '已入库整理',
    usageCountPrefix: '引用 ',
    usageCountSuffix: ' 次',
    confirmTitle: '清空全部全局记忆？',
    confirmDesc: '将彻底清除 memory 目录全部文件与数据库 stage1_outputs / 整理进度状态，不可撤销。',
    cancel: '取消',
    confirm: '确认清空',
    saveDone: '记忆设置已保存。',
    saveFailed: '保存记忆设置失败：',
    addDone: '已写入即时记忆便签，已标记待整理。',
    addFailed: '添加便签失败：',
    deleteDone: '已删除便签。',
    deleteFailed: '删除便签失败：',
    clearDone: '已清空全部记忆与状态。',
    clearFailed: '清空失败：',
    consolidateDone: '记忆整理完成：新提取 {s1} 条会话，{p2}',
    p2Executed: '阶段二已完成全局整理',
    p2Skipped: '阶段二跳过（{reason}）',
    consolidateFailed: '记忆整理失败：',
    loading: '加载中...',
  },
  'en-US': {
    settingsTitle: 'Cross-Session Memory (Two-Phase Asynchronous Architecture)',
    settingsDesc: 'Extracts structured rollout summaries in background and consolidates daily (24h cooldown; skipped with zero tokens if no new content).',
    enableLabel: 'Enable global memory & background consolidation',
    enableDesc: 'When disabled, memory_summary.md and memory tools are omitted and background jobs do not run.',
    versionLabel: 'Pipeline version',
    versionV2: 'V2 — Compact Summary Index + On-Demand Summaries (Recommended)',
    versionV1: 'V1 — Full Raw Memories + Skills Distillation + MEMORY.md',
    modelLabel: 'Background memory model (optional)',
    modelPlaceholder: 'Leave empty to reuse the active chat model',
    saveModelBtn: 'Save Model',
    consolidateBtn: 'Consolidate Now',
    consolidating: 'Consolidating...',
    refreshBtn: 'Refresh',
    clearBtn: 'Clear All Memory',
    clearing: 'Clearing...',
    completedLabel: 'Extracted Sessions',
    pendingLabel: 'Pending',
    runningLabel: 'Running',
    errorLabel: 'Retryable Errors',
    lastRunLabel: 'Last consolidation: ',
    neverRun: 'Never run yet',
    cooldownLabel: 'Daily cooldown left: ',
    cooldownReady: 'Ready (runs when dirty)',
    phase2Running: 'Phase 2 consolidation running...',
    storageRootLabel: 'Memory Root: ',
    docsTitle: 'Memory Summary & Knowledge Base',
    docsDesc: 'Only memory_summary.md (capped at 10,000 bytes / 2,500 tokens) is loaded at session startup; details are fetched on demand via memory_read / memory_search.',
    tabSummary: 'Summary (memory_summary.md)',
    tabMemory: 'Knowledge (MEMORY.md)',
    tabRaw: 'Raw Tasks (raw_memories.md)',
    skillsLabel: 'Distilled skills: ',
    emptyDoc: 'No generated memory document yet. Run conversations or add notes, then click "Consolidate Now".',
    notesTitle: 'Ad-hoc Memory Notes (extensions/ad_hoc/notes/)',
    notesDesc: 'Explicit remember/forget/correction directives are recorded here immediately and merged on the next consolidation run.',
    notePlaceholder: 'Example: Reply in Chinese by default; always verify Rust tests after edits.',
    addNoteBtn: 'Add Note',
    addingNote: 'Saving...',
    noNotes: 'No ad-hoc notes yet.',
    viewBtn: 'View',
    deleteBtn: 'Delete',
    closePreview: 'Close Preview',
    rolloutsTitle: 'Extracted Session Summaries (rollout_summaries/)',
    rolloutsDesc: 'Ranked by assistant memory citation counts; stale or deleted conversations are pruned automatically on consolidation.',
    noRollouts: 'No extracted session summaries yet.',
    selectedBadge: 'Consolidated',
    usageCountPrefix: 'Cited ',
    usageCountSuffix: 'x',
    confirmTitle: 'Clear all global memory?',
    confirmDesc: 'This deletes all files under the memory folder and resets stage1_outputs / consolidation jobs. This cannot be undone.',
    cancel: 'Cancel',
    confirm: 'Confirm Clear',
    saveDone: 'Memory settings saved.',
    saveFailed: 'Failed to save memory settings: ',
    addDone: 'Ad-hoc note saved and marked for consolidation.',
    addFailed: 'Failed to save note: ',
    deleteDone: 'Ad-hoc note deleted.',
    deleteFailed: 'Failed to delete note: ',
    clearDone: 'All memory data cleared.',
    clearFailed: 'Failed to clear memory: ',
    consolidateDone: 'Consolidation finished: extracted {s1} session(s), {p2}',
    p2Executed: 'Phase 2 updated memory artifacts',
    p2Skipped: 'Phase 2 skipped ({reason})',
    consolidateFailed: 'Consolidation failed: ',
    loading: 'Loading...',
  },
} as const

const t = computed(() => localeTexts[uiLanguage.value])

const activeDocContent = computed(() => {
  if (!overview.value) return ''
  if (activeDocTab.value === 'summary') return overview.value.memorySummary ?? ''
  if (activeDocTab.value === 'memory') return overview.value.memoryDoc ?? ''
  return overview.value.rawMemoriesDoc ?? ''
})

const formatTimestamp = (epochSecs: number | null | undefined) => {
  if (!epochSecs || epochSecs <= 0) return t.value.neverRun
  return new Date(epochSecs * 1000).toLocaleString()
}

const formatDuration = (secs: number) => {
  if (secs <= 0) return t.value.cooldownReady
  const h = Math.floor(secs / 3600)
  const m = Math.floor((secs % 3600) / 60)
  return h > 0 ? `${h}h ${m}m` : `${m}m ${secs % 60}s`
}

const loadOverview = async () => {
  if (isLoading.value) return
  isLoading.value = true
  try {
    const [settings, data] = await Promise.all([
      invoke<Record<string, unknown>>('get_settings'),
      invoke<MemoryOverview>('get_memory_overview'),
    ])
    memoryEnabled.value = settings.memoryEnabled !== false
    memoryVersion.value = settings.memoryVersion === 'v1' ? 'v1' : 'v2'
    memoryModel.value = typeof settings.memoryModel === 'string' ? settings.memoryModel : ''
    overview.value = data
  } catch (error) {
    console.error('Failed to load memory overview:', error)
  } finally {
    isLoading.value = false
  }
}

const persistMemorySettings = async () => {
  if (isSavingSettings.value) return
  isSavingSettings.value = true
  try {
    const baseSettings = await invoke<Record<string, unknown>>('get_settings')
    const trimmedModel = memoryModel.value.trim()
    const nextSettings: Record<string, unknown> = {
      ...baseSettings,
      memoryEnabled: memoryEnabled.value,
      memoryVersion: memoryVersion.value,
      memoryModel: trimmedModel ? trimmedModel : null,
    }
    await invoke('save_settings', { settings: nextSettings })
    emitToast({
      variant: 'success',
      source: 'global-memory',
      message: t.value.saveDone,
    })
    await loadOverview()
  } catch (error) {
    emitToast({
      variant: 'error',
      source: 'global-memory',
      message: `${t.value.saveFailed}${String(error)}`,
    })
  } finally {
    isSavingSettings.value = false
  }
}

const onToggleEnabled = (checked: boolean | 'indeterminate') => {
  memoryEnabled.value = checked === true
  void persistMemorySettings()
}

const onVersionChange = (value: unknown) => {
  if (value === 'v1' || value === 'v2') {
    memoryVersion.value = value
    void persistMemorySettings()
  }
}

const runConsolidation = async () => {
  if (isConsolidating.value) return
  isConsolidating.value = true
  try {
    const outcome = await invoke<MemoryConsolidationOutcome>('trigger_memory_consolidation', {
      force: true,
    })
    if (outcome.error) {
      emitToast({
        variant: 'error',
        source: 'global-memory',
        message: `${t.value.consolidateFailed}${outcome.error}`,
      })
    } else {
      const p2 = outcome.phase2Ran
        ? t.value.p2Executed
        : t.value.p2Skipped.replace('{reason}', outcome.skippedReason ?? 'up_to_date')
      emitToast({
        variant: 'success',
        source: 'global-memory',
        message: t.value.consolidateDone
          .replace('{s1}', String(outcome.stage1Processed))
          .replace('{p2}', p2),
      })
    }
    await loadOverview()
  } catch (error) {
    emitToast({
      variant: 'error',
      source: 'global-memory',
      message: `${t.value.consolidateFailed}${String(error)}`,
    })
  } finally {
    isConsolidating.value = false
  }
}

const saveNote = async () => {
  const content = newNoteContent.value.trim()
  if (!content || isSavingNote.value) return
  isSavingNote.value = true
  try {
    await invoke('add_memory_entry', { content })
    newNoteContent.value = ''
    emitToast({
      variant: 'success',
      source: 'global-memory',
      message: t.value.addDone,
    })
    await loadOverview()
  } catch (error) {
    emitToast({
      variant: 'error',
      source: 'global-memory',
      message: `${t.value.addFailed}${String(error)}`,
    })
  } finally {
    isSavingNote.value = false
  }
}

const removeNote = async (relativePath: string) => {
  if (deletingNotePath.value !== null) return
  deletingNotePath.value = relativePath
  try {
    await invoke('delete_memory_note', { relativePath })
    if (previewPath.value === relativePath) {
      previewPath.value = null
      previewContent.value = ''
    }
    emitToast({
      variant: 'success',
      source: 'global-memory',
      message: t.value.deleteDone,
    })
    await loadOverview()
  } catch (error) {
    emitToast({
      variant: 'error',
      source: 'global-memory',
      message: `${t.value.deleteFailed}${String(error)}`,
    })
  } finally {
    deletingNotePath.value = null
  }
}

const openFilePreview = async (relativePath: string) => {
  if (isLoadingPreview.value) return
  isLoadingPreview.value = true
  previewPath.value = relativePath
  try {
    previewContent.value = await invoke<string>('read_memory_file', { relativePath })
  } catch (error) {
    previewContent.value = String(error)
  } finally {
    isLoadingPreview.value = false
  }
}

const clearAllMemory = async () => {
  if (isClearingMemory.value) return
  isClearingMemory.value = true
  try {
    await invoke('clear_memory_entries')
    previewPath.value = null
    previewContent.value = ''
    emitToast({
      variant: 'success',
      source: 'global-memory',
      message: t.value.clearDone,
    })
    await loadOverview()
  } catch (error) {
    emitToast({
      variant: 'error',
      source: 'global-memory',
      message: `${t.value.clearFailed}${String(error)}`,
    })
  } finally {
    isClearingMemory.value = false
    confirmDialogOpen.value = false
  }
}

const handleUiLanguageUpdated = (event: Event) => {
  const customEvent = event as CustomEvent<{ language?: unknown }>
  uiLanguage.value = normalizeUiLanguage(customEvent.detail?.language ?? getStoredUiLanguage())
}

onMounted(() => {
  window.addEventListener('ui-language-updated', handleUiLanguageUpdated as EventListener)
  void loadOverview()
})

onUnmounted(() => {
  window.removeEventListener('ui-language-updated', handleUiLanguageUpdated as EventListener)
})
</script>

<template>
  <div class="px-6 py-4 flex flex-col gap-3 h-full overflow-y-auto">
    <ConfirmDialog
      v-model="confirmDialogOpen"
      :title="t.confirmTitle"
      :description="t.confirmDesc"
      :confirm-text="t.confirm"
      :cancel-text="t.cancel"
      :busy="isClearingMemory"
      destructive
      @confirm="clearAllMemory"
    />

    <!-- 卡片 1：流水线设置与运行状态 -->
    <Card class="border-[#e5e7eb] dark:border-[#333]">
      <CardHeader class="px-4 pb-2">
        <CardTitle class="text-[13.5px] text-[#111827] dark:text-[#f3f4f6]">{{ t.settingsTitle }}</CardTitle>
        <CardDescription class="text-[12px]">{{ t.settingsDesc }}</CardDescription>
      </CardHeader>
      <CardContent class="px-4 pt-0 space-y-3">
        <div class="flex items-center justify-between gap-4 py-1.5 border-b border-[#eef0f3] dark:border-[#2c2c2c]">
          <div class="min-w-0">
            <Label for="memory-enabled-switch" class="text-[13px] font-medium text-[#111827] dark:text-[#f3f4f6]">
              {{ t.enableLabel }}
            </Label>
            <p class="mt-0.5 text-[11.5px] text-[#64748b] dark:text-[#9ca3af]">{{ t.enableDesc }}</p>
          </div>
          <Checkbox
            id="memory-enabled-switch"
            class="shrink-0"
            :model-value="memoryEnabled"
            :disabled="isSavingSettings"
            @update:model-value="onToggleEnabled"
          />
        </div>

        <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
          <div class="space-y-1">
            <Label class="text-[12px] text-[#374151] dark:text-[#d7d7d7]">{{ t.versionLabel }}</Label>
            <Select :model-value="memoryVersion" @update:model-value="onVersionChange">
              <SelectTrigger class="h-8 text-[12px]">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="v2">{{ t.versionV2 }}</SelectItem>
                <SelectItem value="v1">{{ t.versionV1 }}</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div class="space-y-1">
            <Label class="text-[12px] text-[#374151] dark:text-[#d7d7d7]">{{ t.modelLabel }}</Label>
            <div class="flex gap-1.5">
              <Input
                v-model="memoryModel"
                :placeholder="t.modelPlaceholder"
                class="h-8 text-[12px]"
              />
              <Button
                variant="outline"
                size="sm"
                class="h-8 shrink-0 text-[12px]"
                :disabled="isSavingSettings"
                @click="persistMemorySettings"
              >
                {{ t.saveModelBtn }}
              </Button>
            </div>
          </div>
        </div>

        <!-- 状态徽章栏 -->
        <div
          v-if="overview"
          class="rounded-lg border border-[#e5e7eb] dark:border-[#333] bg-[#f9fafb] dark:bg-[#1e1e1e] px-3 py-2.5 space-y-1.5 text-[12px]"
        >
          <div class="flex flex-wrap items-center gap-2">
            <Badge variant="secondary">{{ t.completedLabel }}: {{ overview.stats.stage1CompletedCount }}</Badge>
            <Badge variant="outline">{{ t.pendingLabel }}: {{ overview.stats.stage1PendingCount }}</Badge>
            <Badge v-if="overview.stats.stage1RunningCount > 0" variant="default">
              {{ t.runningLabel }}: {{ overview.stats.stage1RunningCount }}
            </Badge>
            <Badge v-if="overview.stats.stage1ErrorCount > 0" variant="destructive">
              {{ t.errorLabel }}: {{ overview.stats.stage1ErrorCount }}
            </Badge>
            <Badge v-if="overview.stats.phase2Running" variant="default">{{ t.phase2Running }}</Badge>
          </div>
          <div class="flex flex-wrap gap-x-4 gap-y-1 text-[11.5px] text-[#64748b] dark:text-[#9ca3af]">
            <span>{{ t.lastRunLabel }}{{ formatTimestamp(overview.stats.lastConsolidationAt) }}</span>
            <span>{{ t.cooldownLabel }}{{ formatDuration(overview.stats.cooldownRemainingSecs) }}</span>
          </div>
          <div class="text-[11px] text-[#64748b] dark:text-[#9ca3af] truncate" :title="overview.memoryRoot">
            {{ t.storageRootLabel }}{{ overview.memoryRoot }}
          </div>
          <div
            v-if="overview.stats.lastConsolidationError"
            class="text-[11.5px] text-red-600 dark:text-red-400 break-words"
          >
            {{ overview.stats.lastConsolidationError }}
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <Button size="sm" :disabled="isConsolidating" @click="runConsolidation">
            {{ isConsolidating ? t.consolidating : t.consolidateBtn }}
          </Button>
          <Button variant="outline" size="sm" :disabled="isLoading" @click="loadOverview">
            {{ isLoading ? t.loading : t.refreshBtn }}
          </Button>
          <Button
            variant="outline"
            size="sm"
            class="text-red-600 hover:text-red-700 dark:text-red-400"
            :disabled="isClearingMemory"
            @click="confirmDialogOpen = true"
          >
            {{ isClearingMemory ? t.clearing : t.clearBtn }}
          </Button>
        </div>
      </CardContent>
    </Card>

    <!-- 卡片 2：memory_summary.md / MEMORY.md / raw_memories.md 预览 -->
    <Card class="border-[#e5e7eb] dark:border-[#333]">
      <CardHeader class="px-4 pb-2">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <CardTitle class="text-[13.5px] text-[#111827] dark:text-[#f3f4f6]">{{ t.docsTitle }}</CardTitle>
            <CardDescription class="text-[12px]">{{ t.docsDesc }}</CardDescription>
          </div>
          <Badge v-if="overview" variant="outline">
            {{ overview.summaryBytes }} / 10000 bytes
          </Badge>
        </div>
      </CardHeader>
      <CardContent class="px-4 pt-0 space-y-2.5">
        <div class="flex flex-wrap gap-1.5">
          <Button
            size="sm"
            :variant="activeDocTab === 'summary' ? 'default' : 'outline'"
            class="h-7 text-[11.5px]"
            @click="activeDocTab = 'summary'"
          >
            {{ t.tabSummary }}
          </Button>
          <Button
            size="sm"
            :variant="activeDocTab === 'memory' ? 'default' : 'outline'"
            class="h-7 text-[11.5px]"
            @click="activeDocTab = 'memory'"
          >
            {{ t.tabMemory }}
          </Button>
          <Button
            v-if="overview?.rawMemoriesDoc || memoryVersion === 'v1'"
            size="sm"
            :variant="activeDocTab === 'raw' ? 'default' : 'outline'"
            class="h-7 text-[11.5px]"
            @click="activeDocTab = 'raw'"
          >
            {{ t.tabRaw }}
          </Button>
        </div>

        <div
          v-if="overview && overview.skills.length > 0"
          class="flex flex-wrap items-center gap-1.5 text-[11.5px]"
        >
          <span class="text-[#64748b] dark:text-[#9ca3af]">{{ t.skillsLabel }}</span>
          <Badge v-for="sk in overview.skills" :key="sk" variant="secondary">{{ sk }}</Badge>
        </div>

        <div class="rounded-lg border border-[#e5e7eb] dark:border-[#333] bg-[#f9fafb] dark:bg-[#1e1e1e] p-3 max-h-64 overflow-y-auto">
          <pre
            v-if="activeDocContent.trim()"
            class="whitespace-pre-wrap break-words font-mono text-[11.5px] leading-relaxed text-[#111827] dark:text-[#ececec]"
          >{{ activeDocContent }}</pre>
          <div v-else class="text-[12px] text-[#64748b] dark:text-[#9ca3af]">
            {{ t.emptyDoc }}
          </div>
        </div>
      </CardContent>
    </Card>

    <!-- 卡片 3：即时记忆便签 (extensions/ad_hoc/notes/) -->
    <Card class="border-[#e5e7eb] dark:border-[#333]">
      <CardHeader class="px-4 pb-2">
        <CardTitle class="text-[13.5px] text-[#111827] dark:text-[#f3f4f6]">{{ t.notesTitle }}</CardTitle>
        <CardDescription class="text-[12px]">{{ t.notesDesc }}</CardDescription>
      </CardHeader>
      <CardContent class="px-4 pt-0 space-y-2.5">
        <Textarea
          v-model="newNoteContent"
          rows="2"
          :placeholder="t.notePlaceholder"
          class="min-h-16 text-[12.5px]"
        />
        <Button
          size="sm"
          :disabled="isSavingNote || !newNoteContent.trim()"
          @click="saveNote"
        >
          {{ isSavingNote ? t.addingNote : t.addNoteBtn }}
        </Button>

        <div class="rounded-lg border border-[#e5e7eb] dark:border-[#333] bg-[#f9fafb] dark:bg-[#1e1e1e]">
          <div v-if="!overview || overview.adHocNotes.length === 0" class="px-3 py-3 text-[12px] text-[#64748b] dark:text-[#9ca3af]">
            {{ t.noNotes }}
          </div>
          <div v-else class="max-h-56 overflow-y-auto divide-y divide-[#e5e7eb] dark:divide-[#333]">
            <div
              v-for="note in overview.adHocNotes"
              :key="note.relativePath"
              class="flex items-start justify-between gap-3 px-3 py-2"
            >
              <div class="min-w-0">
                <div class="text-[12.5px] font-medium text-[#111827] dark:text-[#f3f4f6] truncate">
                  {{ note.title }}
                </div>
                <div class="text-[11.5px] text-[#64748b] dark:text-[#9ca3af] break-words">
                  {{ note.preview }}
                </div>
                <div class="text-[10.5px] text-[#94a3b8] dark:text-[#737373]">
                  {{ note.relativePath }}
                </div>
              </div>
              <div class="flex items-center gap-1 shrink-0">
                <Button
                  variant="ghost"
                  size="sm"
                  class="h-7 px-2 text-[11px]"
                  @click="openFilePreview(note.relativePath)"
                >
                  {{ t.viewBtn }}
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  class="h-7 px-2 text-[11px] text-red-500 hover:bg-red-50 dark:text-red-400 dark:hover:bg-red-950/30"
                  :disabled="deletingNotePath === note.relativePath"
                  @click="removeNote(note.relativePath)"
                >
                  {{ t.deleteBtn }}
                </Button>
              </div>
            </div>
          </div>
        </div>
      </CardContent>
    </Card>

    <!-- 卡片 4：会话抽取摘录与引用热度 -->
    <Card class="border-[#e5e7eb] dark:border-[#333]">
      <CardHeader class="px-4 pb-2">
        <CardTitle class="text-[13.5px] text-[#111827] dark:text-[#f3f4f6]">{{ t.rolloutsTitle }}</CardTitle>
        <CardDescription class="text-[12px]">{{ t.rolloutsDesc }}</CardDescription>
      </CardHeader>
      <CardContent class="px-4 pt-0 space-y-2.5">
        <div
          v-if="previewPath"
          class="rounded-lg border border-blue-200 dark:border-blue-900/50 bg-blue-50/40 dark:bg-blue-950/20 p-3 space-y-2"
        >
          <div class="flex items-center justify-between gap-2">
            <span class="text-[11.5px] font-mono text-[#111827] dark:text-[#e5e7eb] truncate">{{ previewPath }}</span>
            <Button size="sm" variant="ghost" class="h-6 px-2 text-[11px]" @click="previewPath = null">
              {{ t.closePreview }}
            </Button>
          </div>
          <pre class="max-h-56 overflow-y-auto whitespace-pre-wrap break-words font-mono text-[11px] text-[#111827] dark:text-[#ececec]">{{ isLoadingPreview ? t.loading : previewContent }}</pre>
        </div>

        <div class="rounded-lg border border-[#e5e7eb] dark:border-[#333] bg-[#f9fafb] dark:bg-[#1e1e1e]">
          <div v-if="!overview || overview.rolloutSummaries.length === 0" class="px-3 py-3 text-[12px] text-[#64748b] dark:text-[#9ca3af]">
            {{ t.noRollouts }}
          </div>
          <div v-else class="max-h-64 overflow-y-auto divide-y divide-[#e5e7eb] dark:divide-[#333]">
            <div
              v-for="item in overview.rolloutSummaries"
              :key="item.conversationId"
              class="flex items-start justify-between gap-3 px-3 py-2"
            >
              <div class="min-w-0 space-y-0.5">
                <div class="flex flex-wrap items-center gap-1.5">
                  <span class="text-[12px] font-medium text-[#111827] dark:text-[#f3f4f6]">
                    {{ item.rolloutSlug || item.conversationId.slice(0, 8) }}
                  </span>
                  <Badge v-if="item.selectedForPhase2" variant="secondary" class="text-[10px]">
                    {{ t.selectedBadge }}
                  </Badge>
                  <Badge variant="outline" class="text-[10px]">
                    {{ t.usageCountPrefix }}{{ item.usageCount }}{{ t.usageCountSuffix }}
                  </Badge>
                </div>
                <div class="text-[11.5px] text-[#64748b] dark:text-[#9ca3af] break-words">
                  {{ item.summaryPreview }}
                </div>
              </div>
              <Button
                v-if="item.relativePath"
                variant="ghost"
                size="sm"
                class="h-7 px-2 text-[11px] shrink-0"
                @click="openFilePreview(item.relativePath)"
              >
                {{ t.viewBtn }}
              </Button>
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  </div>
</template>

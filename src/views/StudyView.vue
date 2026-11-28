<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue';
import { errorMessage } from '../api';
import { vocabulary, type Library, type StudyCard, type StudyPage, type StudyRating } from '../vocabulary';

const props = defineProps<{ libraries: Library[]; initial: string | null }>();
const emit = defineEmits<{ back: []; changed: [] }>();
const scope = ref(props.initial);
const scopeName = computed(() => props.libraries.find(lib => lib.id === scope.value)?.name ?? '全部启用词库');
const session = ref('');
const phase = ref<'setup' | 'load' | 'question' | 'answer' | 'empty'>('setup');
const card = ref<StudyCard | null>(null);
const pending = ref<StudyRating>();
const conflict = ref(false);
const busy = ref(false), error = ref(''), count = ref(0);
const due = ref<number | null>(null), now = ref(Date.now());
const secondsLeft = computed(() => Math.max(0, Math.ceil(((due.value ?? now.value) - now.value) / 1000)));
const labels = ['忘记', '困难', '记得', '轻松'];
const primary = ref<HTMLElement>(), question = ref<HTMLElement>();
const dates = new Intl.DateTimeFormat(undefined, { year: 'numeric', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' });
let activeSince: number | null = null, elapsed = 0, focused = document.hasFocus();
let tick: ReturnType<typeof setInterval> | undefined;
function pauseClock() {
  if (activeSince !== null) elapsed = Math.min(120_000, elapsed + performance.now() - activeSince);
  activeSince = null;
}
function syncClock() {
  pauseClock();
  if (focused && !document.hidden && !pending.value && (phase.value === 'question' || phase.value === 'answer')) activeSince = performance.now();
}
function focusWindow() { focused = true; syncClock(); }
function blurWindow() { focused = false; pauseClock(); }
function clearWait() { clearInterval(tick); tick = undefined; due.value = null; }

async function load() {
  if (busy.value) return;
  clearWait(); conflict.value = false; busy.value = true; error.value = ''; phase.value = 'load'; card.value = null;
  try {
    const page = await vocabulary<StudyPage>({ operation: 'next_study', session_id: session.value });
    card.value = page.card; phase.value = page.card ? 'question' : 'empty';
    elapsed = 0; syncClock(); now.value = Date.now(); due.value = page.next_due_at;
    if (!page.card && due.value !== null && secondsLeft.value > 0) tick = setInterval(() => {
      now.value = Date.now(); if (!secondsLeft.value) clearInterval(tick);
    }, 1000);
  } catch (cause) { error.value = `未能读取下一张卡：${errorMessage(cause)}`; }
  finally { busy.value = false; }
  await nextTick(); (question.value ?? primary.value)?.focus();
}
async function start() {
  if (busy.value) return;
  busy.value = true; error.value = '';
  try { session.value = await vocabulary<string>({ operation: 'start_study', library_id: scope.value, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone }); }
  catch (cause) { error.value = errorMessage(cause); return; }
  finally { busy.value = false; }
  await load();
}
function reveal() {
  if (phase.value !== 'question' || busy.value) return;
  phase.value = 'answer'; void nextTick(() => question.value?.focus());
}
async function rate(rating: number) {
  if (busy.value || conflict.value || phase.value !== 'answer' || !card.value || (pending.value && pending.value.rating !== rating)) return;
  pauseClock(); busy.value = true; error.value = '';
  try {
    pending.value ??= { operation: 'rate_study', event_id: crypto.randomUUID(), session_id: session.value, card_id: card.value.card_id, token: card.value.token, revision: card.value.revision, rating, elapsed_ms: Math.round(elapsed) };
    await vocabulary(pending.value);
  } catch (cause) {
    conflict.value = typeof cause === 'object' && cause !== null && 'code' in cause && cause.code === 'STUDY_CONFLICT';
    if (conflict.value) pending.value = undefined;
    error.value = conflict.value ? `这张卡已发生变化：${errorMessage(cause)}` : `评分尚未确认：${errorMessage(cause)}`;
    return;
  }
  finally { busy.value = false; }
  pending.value = undefined; count.value++; emit('changed'); await load();
}
async function leave() {
  if (busy.value) return;
  if (!session.value) { emit('back'); return; }
  busy.value = true; error.value = '';
  try {
    await vocabulary({ operation: 'end_study', session_id: session.value });
    if (pending.value) emit('changed');
    emit('back');
  } catch (cause) { error.value = `未能结束学习：${errorMessage(cause)}`; }
  finally { busy.value = false; }
}
function shortcut(event: KeyboardEvent) {
  if (event.isComposing || event.repeat || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || busy.value || (event.target instanceof Element && event.target.closest('input,select,textarea,[contenteditable="true"]'))) return;
  if (phase.value === 'answer' && !pending.value && /^[1-4]$/.test(event.key)) { event.preventDefault(); void rate(Number(event.key)); }
  if (phase.value === 'question' && (event.key === ' ' || event.key === 'Enter') && !(event.target instanceof Element && event.target.closest('button'))) { event.preventDefault(); reveal(); }
}
onMounted(() => {
  primary.value?.focus(); window.addEventListener('focus', focusWindow); window.addEventListener('blur', blurWindow);
  document.addEventListener('visibilitychange', syncClock);
});
onBeforeUnmount(() => {
  clearWait(); window.removeEventListener('focus', focusWindow); window.removeEventListener('blur', blurWindow);
  document.removeEventListener('visibilitychange', syncClock);
});
</script>

<template>
  <main class="study" @keydown="shortcut">
    <header><div><h1>学习与复习</h1><p v-if="session">{{ scopeName }} · 本次已评分 {{ count }} 次</p></div><button class="secondary-button" :disabled="busy" @click="leave">{{ session ? '结束并返回词库' : '返回词库' }}</button></header>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <section v-if="phase === 'setup'" class="study-sheet">
      <h2>从哪个词库开始？</h2><p>先复习到期词条，再学习新词。评分后会保存进度。</p>
      <label class="scope">学习范围<select ref="primary" v-model="scope" :disabled="busy"><option :value="null">全部启用词库</option><option v-for="lib in libraries" :key="lib.id" :value="lib.id">{{ lib.name }}</option></select></label>
      <button :disabled="busy" @click="start">开始学习</button>
    </section>
    <section v-else-if="card" class="study-sheet" aria-label="识记卡">
      <div ref="question" tabindex="-1" class="headword"><span lang="ja">{{ card.kana }}</span><h2 lang="ja">{{ card.kanji }}</h2></div>
      <template v-if="phase === 'question'"><p>想一想这个词的意思。</p><button @click="reveal">显示答案</button></template>
      <template v-else>
        <dl><dt>释义</dt><dd>{{ card.meaning }}</dd><template v-if="card.pitch"><dt>音调</dt><dd>{{ card.pitch }}</dd></template>
          <template v-if="card.examples_jp"><dt>日文例句</dt><dd lang="ja">{{ card.examples_jp }}</dd></template>
          <template v-if="card.examples_cn"><dt>例句中文翻译</dt><dd>{{ card.examples_cn }}</dd></template>
          <template v-if="card.note"><dt>备注</dt><dd>{{ card.note }}</dd></template></dl>
        <p>记得有多牢？选择评分，下方时间是预计下次复习时间。</p>
        <div class="ratings" role="group" aria-label="评分，可按数字 1 至 4"><button v-for="p in card.previews" :key="p.rating" :disabled="busy || !!pending || conflict" class="secondary-button" @click="rate(p.rating)"><strong>{{ p.rating }}　{{ labels[p.rating - 1] }}</strong><small>{{ dates.format(p.due_at_ms) }}</small></button></div>
        <button v-if="conflict && !busy" @click="load">重新取卡</button>
        <button v-if="pending && !busy" @click="rate(pending.rating)">重试原评分：{{ labels[pending.rating - 1] }}</button>
      </template>
    </section>
    <section v-else-if="phase === 'empty'" class="study-sheet"><h2>现在没有待学词条</h2><p v-if="due !== null">最近到期：{{ dates.format(due) }}。{{ secondsLeft ? `还需等待 ${Math.ceil(secondsLeft / 60)} 分钟。` : '可以重新取卡了。' }}</p><p v-else>当前范围没有到期词条或可引入的新词。可以结束学习，或返回词库添加词条。</p><button ref="primary" :disabled="busy" @click="load">重新取卡</button></section>
    <section v-else class="study-sheet"><p v-if="busy" role="status">正在读取下一张卡…</p><button v-else ref="primary" @click="load">重试取卡</button></section>
  </main>
</template>

<style scoped>
.study { width: min(100%, 60rem); margin: auto; padding: clamp(16px, 4vw, 48px); }
.study header { flex-wrap: wrap; gap: 10px; }
.study header p { margin: 0; }
.study-sheet { background: #fff; border: 1px solid #dfe5da; border-radius: 9px; padding: clamp(16px, 4vw, 38px); overflow-wrap: anywhere; }
.study-sheet p, .scope { line-height: 1.65; }
.scope { display: grid; gap: 5px; max-width: 26rem; margin: 16px 0; }
.scope select { padding: 9px; }
.headword { padding-bottom: 16px; border-bottom: 1px solid #dfe5da; }
.headword span { color: #476c58; }
.headword h2 { font-size: clamp(2.5rem, 7vw, 4.5rem); line-height: 1.3; }
.study dl { line-height: 1.65; }
.study dt { font-weight: 650; color: #31594e; }
.study dd { margin: .2em 0 1em; white-space: pre-wrap; }
.ratings { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(100%, 136px),1fr)); gap: 8px; margin: 12px 0; }
.ratings button { padding: 12px 8px; }
.ratings small { display: block; margin-top: 5px; }
</style>

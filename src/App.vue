<script setup lang="ts">
import { ref } from 'vue';
import LibraryView from './views/LibraryView.vue';
import DiagnosticsView from './views/DiagnosticsView.vue';
import DataView from './views/DataView.vue';

import StudyView from './views/StudyView.vue';
import type { Library } from './vocabulary';

const study = ref<{ libraries: Library[]; initial: string | null }>();
const diagnostics = ref(false);
const data = ref(false);
const exportSelection = ref<string[]>([]);
const dataSection = ref<'import' | 'export' | 'backup'>('import');
const dataEntry = ref(0);
const vocabularyRevision = ref(0);
function openData(selected: string[] = [], section: 'import' | 'export' | 'backup' = 'import') {
  exportSelection.value = selected;
  dataSection.value = section;
  dataEntry.value++;
  data.value = true;
}
</script>

<template>
  <Transition name="page"><StudyView v-if="study" v-bind="study" @back="study = undefined" @changed="vocabularyRevision++" /></Transition>
  <Transition name="page"><KeepAlive><DataView v-if="data" :selected="exportSelection" :entry-section="dataSection" :entry="dataEntry" @back="data = false" @changed="vocabularyRevision++" /></KeepAlive></Transition>
  <Transition name="page"><KeepAlive><LibraryView v-if="!data && !diagnostics && !study" :data-revision="vocabularyRevision" @diagnostics="diagnostics = true" @data="openData" @study="study = $event" /></KeepAlive></Transition>
  <Transition name="page"><div v-if="!data && diagnostics" class="diagnostics-page">
    <button class="return-library" @click="diagnostics = false">返回真实词库</button>
    <DiagnosticsView />
  </div></Transition>
</template>

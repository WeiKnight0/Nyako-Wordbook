import { invoke } from '@tauri-apps/api/core';

/** @description 正式词库。 @param 不适用。 @throws 不适用。 */
export interface Library { id: string; name: string; description: string; archived: boolean; revision: number; word_count: number }
/** @description 原子保存的词条内容。 @param 不适用。 @throws 不适用。 */
export interface WordInput {
  id: string; kanji: string; kana: string; jlpt: string | null; note: string;
  meaning: string; pitch: string; examples_jp: string; examples_cn: string; pos: string[]; library_ids: string[];
}
/** @description 词条内容与版本。 @param 不适用。 @throws 不适用。 */
export interface WordDetail {
  content: WordInput; revision: number; created_at: number; updated_at: number;
  card_state: string | null; due_at: number | null; suspended: boolean; buried_until: number | null;
}
/** @description 正式列表投影。 @param 不适用。 @throws 不适用。 */
export interface WordRow {
  id: string; kanji: string; kana: string; meaning: string;
  revision: number; updated_at: number; jlpt: string | null; pos: string[];
  card_state: string | null; due_at: number | null; suspended: boolean; buried_until: number | null;
}
/** @description 正式检索条件。 @param 不适用。 @throws 不适用。 */
export interface WordQuery {
  text: string; library_id: string | null; unclassified: boolean;
  jlpt: string | null; pos: string | null; state: string | null; due: boolean | null;
  sort: string; descending: boolean;
}
/** @description 游标查询结果。 @param 不适用。 @throws 不适用。 */
export interface WordPage { words: WordRow[]; next_cursor: string | null; total: number; query_id: string }
/** @description 显式操作范围。 @param 不适用。 @throws 不适用。 */
export interface SelectedWord { id: string; revision: number }
/** @description 永久删除影响。 @param 不适用。 @throws 不适用。 */
export interface DeleteImpact { memberships: number; cards: number; events: number }

/** @description 取卡时的词条及后端评分预估。 @param 不适用。 @throws 不适用。 */
export interface StudyCard {
  card_id: string; revision: number; token: string; kanji: string; kana: string; meaning: string;
  examples_jp: string; examples_cn: string; pitch: string; note: string;
  previews: { rating: number; due_at_ms: number }[];
}
/** @description 当前会话可用卡及最近到期时间。 @param 不适用。 @throws 不适用。 */
export interface StudyPage { card: StudyCard | null; next_due_at: number | null }
/** @description 同一评分意图的重试必须保留全部字段。 @param 不适用。 @throws 不适用。 */
export interface StudyRating {
  operation: 'rate_study'; session_id: string; card_id: string; revision: number;
  token: string; event_id: string; rating: number; elapsed_ms: number;
}
type Request =
  | { operation: 'start_study'; timezone: string; library_id: string | null }
  | { operation: 'next_study' | 'end_study'; session_id: string }
  | StudyRating
  | { operation: 'libraries' }
  | { operation: 'save_library'; library: Library; expected: number | null }
  | { operation: 'delete_library'; id: string; revision: number }
  | { operation: 'get_word'; id: string }
  | { operation: 'save_word'; content: WordInput; expected: number | null }
  | { operation: 'list_words'; query: WordQuery; cursor: string | null; limit: number }
  | { operation: 'delete_impact'; selected: SelectedWord[] }
  | { operation: 'batch'; selected: SelectedWord[]; action: string; target: string | null };

/** @description 调用正式库类型化命令。 @param request 业务操作。 @throws 后端拒绝时 Promise 失败。 */
export function vocabulary<T>(request: Request): Promise<T> { return invoke<T>('vocabulary', { request }); }

/** @description 首批稳定词性编码及显示名。 @param 不适用。 @throws 不适用。 */
export const partsOfSpeech = [
  ['noun', '名词'], ['godan_verb', '五段动词'], ['ichidan_verb', '一段动词'],
  ['irregular_verb', 'サ变/カ变动词'], ['i_adjective', 'い形容词'],
  ['na_adjective', 'な形容词'], ['adverb', '副词'], ['particle', '助词'],
  ['expression', '表达'], ['other', '其他'], ['intransitive', '自动词'], ['transitive', '他动词'],
] as const;

export const verbForms = partsOfSpeech.filter(([code]) => ['godan_verb', 'ichidan_verb', 'irregular_verb'].includes(code));
export const otherPartsOfSpeech = partsOfSpeech.filter(([code]) => ![...verbForms.map(([form]) => form), 'intransitive', 'transitive'].includes(code));
export function posLabels(pos: string[]): string { return partsOfSpeech.filter(([code]) => pos.includes(code)).map(([, label]) => label).join(' / '); }

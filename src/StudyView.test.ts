import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { createApp, nextTick, type App } from 'vue';
import StudyView from './views/StudyView.vue';
import type { StudyPage, StudyRating } from './vocabulary';

const ipc = vi.hoisted(() => vi.fn());
vi.mock('./vocabulary', () => ({ vocabulary: ipc }));
const page: StudyPage = { card: { card_id: 'cat', revision: 1, token: 't', kanji: '猫', kana: 'ねこ', meaning: '猫科动物', examples_jp: '猫がいる。', examples_cn: '有一只猫。', pitch: '1', note: '笔记', previews: [1,2,3,4].map(rating => ({ rating, due_at_ms: Date.now() + 60000 * rating })) }, next_due_at: null };
const empty: StudyPage = { card: null, next_due_at: null };
let host: HTMLElement, app: App;
let confirmed = vi.fn(), back = vi.fn();
const settle = async () => { for (let i = 0; i < 15; ++i) await Promise.resolve(); await nextTick(); };
function button(text: string) { return [...host.querySelectorAll('button')].find(b => b.textContent?.trim() === text)!; }
function key(value: string, options: KeyboardEventInit = {}) { host.querySelector('main')!.dispatchEvent(new KeyboardEvent('keydown', { key: value, bubbles: true, cancelable: true, ...options })); }
function scores(): StudyRating[] { return ipc.mock.calls.map(([r]) => r).filter(r => r.operation === 'rate_study'); }
async function begin() { button('开始学习').click(); await settle(); }
beforeEach(() => {
  vi.useFakeTimers(); vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  ipc.mockReset().mockImplementation(req => req.operation === 'start_study' ? 'session' : req.operation === 'next_study' ? page : null);
  host = document.createElement('div'); document.body.append(host); confirmed = vi.fn(); back = vi.fn();
  app = createApp(StudyView, { initial: 'lib', libraries: [{ id: 'lib', name: '旅行' }], onChanged: confirmed, onBack: back }); app.mount(host);
});
afterEach(() => { app.unmount(); host.remove(); vi.restoreAllMocks(); vi.useRealTimers(); });

test('starts the explicit library, reveals answer only on request and guards hotkeys', async () => {
  await begin(); expect(ipc).toHaveBeenCalledWith({ operation: 'start_study', library_id: 'lib', timezone: Intl.DateTimeFormat().resolvedOptions().timeZone });
  expect(host.textContent).toContain('猫'); expect(host.textContent).not.toContain('猫科动物'); key('3'); key('Enter', { isComposing: true }); await settle(); expect(host.querySelector('dl')).toBeNull();
  key(' '); await settle(); expect(host.textContent).toContain('猫科动物'); expect(host.textContent).toContain('猫がいる。'); expect(host.querySelectorAll('.ratings button')).toHaveLength(4);
  key('2', { repeat: true }); key('4', { ctrlKey: true }); key('1', { isComposing: true }); expect(scores()).toHaveLength(0);
  button('结束并返回词库').click(); await settle(); expect(back).toHaveBeenCalledOnce(); expect(scores()).toHaveLength(0);
});

test('unknown commit keeps the intent and answer; retry does not count background time', async () => {
  await begin(); await vi.advanceTimersByTimeAsync(2000); window.dispatchEvent(new Event('blur')); await vi.advanceTimersByTimeAsync(5000); window.dispatchEvent(new Event('focus'));
  button('显示答案').click(); await settle(); await vi.advanceTimersByTimeAsync(1000);
  ipc.mockRejectedValueOnce(new Error('connection lost')); key('3'); key('3'); await settle(); expect(scores()).toHaveLength(1); expect(scores()[0].elapsed_ms).toBe(3000);
  expect(host.textContent).toContain('评分尚未确认'); expect(host.textContent).toContain('猫科动物'); expect(confirmed).not.toHaveBeenCalled();
  key('2'); await settle(); expect(scores()).toHaveLength(1); ipc.mockResolvedValueOnce(null).mockResolvedValueOnce(empty);
  button('重试原评分：记得').click(); await settle(); expect(scores()[1]).toEqual(scores()[0]); expect(confirmed).toHaveBeenCalledOnce(); expect(host.textContent).toContain('现在没有待学词条');
});

test('after commit only fetch is retried, time is capped, and a future card stays hidden', async () => {
  await begin(); await vi.advanceTimersByTimeAsync(130_000); key('Enter'); await settle(); ipc.mockResolvedValueOnce(null).mockRejectedValueOnce(new Error('busy')); key('4'); await settle();
  expect(scores()[0].elapsed_ms).toBe(120000); expect(confirmed).toHaveBeenCalledOnce(); expect(host.textContent).toContain('未能读取下一张卡'); expect(host.textContent).not.toContain('猫科动物');
  ipc.mockResolvedValueOnce({ ...empty, next_due_at: Date.now() + 1000 }); button('重试取卡').click(); await settle(); expect(host.textContent).toContain('最近到期');
  await vi.advanceTimersByTimeAsync(1000); await settle(); expect(host.textContent).toContain('可以重新取卡'); button('重新取卡').click(); await settle(); expect(button('显示答案')).toBeTruthy(); expect(scores()).toHaveLength(1);
});

test('switching scope to all and ending an empty session do not submit ratings', async () => {
  const select = host.querySelector('select')!; select.selectedIndex = 0; select.dispatchEvent(new Event('change')); await settle();
  ipc.mockResolvedValueOnce('s').mockResolvedValueOnce(empty); await begin(); expect(ipc.mock.calls[0][0].library_id).toBeNull();
  button('结束并返回词库').click(); await settle(); expect(ipc).toHaveBeenLastCalledWith({ operation: 'end_study', session_id: 's' }); expect(back).toHaveBeenCalledOnce();
});


test('confirmed stale lease requires a fresh card rather than replaying the stale intent', async () => {
  await begin(); key('Enter'); await settle(); ipc.mockRejectedValueOnce({ code: 'STUDY_CONFLICT', message: '请重新取卡' }); key('2'); await settle();
  expect(host.textContent).toContain('已发生变化'); key('3'); expect(scores()).toHaveLength(1);
  ipc.mockResolvedValueOnce(empty); button('重新取卡').click(); await settle(); expect(host.textContent).toContain('现在没有待学词条'); expect(confirmed).not.toHaveBeenCalled();
});

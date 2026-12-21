'use strict';
/* ═══════════════════════════════════════════════════════════════════
   墨水屏阅读器点对点适配 · Studio —— 前端逻辑（原生 JS，无构建）
   与 Python 后端的通信全部通过 window.pywebview.api（轮询事件队列）
   ═══════════════════════════════════════════════════════════════════ */

/* ---------- 基础工具 ---------- */
const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => (
  { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]
));
const pad2 = (n) => String(n).padStart(2, '0');
const hms = () => { const d = new Date(); return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`; };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function basename(p) {
  const s = String(p || '');
  const i = Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/'));
  return i >= 0 ? s.slice(i + 1) : s;
}
function dirname(p) {
  const s = String(p || '');
  const i = Math.max(s.lastIndexOf('\\'), s.lastIndexOf('/'));
  return i > 0 ? s.slice(0, i) : '';
}

const ICON = {
  x: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
  check: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M8 12.2l2.8 2.8L16.2 9"/></svg>',
  alert: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 8.5v5M12 16.6v.2"/><path d="M10.3 4.2L2.8 17.4A2 2 0 0 0 4.5 20.4h15a2 2 0 0 0 1.7-3L13.7 4.2a2 2 0 0 0-3.4 0z"/></svg>',
  info: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 7.6v.2"/></svg>',
  book: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="3.5" width="15" height="17" rx="2.4"/><path d="M8 8h7M8 12h7M8 16h4"/></svg>',
};

/* ---------- 全局状态 ---------- */
const S = {
  api: null,
  boot: null,
  cfg: {},
  catalog: {},
  presets: [],
  env: {},
  files: [],
  infos: new Map(),
  pending: new Set(),
  rowEls: new Map(),
  busy: false,
  phase: '',
  progress: { i: 0, n: 0, label: '' },
  sub: { a: 0, b: 0 },
  lastApply: true,
  lastDone: null,
  lastScanSummary: null,
  lastOpenDir: '',
  logCollapsed: false,
  theme: 'light',
  mock: false,
};

/* ---------- 配置 ---------- */
const CFG_DEFAULTS = {
  mode: 'auto', brand: '掌阅 iReader', model: 'Ocean 3 Plus',
  width: 1440, height: 1920, filter: 'spline', quality: 2,
  out_mode: 'same', out_dir: '', scan_subdirs: true, overwrite: false,
  rotate_spread: false, rotate_dir: 1,
  module: 'comic', nv_w: 1440, nv_h: 1920, nv_col: 1300, nv_rot_on: true, nv_rot: 2,
};

function normalizeCfg(c) {
  const out = Object.assign({}, CFG_DEFAULTS, c || {});
  ['width', 'height', 'quality', 'rotate_dir', 'nv_w', 'nv_h', 'nv_col', 'nv_rot'].forEach((k) => {
    const n = Number(out[k]);
    out[k] = Number.isFinite(n) ? n : CFG_DEFAULTS[k];
  });
  ['scan_subdirs', 'overwrite', 'rotate_spread', 'nv_rot_on'].forEach((k) => { out[k] = !!out[k]; });
  if (!['comic', 'novel'].includes(out.module)) out.module = 'comic';
  if (!['same', 'custom', 'inplace'].includes(out.out_mode)) out.out_mode = 'same';
  if (!['auto', 'manual'].includes(out.mode)) out.mode = 'auto';
  if (!['1', '2', 1, 2].includes(out.rotate_dir)) out.rotate_dir = 1;
  out.rotate_dir = Number(out.rotate_dir) === 2 ? 2 : 1;
  out.nv_rot = Number(out.nv_rot) === 1 ? 1 : 2;
  if (!(out.quality >= 1 && out.quality <= 8)) out.quality = 2;
  return out;
}

let saveTimer = null;
function queueSave() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => { saveSettingsNow(); }, 450);
}
async function saveSettingsNow() {
  clearTimeout(saveTimer); saveTimer = null;
  if (!S.api) return null;
  try {
    const r = await S.api.save_settings(S.cfg);
    if (r && r.env) applyEnv(r.env);
    return r;
  } catch (e) { return null; }
}

/* ---------- 目标计算 ---------- */
function device() {
  const list = S.catalog[S.cfg.brand] || [];
  return list.find((d) => d && d[0] === S.cfg.model) || null;
}
function suffixNow() {
  const novel = S.cfg.module === 'novel';
  const h = novel
    ? Number(S.cfg.nv_h)
    : (S.cfg.mode === 'auto' && device() ? Number(device()[2]) : Number(S.cfg.height));
  return '_' + h + (novel ? '屏' : '高');
}

/* ═══════════════════════════════════════════════════════════════════
   初始化
   ═══════════════════════════════════════════════════════════════════ */
async function resolveApi() {
  const params = new URLSearchParams(location.search);
  if (params.get('mock') === '1' && window.__createMockApi) {
    S.mock = true;
    return window.__createMockApi(params);
  }
  if (window.pywebview && window.pywebview.api) return window.pywebview.api;
  await new Promise((resolve) => {
    let done = false;
    const fin = () => { if (!done) { done = true; resolve(); } };
    window.addEventListener('pywebviewready', fin, { once: true });
    setTimeout(fin, 2200);
  });
  if (window.pywebview && window.pywebview.api) return window.pywebview.api;
  if (window.__createMockApi) {
    S.mock = true;
    return window.__createMockApi(params);
  }
  throw new Error('没有找到 pywebview 后端');
}

function initTheme() {
  const params = new URLSearchParams(location.search);
  let th = params.get('theme');
  if (th !== 'light' && th !== 'dark') {
    try { th = localStorage.getItem('mrz-studio-theme'); } catch (e) { th = null; }
  }
  if (th !== 'light' && th !== 'dark') th = 'light';
  applyTheme(th, false);
}
function applyTheme(th, persist = true) {
  S.theme = th;
  document.documentElement.dataset.theme = th;
  if (persist) { try { localStorage.setItem('mrz-studio-theme', th); } catch (e) { /* ignore */ } }
  try {
    if (S.api && typeof S.api.set_theme === 'function') {
      Promise.resolve(S.api.set_theme(th)).catch(() => {});
    }
  } catch (e) { /* ignore */ }
}

/* 原生 range 没有「已填充轨道」，用 CSS 变量 --fill 计算百分比 */
function syncRangeFill(el) {
  if (!el) return;
  const min = Number(el.min || 0);
  const max = Number(el.max || 100);
  const v = Number(el.value);
  const pct = max > min ? Math.max(0, Math.min(100, (v - min) / (max - min) * 100)) : 0;
  el.style.setProperty('--fill', pct.toFixed(1) + '%');
}

async function init() {
  initTheme();
  bindStaticEvents();
  try {
    S.api = await resolveApi();
    applyTheme(S.theme, false);   // 让宿主标题栏 / 窗口底色跟随当前主题
    const boot = await S.api.bootstrap();
    S.boot = boot;
    S.catalog = boot.catalog || {};
    S.presets = boot.presets || [];
    S.cfg = normalizeCfg(boot.cfg);
    S.env = boot.env || {};
    $('#verChip').textContent = (boot.ui || 'Studio') + ' · v' + (boot.version || '');
    populateStaticOptions();
    syncControlsFromCfg();
    applyEnv(S.env);
    if (boot.mock && boot.mock.files) {
      S.infos = new Map(Object.entries(boot.mock.infos || {}));
      setFiles(boot.mock.files);
      S.pending.clear();
      S.lastScanSummary = scanSummaryText();
    } else {
      setFiles([]);
    }
    setBusy(false, '');
    if (Array.isArray(boot.logs)) (boot.logs || []).forEach((l) => pushLog(l.msg, l.level || 'info', true));
    updateAll();
    if (Array.isArray(boot.startup_paths) && boot.startup_paths.length) {
      addPaths(boot.startup_paths);
    }
    setInterval(pollOnce, 110);
  } catch (e) {
    console.error(e);
    pushLog('界面初始化失败：' + (e && e.message || e), 'err');
    toast('界面初始化失败：' + (e && e.message || e), 'err', 5000);
  }
}

let polling = false;
async function pollOnce() {
  if (polling || !S.api) return;
  polling = true;
  try {
    const r = await S.api.poll();
    if (r && Array.isArray(r.events)) handleEvents(r.events);
    if (r) setBusy(!!r.busy, r.phase || '');
  } catch (e) { /* 窗口关闭等瞬态错误直接忽略 */ }
  polling = false;
}

/* ═══════════════════════════════════════════════════════════════════
   设置 UI 同步
   ═══════════════════════════════════════════════════════════════════ */
function populateStaticOptions() {
  const brandSel = $('#brandSel');
  const brands = Object.keys(S.catalog);
  brandSel.innerHTML = brands.map((b) => `<option value="${esc(b)}">${esc(b)}</option>`).join('');

  const filterSel = $('#filterSel');
  const labels = {
    spline: 'Spline（推荐 · 锐利自然）',
    lanczos: 'Lanczos（经典锐利）',
    bicubic: 'Bicubic（平滑）',
    bilinear: 'Bilinear（柔和）',
  };
  (S.boot.filters || Object.keys(labels)).forEach((f) => {
    const o = document.createElement('option');
    o.value = f; o.textContent = labels[f] || f;
    filterSel.appendChild(o);
  });

  const presetSel = $('#presetSel');
  presetSel.innerHTML = '<option value="-1">选择预设…</option>' +
    S.presets.map((p, i) => `<option value="${i}">${esc(p[0])}</option>`).join('');
}

function syncControlsFromCfg() {
  const cfg = S.cfg;
  const brands = Object.keys(S.catalog);
  if (!brands.includes(cfg.brand) && brands.length) cfg.brand = brands[0];
  $('#brandSel').value = cfg.brand;
  fillBrandModels(cfg.brand, cfg.model);
  $('#wInput').value = cfg.width;
  $('#hInput').value = cfg.height;
  $('#presetSel').value = '-1';
  $('#filterSel').value = cfg.filter;
  $('#qualityRange').value = cfg.quality;
  syncRangeFill($('#qualityRange'));
  $('#qualityVal').textContent = '档位 ' + cfg.quality;

  $('#nvW').value = cfg.nv_w;
  $('#nvH').value = cfg.nv_h;
  $('#nvCol').value = cfg.nv_col;

  updateModuleUI();
  updateComicTargetUI();
  updateNovelTargetUI();
  updateOutputUI();
}

function fillBrandModels(brand, wantModel) {
  const models = (S.catalog[brand] || []).map((d) => d[0]);
  const sel = $('#modelSel');
  sel.innerHTML = models.map((m) => `<option value="${esc(m)}">${esc(m)}</option>`).join('');
  const pick = wantModel && models.includes(wantModel) ? wantModel : (models[0] || '');
  sel.value = pick;
  sel.title = pick;
  S.cfg.model = pick;
}

function setSeg(el, val) {
  if (!el) return;
  $$('button', el).forEach((b) => {
    const key = b.dataset.dir !== undefined ? b.dataset.dir : (b.dataset.mode !== undefined ? b.dataset.mode : '');
    b.classList.toggle('on', key === String(val));
  });
}

function updateModuleUI() {
  const novel = S.cfg.module === 'novel';
  document.body.classList.toggle('mode-novel', novel);
  document.body.classList.toggle('mode-comic', !novel);

  const ms = $('#modeSwitch');
  ms.classList.toggle('novel', novel);
  $$('.mode-btn', ms).forEach((b) => {
    const on = b.dataset.mode === S.cfg.module;
    b.classList.toggle('on', on);
    b.setAttribute('aria-selected', on ? 'true' : 'false');
  });

  $('#cardTargetComic').classList.toggle('hidden', novel);
  $('#cardTargetNovel').classList.toggle('hidden', !novel);
  $('#cardRender').classList.toggle('hidden', novel);
  $('#cardRotate').classList.toggle('hidden', false);

  if (novel) {
    $('#rotTitle').textContent = '跨页旋转';
    $('#cardRotate').title = '宽高比 > 1.35 的整页横插图才转 90° 贴满屏幕，4:3 插画不转';
    $('#rotOn').checked = !!S.cfg.nv_rot_on;
    setSeg($('#rotDirSeg'), S.cfg.nv_rot);
    $('#rotDirSeg').classList.toggle('disabled', !S.cfg.nv_rot_on);
  } else {
    $('#rotTitle').textContent = '横跨页旋转';
    $('#cardRotate').title = '宽高比 > 1.15 的横图先转 90° 再缩放，跨页真正占满屏幕';
    $('#rotOn').checked = !!S.cfg.rotate_spread;
    setSeg($('#rotDirSeg'), S.cfg.rotate_dir);
    $('#rotDirSeg').classList.toggle('disabled', !S.cfg.rotate_spread);
  }

  renderTableHead();
  updateOutPreview();
}

function updateComicTargetUI() {
  const auto = S.cfg.mode === 'auto';
  $('#comicAutoBox').classList.toggle('hidden', !auto);
  $('#comicManualBox').classList.toggle('hidden', auto);
  setSeg($('#comicModeSeg'), S.cfg.mode);

  let w, h;
  if (auto) {
    const d = device();
    if (d) {
      w = Number(d[1]); h = Number(d[2]);
      $('#devW').textContent = w;
      $('#devH').textContent = h;
      const parts = [];
      if (Number(d[3])) parts.push(`${Number(d[3])} 英寸`);
      if (Number(d[4])) parts.push(`${d[4]} ppi`);
      $('#devMeta').textContent = parts.join(' · ') || '分辨率';
      const note = String(d[6] || '').trim();
      const redundant = /^\s*\d+(\.\d+)?\s*英寸\s*([,，]?\s*\d+\s*ppi)?\s*$/.test(note);
      $('#devNote').textContent = (note && !redundant) ? note : '';
      $('#devUncertain').classList.toggle('hidden', !!d[5]);
    } else {
      $('#devW').textContent = '—'; $('#devH').textContent = '—';
      $('#devMeta').textContent = '未选择型号';
      $('#devNote').textContent = '';
      $('#devUncertain').classList.add('hidden');
      w = Number(S.cfg.width); h = Number(S.cfg.height);
    }
  } else {
    w = Number(S.cfg.width); h = Number(S.cfg.height);
  }
  $('#comicSummary').textContent = `等比撑满 ${w}×${h}，不裁切` + (S.cfg.rotate_spread ? '，横跨页旋转' : '');
  $('#comicSuffix').textContent = `_${h}高`;
}

function updateNovelTargetUI() {
  const wv = Number(S.cfg.nv_w), hv = Number(S.cfg.nv_h), col = Number(S.cfg.nv_col);
  const safeW = Math.max(1, wv);
  $('#nvColChip').textContent = `${col} px`;
  const range = $('#nvColRange');
  range.max = String(Math.max(200, wv));
  range.value = String(Math.min(Math.max(col, Math.min(200, wv)), Math.max(200, wv)));
  syncRangeFill(range);
  const ratio = Math.max(0, Math.min(1, col / safeW));
  $('#colBand').style.width = `${(ratio * 100).toFixed(2)}%`;
  $('#colBandText').textContent = `版心 ${col} px`;
  const margin = Math.max(0, Math.round((wv - col) / 2));
  $('#nvRatioText').textContent = `版心占屏宽 ${(col / safeW * 100).toFixed(1)}%，左右各留 ${margin} px`;
  const bad = col > wv;
  $('#nvWarn').classList.toggle('hidden', !bad);
  $('#novelSummary').textContent = `屏幕 ${wv}×${hv} · 版心 ${col}` +
    (S.cfg.nv_rot_on ? ` · 跨页${S.cfg.nv_rot === 1 ? '顺时针' : '逆时针'} 90°` : ' · 跨页不旋转');
  $('#novelSuffix').textContent = `_${hv}屏`;
}

function updateOutputUI() {
  const mode = S.cfg.out_mode;
  $$('input[name=out_mode]').forEach((r) => { r.checked = r.value === mode; });
  $('#customOutRow').classList.toggle('hidden', mode !== 'custom');
  $('#outDir').value = S.cfg.out_dir || '';
  $('#optOverwrite').checked = !!S.cfg.overwrite;
  $('#optSubdirs').checked = !!S.cfg.scan_subdirs;
  $('#rowOverwrite').classList.toggle('disabled', mode === 'inplace');
  $('#inplaceWarn').classList.toggle('hidden', mode !== 'inplace');
  updateOutPreview();
}

function updateOutPreview() {
  const el = $('#outPreview');
  if (!el) return;
  const novel = S.cfg.module === 'novel';
  const sample = novel ? '某轻小说 卷01.epub' : '某漫画 卷01.epub';
  const suffix = suffixNow();
  const outName = sample.replace(/\.epub$/, suffix + '.epub');
  let html = '';
  if (S.cfg.out_mode === 'inplace') {
    html = `<b>${esc(sample)}</b> → <b>同名覆盖原文件</b>（处理前会再次确认）`;
  } else if (S.cfg.out_mode === 'custom') {
    const d = String(S.cfg.out_dir || '').trim().replace(/[\\/]+$/, '');
    html = `<b>${esc(sample)}</b> → ${esc(d || '（未选择输出文件夹）')}\\${esc(outName)}`;
  } else {
    html = `<b>${esc(sample)}</b> → ${esc(outName)}`;
  }
  el.innerHTML = html;
}

function updateAll() {
  updateComicTargetUI();
  updateNovelTargetUI();
  updateOutPreview();
  updateEmpty();
  updateStats();
  idleStatus();
}

/* ---------- 环境 ---------- */
function applyEnv(env) {
  S.env = env || {};
  const e = S.env;
  const dots = [['ffmpeg', e.ffmpeg], ['Calibre', e.calibre], ['PDF', e.pdf]];
  $('#envDots').innerHTML = dots.map(([name, ok]) =>
    `<i class="ed ${ok ? 'ed-ok' : 'ed-warn'}" title="${name}${ok ? ' 已就绪' : ' 未找到'}"></i>`).join('');
  const parts = ['ffmpeg', 'Calibre', 'PDF'].map((name, i) => dots[i][1] ? name : name + ' ✗');
  $('#envText').textContent = parts.join(' · ');
  if (S.files.length) {
    for (const p of S.files) {
      if (/\.(mobi|azw3|azw|prc)$/i.test(p)) updateRow(p);
    }
    updateStats();
  }
}

/* ═══════════════════════════════════════════════════════════════════
   文件列表渲染
   ═══════════════════════════════════════════════════════════════════ */
function infoMatchesModule(info) {
  if (!info) return false;
  const hasNeed = Object.prototype.hasOwnProperty.call(info, 'need');
  return S.cfg.module === 'novel' ? hasNeed : !hasNeed;
}

function fmtOf(path) {
  const m = /\.([A-Za-z0-9]+)$/.exec(path || '');
  const ext = m ? m[1].toUpperCase() : 'FILE';
  const e = ext.toLowerCase();
  if (e === 'zip' || e === 'cbz') return { ext, label: ext, cls: 'f-zip' };
  if (e === 'pdf') return { ext, label: 'PDF', cls: 'f-pdf' };
  if (['mobi', 'azw3', 'azw', 'prc'].includes(e)) return { ext, label: ext, cls: 'f-mobi' };
  if (e === 'epub') return { ext, label: 'EPUB', cls: '' };
  return { ext, label: ext.slice(0, 4), cls: 'f-other' };
}

function statusInfo(path, info, valid, scanning) {
  if (scanning) return { cls: 'muted', spinner: true, text: '扫描中' };
  if (!valid) return { cls: 'muted', text: '未扫描' };
  const kf8 = /\.(mobi|azw3|azw|prc)$/i.test(path);
  const noCal = !(S.env && S.env.calibre);
  if (S.cfg.module === 'novel') {
    if (info.err) return { cls: 'err', dot: true, text: '读取失败' };
    if (info.need === null || info.need === undefined) {
      if (noCal && kf8) return { cls: 'warn', dot: true, text: '需 Calibre' };
      return { cls: 'info', dot: true, text: '转换后处理' };
    }
    if (Number(info.need) === 0) return { cls: 'ok', dot: true, text: '已适配' };
    return { cls: 'warn', dot: true, text: `需处理 ${info.need} 张` };
  }
  if (info.err) return { cls: 'err', dot: true, text: '读取失败' };
  if (noCal && kf8) return { cls: 'warn', dot: true, text: '需 Calibre' };
  const v = info.verdict || '';
  if (v === '点对点') return { cls: 'ok', dot: true, text: v };
  if (v === '需放大' || v === '需缩小') return { cls: 'warn', dot: true, text: v };
  if (v === '读取失败') return { cls: 'err', dot: true, text: v };
  if (v === '文字版' || v === '无图片') return { cls: 'muted', dot: true, text: v };
  return { cls: 'muted', dot: true, text: v || '—' };
}

function rowInner(path) {
  const info = S.infos.get(path);
  const valid = info && infoMatchesModule(info);
  const scanning = S.pending.has(path);
  const f = fmtOf(path);
  const size = valid && info.size_mb != null && info.size_mb !== 0
    ? `${Number(info.size_mb).toFixed(1)} MB` : '—';
  const cols = [];
  cols.push(`<span class="cell-name" title="${esc(path)}">
      <span class="ficon ${f.cls}">${esc(f.label)}</span>
      <span class="fname-text"><span class="fname-main">${esc(basename(path))}</span><span class="fname-sub">${esc(dirname(path))}</span></span>
    </span>`);
  cols.push(`<span class="tcell">${esc(f.ext)}</span>`);
  cols.push(`<span class="tcell ${valid ? '' : 'dim'}">${esc(size)}</span>`);

  if (S.cfg.module === 'novel') {
    const nd = !valid || info.need === null || info.need === undefined;
    cols.push(`<span class="tcell ${nd ? 'dim' : ''}">${nd ? '—' : esc(info.page ?? 0)}</span>`);
    cols.push(`<span class="tcell ${nd ? 'dim' : ''}">${nd ? '—' : esc(info.mixed ?? 0)}</span>`);
    cols.push(`<span class="tcell ${nd ? 'dim' : ''}" title="包里有图、但没被任何页面规则或 OPF 封面规则认领的图片数（CSS 背景、未引用残留等）">${nd ? '—' : esc(info.unrecognized ?? 0)}</span>`);
  } else if (!valid) {
    cols.push('<span class="tcell dim">—</span><span class="tcell dim">—</span>');
  } else if (info.kind === 'text') {
    cols.push('<span class="tcell">—</span>');
    cols.push('<span class="tcell dim">—</span>');
  } else {
    cols.push(`<span class="tcell">${esc(info.n_img ?? '—')}</span>`);
    if (info.h_med) {
      cols.push(`<div class="hcell"><b>${esc(info.h_med)}</b><small>${esc(info.h_min)}–${esc(info.h_max)}</small></div>`);
    } else {
      cols.push('<span class="tcell dim">—</span>');
    }
  }

  const st = statusInfo(path, info, valid, scanning);
  cols.push(`<span class="cell-status"><span class="pill ${st.cls}">${st.spinner ? '<span class="spinner"></span>' : (st.dot ? '<span class="dot"></span>' : '')}${esc(st.text)}</span></span>`);
  cols.push(`<span class="cell-action"><button class="row-x" title="从列表移除" aria-label="移除">${ICON.x}</button></span>`);
  return cols.join('');
}

function renderTableHead() {
  const head = $('#tableHead');
  const cols = S.cfg.module === 'novel'
    ? ['文件', '格式', '体积', '插图页', '混排页', '未识别', '状态', '']
    : ['文件', '格式', '体积', '图片', '高度', '状态', ''];
  head.innerHTML = cols.map((c) => {
    if (c === '未识别') {
      return '<span title="包里有图、但没被任何页面规则或 OPF 封面规则认领的图片数量">未识别</span>';
    }
    return `<span>${c}</span>`;
  }).join('');
}

function bindRowRemove(el, path) {
  const btn = el.querySelector('.row-x');
  if (btn) btn.addEventListener('click', (e) => { e.stopPropagation(); onRemoveFile(path); });
}

function buildRow(path) {
  const el = document.createElement('div');
  el.className = 'trow';
  el.dataset.path = path;
  el.innerHTML = rowInner(path);
  bindRowRemove(el, path);
  return el;
}

function updateRow(path) {
  const el = S.rowEls.get(path);
  if (!el) return;
  el.innerHTML = rowInner(path);
  bindRowRemove(el, path);
}

function renderTable() {
  renderTableHead();
  const body = $('#tableBody');
  body.innerHTML = '';
  S.rowEls = new Map();
  const frag = document.createDocumentFragment();
  for (const p of S.files) {
    const row = buildRow(p);
    S.rowEls.set(p, row);
    frag.appendChild(row);
  }
  body.appendChild(frag);
}

function updateEmpty() {
  const has = S.files.length > 0;
  $('#emptyState').classList.toggle('hidden', has);
  $('#tableWrap').classList.toggle('hidden', !has);
  $('#btnClear').classList.toggle('hidden', !has);
}

function setFiles(files) {
  const next = Array.isArray(files) ? files.slice() : [];
  const nextSet = new Set(next);
  for (const p of Array.from(S.infos.keys())) if (!nextSet.has(p)) S.infos.delete(p);
  for (const p of Array.from(S.pending)) if (!nextSet.has(p)) S.pending.delete(p);
  for (const p of next) if (!S.infos.has(p)) S.pending.add(p);
  S.files = next;
  renderTable();
  updateEmpty();
  updateStats();
  updateOutPreview();
}

function computeStats() {
  const novel = S.cfg.module === 'novel';
  const noCal = !(S.env && S.env.calibre);
  const out = {
    total: S.files.length, need: 0, needImgs: 0, ok: 0, bad: 0, text: 0,
    kf8: 0, unrec: 0, scanning: 0,
  };
  for (const p of S.files) {
    const info = S.infos.get(p);
    if (!info || !infoMatchesModule(info) || S.pending.has(p)) { out.scanning++; continue; }
    const kf8 = /\.(mobi|azw3|azw|prc)$/i.test(p);
    if (info.err) { out.bad++; continue; }
    if (novel) {
      if (info.need === null || info.need === undefined) {
        if (noCal && kf8) out.kf8++;
      } else if (Number(info.need) === 0) {
        out.ok++;
      } else {
        out.need++; out.needImgs += Number(info.need) || 0;
      }
      out.unrec += Number(info.unrecognized) || 0;
    } else {
      if (noCal && kf8) { out.kf8++; continue; }
      const v = info.verdict || '';
      if (v === '点对点') out.ok++;
      else if (v === '需放大' || v === '需缩小') out.need++;
      else if (v === '文字版') out.text++;
    }
  }
  return out;
}

function updateToolbarSub() {
  const el = $('#tbSub');
  if (!el) return;
  if (!S.files.length) {
    el.textContent = '还没有文件 · 添加或拖入 EPUB / ZIP / PDF / MOBI';
    el.title = '';
    return;
  }
  const st = computeStats();
  const novel = S.cfg.module === 'novel';
  const parts = [`${st.total} 本书`];
  if (st.scanning) parts.push(`扫描中 ${st.scanning} 本`);
  else if (st.need) parts.push(`${st.need} 本待处理`);
  else if (st.bad) parts.push(`失败 ${st.bad} 本`);
  else parts.push(novel ? '全部已适配' : '全部就绪');
  if (st.text) parts.push(`文字版 ${st.text} 本`);
  if (st.kf8) parts.push(`需 Calibre ${st.kf8} 本`);
  if (novel && st.unrec) parts.push(`未识别图 ${st.unrec} 张`);
  if (st.bad) parts.push(`失败 ${st.bad} 本`);
  el.textContent = parts.join(' · ');
  el.title = el.textContent;
}

function updateStats() {
  const el = $('#stats');
  updateToolbarSub();
  if (!S.files.length) {
    el.innerHTML = '';
    el.classList.add('hidden');
    return;
  }
  el.classList.remove('hidden');
  const st = computeStats();
  const novel = S.cfg.module === 'novel';
  const card = (icoCls, ico, num, lab) =>
    `<div class="stat"><span class="stat-ico ${icoCls}">${ico}</span>` +
    `<span class="stat-txt"><b class="stat-num">${num}</b>` +
    `<span class="stat-lab">${lab}</span></span></div>`;
  el.innerHTML = card('ico-blue', ICON.book, st.total, '本书总计')
    + card('ico-amber', ICON.alert, st.need, '本需处理')
    + card('ico-green', ICON.check, st.ok, novel ? '本已适配' : '本已点对点');
}

function scanSummaryText() {
  const st = computeStats();
  if (!S.files.length) return null;
  if (S.cfg.module === 'novel') {
    const parts = [];
    parts.push(`需处理 ${st.need} 本` + (st.need ? `（共 ${st.needImgs} 张）` : ''));
    parts.push(`已适配 ${st.ok} 本`);
    if (st.kf8) parts.push(`需 Calibre ${st.kf8} 本`);
    if (st.bad) parts.push(`失败 ${st.bad} 本`);
    const clean = st.need === 0 && st.bad === 0;
    return { text: clean ? `扫描完成：全部已适配（${st.ok} 本）` : '扫描完成：' + parts.join(' · '), dot: st.bad ? 'err' : (clean ? 'ok' : 'warn') };
  }
  const parts = [];
  if (st.need) parts.push(`需处理 ${st.need} 本`);
  if (st.ok) parts.push(`点对点 ${st.ok} 本`);
  if (st.text) parts.push(`文字版 ${st.text} 本`);
  if (st.kf8) parts.push(`需 Calibre ${st.kf8} 本`);
  if (st.bad) parts.push(`失败 ${st.bad} 本`);
  const clean = st.need === 0 && st.bad === 0;
  return { text: clean ? `扫描完成：全部点对点或无需处理（${st.ok + st.text} 本）` : '扫描完成：' + parts.join(' · '), dot: st.bad ? 'err' : (clean ? 'ok' : 'warn') };
}

/* ═══════════════════════════════════════════════════════════════════
   状态栏 / 忙碌态
   ═══════════════════════════════════════════════════════════════════ */
function applyStatus(text, dot) {
  $('#statusText').textContent = text;
  $('#statusDot').className = 'sdot' + (dot ? ' ' + dot : '');
}

function updateBusyStatus() {
  const phase = S.phase;
  const { i, n, label } = S.progress;
  if (phase === 'scan') {
    applyStatus(i ? `正在扫描 ${Math.min(i, n)} / ${n}` : '准备扫描…', 'run');
    $('#progressFill').style.width = n ? `${Math.min(100, i / n * 100)}%` : '0%';
    $('#progressSub').textContent = '';
  } else if (phase === 'run') {
    const sub = (S.sub && S.sub.b > 0) ? S.sub : null;
    const verb = S.lastApply === false ? '预演扫描' : '正在处理';
    if (i > 0) {
      const frac = n > 0 ? Math.min(1, (i - 1 + (sub ? Math.min(1, sub.a / sub.b) * 0.999 : 0)) / n) : 0;
      $('#progressFill').style.width = `${(frac * 100).toFixed(1)}%`;
      applyStatus(`${verb} ${Math.min(i, n)} / ${n}`, 'run');
      const subTxt = sub ? ` · 图片 ${sub.a}/${sub.b}` : '';
      $('#progressSub').textContent = `${label || ''}${subTxt}`;
    } else {
      applyStatus('准备处理…', 'run');
      $('#progressFill').style.width = '0%';
      $('#progressSub').textContent = '';
    }
  } else {
    applyStatus('正在准备…', 'run');
  }
}

function idleStatus() {
  if (S.busy) { updateBusyStatus(); return; }
  if (S.lastDone) { applyStatus(S.lastDone.text, S.lastDone.dot); return; }
  if (S.lastScanSummary) { applyStatus(S.lastScanSummary.text, S.lastScanSummary.dot); return; }
  applyStatus(S.files.length ? '就绪' : '就绪 · 先添加要处理的文件', 'ok');
}

function setBusy(busy, phase) {
  const changed = (S.busy !== !!busy) || (S.phase !== phase);
  S.busy = !!busy;
  S.phase = phase || '';
  document.body.classList.toggle('busy', S.busy);
  document.body.classList.toggle('locked', S.busy && S.phase === 'run');
  $('#btnPreview').disabled = S.busy;
  if (S.busy) {
    updateBusyStatus();
  } else if (changed) {
    idleStatus();
    if (S.phase === '' && !S.lastDone) {
      $('#progressFill').style.width = S.files.length ? '100%' : '0%';
      if (!S.phase) setTimeout(() => { if (!S.busy) $('#progressFill').style.width = '0%'; }, 650);
    }
    $('#progressSub').textContent = '';
  }
}

/* ═══════════════════════════════════════════════════════════════════
   日志
   ═══════════════════════════════════════════════════════════════════ */
function pushLog(msg, level = 'info', quiet = false) {
  const body = $('#logBody');
  if (!body) return;
  if (body.querySelector('.log-empty')) body.innerHTML = '';
  if (msg === '' || msg == null) {
    const gap = document.createElement('div');
    gap.className = 'log-gap';
    body.appendChild(gap);
  } else {
    const line = document.createElement('div');
    line.className = 'log-line ' + (level || 'info');
    const t = document.createElement('span');
    t.className = 'lt'; t.textContent = hms();
    const m = document.createElement('span');
    m.className = 'lm'; m.textContent = String(msg);
    line.appendChild(t); line.appendChild(m);
    body.appendChild(line);
  }
  while (body.children.length > 700) body.removeChild(body.firstElementChild);
  $('#logCount').textContent = body.children.length > 40 ? `${body.children.length} 行` : '';
  const near = body.scrollHeight - body.scrollTop - body.clientHeight < 80;
  if (near || !quiet) body.scrollTop = body.scrollHeight;
  if (S.logCollapsed && !quiet) { /* 折叠时不打扰 */ }
}

/* ═══════════════════════════════════════════════════════════════════
   事件处理
   ═══════════════════════════════════════════════════════════════════ */
function handleEvents(events) {
  for (const ev of events) {
    if (!ev || !ev.type) continue;
    switch (ev.type) {
      case 'log':
        pushLog(ev.msg, ev.level || 'info');
        break;
      case 'files':
        setFiles(ev.files || []);
        break;
      case 'scan_start':
        if (ev.module && ev.module !== S.cfg.module) break;
        S.lastDone = null; S.lastScanSummary = null;
        $('#btnOpenOut').classList.add('hidden');
        S.progress = { i: 0, n: ev.total || S.files.length, label: '' };
        break;
      case 'scan': {
        if (ev.module && ev.module !== S.cfg.module) break;
        const p = ev.path;
        S.infos.set(p, ev.info);
        S.pending.delete(p);
        if (S.files.includes(p)) updateRow(p);
        updateStats();
        break;
      }
      case 'scan_done':
        if (ev.module && ev.module !== S.cfg.module) break;
        for (const p of S.files) {
          if (S.pending.has(p)) {
            const info = S.infos.get(p);
            if (!(info && infoMatchesModule(info))) {
              S.pending.delete(p);
              updateRow(p);
            }
          }
        }
        S.pending.clear();
        S.lastDone = null;
        S.progress = { i: 0, n: 0, label: '' };
        S.lastScanSummary = scanSummaryText();
        updateStats();
        if (!S.busy) { idleStatus(); $('#progressFill').style.width = '0%'; }
        break;
      case 'progress':
        if (ev.n) S.progress = { i: ev.i, n: ev.n, label: ev.label || '' };
        if (ev.label && ev.label !== '正在扫描') S.sub = { a: 0, b: 0 };
        if (S.busy) updateBusyStatus();
        break;
      case 'sub':
        S.sub = { a: ev.a || 0, b: ev.b || 0 };
        if (S.busy) updateBusyStatus();
        break;
      case 'done': {
        S.progress = { i: 0, n: 0, label: '' };
        S.sub = { a: 0, b: 0 };
        S.busy = false; S.phase = '';
        document.body.classList.remove('busy', 'locked');
        $('#btnPreview').disabled = false;
        const stopped = !!ev.stopped;
        const text = stopped
          ? `已停止：成功 ${ev.done} · 跳过 ${ev.skipped} · 失败 ${ev.failed}`
          : `完成：成功 ${ev.done} · 跳过 ${ev.skipped} · 失败 ${ev.failed}`;
        S.lastDone = { text, dot: stopped ? 'warn' : (ev.failed ? 'err' : 'ok') };
        applyStatus(text, S.lastDone.dot);
        $('#progressFill').style.width = '100%';
        setTimeout(() => { if (!S.busy) $('#progressFill').style.width = '0%'; }, 750);
        $('#progressSub').textContent = '';
        if (ev.open_dir) {
          S.lastOpenDir = ev.open_dir;
          $('#btnOpenOut').classList.remove('hidden');
        } else {
          S.lastOpenDir = '';
          $('#btnOpenOut').classList.add('hidden');
        }
        if (stopped) toast(text, 'warn', 3600);
        else if (ev.failed) toast(`处理结束，有 ${ev.failed} 个文件失败，详见日志`, 'warn', 4200);
        else toast(`处理完成：成功 ${ev.done} 个，跳过 ${ev.skipped} 个`, 'ok', 3200);
        break;
      }
      default:
        break;
    }
  }
}

/* ═══════════════════════════════════════════════════════════════════
   交互：文件
   ═══════════════════════════════════════════════════════════════════ */
async function addFromDisk(kind) {
  if (S.busy && S.phase === 'run') { toast('正在处理，等当前任务结束再添加', 'warn'); return; }
  try {
    const r = kind === 'folder' ? await S.api.pick_folder() : await S.api.pick_files();
    const paths = (r && r.paths) || [];
    if (paths.length) await addPaths(paths);
  } catch (e) {
    toast('打开文件对话框失败', 'err');
  }
}

async function addPaths(paths) {
  let res;
  try { res = await S.api.add_paths(paths); }
  catch (e) { toast('添加失败：' + (e && e.message || e), 'err'); return; }
  if (!res || !res.ok) { toast((res && res.message) || '添加失败', 'warn'); return; }
  if (res.files) setFiles(res.files);
  if (res.hint) toast(res.hint, 'warn', 4800);
  else if (res.added === 0) toast('没有新增文件', 'info');
  if (res.need_calibre) {
    toast(`列表里有 ${res.need_calibre} 个 MOBI / AZW3，但本机未安装 Calibre`, 'warn', 4500);
  }
}

async function onRemoveFile(path) {
  if (S.busy && S.phase === 'run') return;
  try {
    const res = await S.api.remove_file(path);
    if (res && res.ok) {
      setFiles(res.files || []);
      if (!S.files.length) { S.lastDone = null; S.lastScanSummary = null; } else { S.lastDone = null; }
      updateAll();
    }
  } catch (e) { /* ignore */ }
}

async function onClearAll() {
  if (!S.files.length) return;
  if (S.busy && S.phase === 'run') { toast('正在处理，等当前任务结束再清空', 'warn'); return; }
  const ok = await confirmAction('清空列表？',
    `<p>将移除列表里的 <b>${S.files.length}</b> 个文件，<b>不会删除磁盘上的任何文件</b>。</p>`,
    '清空', 'btn-danger-soft');
  if (!ok) return;
  try {
    const res = await S.api.clear_files();
    if (res && res.ok) {
      S.infos.clear(); S.pending.clear();
      S.lastDone = null; S.lastScanSummary = null; S.lastOpenDir = '';
      $('#btnOpenOut').classList.add('hidden');
      setFiles([]);
      updateAll();
      toast('列表已清空', 'info');
    }
  } catch (e) { /* ignore */ }
}

/* ═══════════════════════════════════════════════════════════════════
   交互：模块 / 设置
   ═══════════════════════════════════════════════════════════════════ */
async function setModule(m) {
  if (S.cfg.module === m) return;
  if (S.busy && S.phase === 'run') { toast('正在处理，等当前任务结束再切换模块', 'warn'); return; }
  S.cfg.module = m;
  S.infos.clear();
  S.pending = new Set(S.files);
  S.lastDone = null; S.lastScanSummary = null;
  S.rowEls = new Map();
  $('#calibResult').classList.add('hidden');
  updateModuleUI();
  updateComicTargetUI();
  updateNovelTargetUI();
  updateOutPreview();
  renderTable();
  updateStats();
  idleStatus();
  pushLog(`切换到${m === 'novel' ? '轻小说' : '漫画'}模块`, 'info');
  await saveSettingsNow();
  if (S.files.length) {
    try { await S.api.rescan(); } catch (e) { /* ignore */ }
  }
}

let comicRecomputeTimer = null;
function scheduleComicRecompute() {
  clearTimeout(comicRecomputeTimer);
  comicRecomputeTimer = setTimeout(async () => {
    if (S.cfg.module !== 'comic' || !S.files.length) return;
    try {
      const r = await S.api.update_comic_verdicts(S.cfg);
      if (r && r.verdicts) {
        let changed = false;
        for (const p of S.files) {
          const v = r.verdicts[p];
          const info = S.infos.get(p);
          if (info && v !== undefined && info.verdict !== v) {
            info.verdict = v; changed = true; updateRow(p);
          }
        }
        if (changed) updateStats();
      }
    } catch (e) { /* ignore */ }
  }, 150);
}

let novelRescanTimer = null;
function scheduleNovelRescan() {
  clearTimeout(novelRescanTimer);
  novelRescanTimer = setTimeout(async () => {
    if (S.cfg.module !== 'novel' || !S.files.length) return;
    if (Number(S.cfg.nv_col) > Number(S.cfg.nv_w)) return;
    await saveSettingsNow();
    try { await S.api.rescan(); } catch (e) { /* ignore */ }
  }, 650);
}

function onComicTargetChanged() {
  updateComicTargetUI();
  updateOutPreview();
  queueSave();
  scheduleComicRecompute();
}

function onNovelTargetChanged() {
  updateNovelTargetUI();
  updateOutPreview();
  queueSave();
  scheduleNovelRescan();
}

function readIntInput(el, min, max) {
  const v = parseInt(String(el.value).trim(), 10);
  if (!Number.isFinite(v) || v < min || v > max) return null;
  return v;
}

function bindStaticEvents() {
  /* 文件操作 */
  $('#btnAddFiles').addEventListener('click', () => addFromDisk('files'));
  $('#btnAddFolder').addEventListener('click', () => addFromDisk('folder'));
  $('#heroAddFiles').addEventListener('click', () => addFromDisk('files'));
  $('#heroAddFolder').addEventListener('click', () => addFromDisk('folder'));
  $('#btnClear').addEventListener('click', onClearAll);

  /* 主题与环境 */
  $('#themeBtn').addEventListener('click', () => applyTheme(S.theme === 'dark' ? 'light' : 'dark'));
  $('#envBtn').addEventListener('click', openEnvModal);

  /* 模块切换 */
  $$('.mode-btn', $('#modeSwitch')).forEach((b) => b.addEventListener('click', () => setModule(b.dataset.mode)));

  /* 日志折叠 */
  $('#btnLogToggle').addEventListener('click', () => {
    S.logCollapsed = !S.logCollapsed;
    $('#logCard').classList.toggle('collapsed', S.logCollapsed);
  });

  /* 漫画目标 */
  $$('#comicModeSeg button').forEach((b) => b.addEventListener('click', () => {
    if (S.cfg.mode === b.dataset.mode) return;
    S.cfg.mode = b.dataset.mode;
    onComicTargetChanged();
  }));
  $('#brandSel').addEventListener('change', () => {
    S.cfg.brand = $('#brandSel').value;
    fillBrandModels(S.cfg.brand, '');
    onComicTargetChanged();
  });
  $('#modelSel').addEventListener('change', () => {
    S.cfg.model = $('#modelSel').value;
    $('#modelSel').title = S.cfg.model;
    onComicTargetChanged();
  });
  $('#presetSel').addEventListener('change', () => {
    const idx = parseInt($('#presetSel').value, 10);
    if (!(idx >= 0 && idx < S.presets.length)) return;
    const h = Number(S.presets[idx][1]);
    const w = Math.round(h * 0.75 / 2) * 2;
    S.cfg.width = w; S.cfg.height = h;
    $('#wInput').value = w; $('#hInput').value = h;
    $('#presetSel').value = '-1';
    onComicTargetChanged();
  });
  [['wInput', 'width'], ['hInput', 'height']].forEach(([id, key]) => {
    const el = $('#' + id);
    el.addEventListener('input', () => {
      const v = readIntInput(el, 100, 20000);
      if (v === null) return;
      S.cfg[key] = v;
      onComicTargetChanged();
    });
    el.addEventListener('blur', () => { el.value = S.cfg[key]; });
  });

  /* 轻小说目标 */
  [['nvW', 'nv_w', 200, 20000], ['nvH', 'nv_h', 200, 20000], ['nvCol', 'nv_col', 1, 20000]].forEach(([id, key, lo, hi]) => {
    const el = $('#' + id);
    el.addEventListener('input', () => {
      const v = readIntInput(el, lo, hi);
      if (v === null) return;
      S.cfg[key] = v;
      if (key === 'nv_col') $('#nvColRange').value = String(Math.min(Math.max(v, 200), Math.max(200, Number(S.cfg.nv_w))));
      onNovelTargetChanged();
    });
    el.addEventListener('blur', () => { el.value = S.cfg[key]; });
  });
  $('#nvColRange').addEventListener('input', () => {
    const v = parseInt($('#nvColRange').value, 10);
    if (!Number.isFinite(v)) return;
    S.cfg.nv_col = v;
    $('#nvCol').value = v;
    syncRangeFill($('#nvColRange'));
    onNovelTargetChanged();
  });

  /* 标定 */
  $('#btnTestPage').addEventListener('click', onGenTestPage);
  $('#btnShot').addEventListener('click', onPickShot);

  /* 旋转 */
  $('#rotOn').addEventListener('change', () => {
    const on = $('#rotOn').checked;
    if (S.cfg.module === 'novel') {
      S.cfg.nv_rot_on = on;
      $('#rotDirSeg').classList.toggle('disabled', !on);
      onNovelTargetChanged();
    } else {
      S.cfg.rotate_spread = on;
      $('#rotDirSeg').classList.toggle('disabled', !on);
      updateComicTargetUI();
      queueSave();
    }
  });
  $$('#rotDirSeg button').forEach((b) => b.addEventListener('click', () => {
    if ($('#rotDirSeg').classList.contains('disabled')) return;
    const dir = Number(b.dataset.dir) === 2 ? 2 : 1;
    if (S.cfg.module === 'novel') {
      S.cfg.nv_rot = dir;
      setSeg($('#rotDirSeg'), dir);
      onNovelTargetChanged();
    } else {
      S.cfg.rotate_dir = dir;
      setSeg($('#rotDirSeg'), dir);
      queueSave();
    }
  }));

  /* 渲染 */
  $('#filterSel').addEventListener('change', () => { S.cfg.filter = $('#filterSel').value; queueSave(); });
  $('#qualityRange').addEventListener('input', () => {
    const q = parseInt($('#qualityRange').value, 10);
    if (!Number.isFinite(q)) return;
    S.cfg.quality = q;
    syncRangeFill($('#qualityRange'));
    $('#qualityVal').textContent = '档位 ' + q;
    queueSave();
  });

  /* 输出 */
  $$('input[name=out_mode]').forEach((r) => r.addEventListener('change', () => {
    if (!r.checked) return;
    S.cfg.out_mode = r.value;
    updateOutputUI();
    queueSave();
  }));
  $('#outDir').addEventListener('input', () => {
    S.cfg.out_dir = $('#outDir').value;
    updateOutPreview();
    queueSave();
  });
  $('#btnPickOut').addEventListener('click', async () => {
    try {
      const r = await S.api.pick_folder();
      const p = r && r.paths && r.paths[0];
      if (p) {
        S.cfg.out_dir = p;
        $('#outDir').value = p;
        updateOutPreview();
        queueSave();
      }
    } catch (e) { /* ignore */ }
  });
  $('#optOverwrite').addEventListener('change', () => { S.cfg.overwrite = $('#optOverwrite').checked; queueSave(); });
  $('#optSubdirs').addEventListener('change', () => { S.cfg.scan_subdirs = $('#optSubdirs').checked; queueSave(); });

  /* 底部操作 */
  $('#btnStart').addEventListener('click', () => doStart(true, false));
  $('#btnPreview').addEventListener('click', () => doStart(false, false));
  $('#btnStop').addEventListener('click', onStop);
  $('#btnOpenOut').addEventListener('click', async () => {
    if (S.lastOpenDir) { try { await S.api.open_folder(S.lastOpenDir); } catch (e) { /* ignore */ } }
  });

  /* 拖放高亮 */
  let dragDepth = 0;
  window.addEventListener('dragenter', (e) => {
    if (!e.dataTransfer || !Array.from(e.dataTransfer.types || []).includes('Files')) return;
    e.preventDefault();
    dragDepth++;
    document.body.classList.add('dragging');
  });
  window.addEventListener('dragover', (e) => {
    if (e.dataTransfer && Array.from(e.dataTransfer.types || []).includes('Files')) e.preventDefault();
  });
  window.addEventListener('dragleave', () => {
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) document.body.classList.remove('dragging');
  });
  window.addEventListener('drop', (e) => {
    dragDepth = 0;
    document.body.classList.remove('dragging');
    e.preventDefault();
    if (S.mock) toast('浏览器预览里不支持拖放，请在 Studio 窗口里使用', 'info', 3200);
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && $('#overlay')) closeModal('__dismiss');
  });
}

/* ═══════════════════════════════════════════════════════════════════
   标定
   ═══════════════════════════════════════════════════════════════════ */
async function onGenTestPage() {
  if (S.busy) { toast('正在忙，稍后再试', 'warn'); return; }
  try {
    const r = await S.api.gen_test_page();
    if (!r || r.cancelled) return;
    if (!r.ok) { toast(r.msg || '生成失败', 'err', 4200); return; }
    const body = `<p>已保存到：</p><span class="modal-path">${esc(r.path)}</span>
      <div class="modal-guide">${esc(r.guide || '')}</div>`;
    await showModal({
      title: `标定测试页已生成（${Number(r.size_kb || 0).toFixed(1)} KB）`,
      body,
      actions: [{ label: '知道了', value: true, cls: 'btn-primary' }],
    });
  } catch (e) {
    toast('生成失败：' + (e && e.message || e), 'err');
  }
}

async function onPickShot() {
  if (S.busy) { toast('正在忙，稍后再试', 'warn'); return; }
  let r;
  try { r = await S.api.pick_shot(); } catch (e) { toast('识别失败：' + (e && e.message || e), 'err'); return; }
  if (!r || r.cancelled) return;
  if (!r.ok) {
    await showModal({
      title: '没能识别这张截图',
      body: `<p>${esc(r.reason || '截图里找不到标定色块。')}</p>
        <p>请确认截的是阅读器里打开「${esc(S.boot.test_epub_name || '屏幕标定测试.epub')}」后的整页画面，而不是把色块图当图片打开。</p>`,
      actions: [{ label: '知道了', value: true, cls: 'btn-primary' }],
    });
    return;
  }
  const scr = r.screen || [];
  S.cfg.nv_w = Number(scr[0]) || S.cfg.nv_w;
  S.cfg.nv_h = Number(scr[1]) || S.cfg.nv_h;
  S.cfg.nv_col = Number(r.column) || S.cfg.nv_col;
  $('#nvW').value = S.cfg.nv_w;
  $('#nvH').value = S.cfg.nv_h;
  $('#nvCol').value = S.cfg.nv_col;
  updateNovelTargetUI();
  updateOutPreview();
  const res = $('#calibResult');
  res.className = 'calib-result' + (r.warn ? ' has-warn' : '');
  const pct = ((Number(r.ratio) || 0) * 100).toFixed(1);
  res.innerHTML = `<b>已识别</b>：屏幕 ${esc(S.cfg.nv_w)}×${esc(S.cfg.nv_h)}，版心 ${esc(S.cfg.nv_col)} px（占屏宽 ${pct}%）` +
    (r.reason ? `<br>${esc(r.reason)}` : '') +
    (r.warn ? `<br>注意：${esc(r.warn)}` : '');
  res.classList.remove('hidden');
  toast(`已识别并填入：${S.cfg.nv_w}×${S.cfg.nv_h}，版心 ${S.cfg.nv_col}`, r.warn ? 'warn' : 'ok', 3600);
  await saveSettingsNow();
  scheduleNovelRescan();
}

/* ═══════════════════════════════════════════════════════════════════
   弹窗
   ═══════════════════════════════════════════════════════════════════ */
let modalResolve = null;

function showModal({ title, body, actions }) {
  return new Promise((resolve) => {
    if ($('#overlay')) closeModal('__replaced');
    modalResolve = resolve;
    const acts = actions && actions.length ? actions : [{ label: '知道了', value: true, cls: 'btn-primary' }];
    const ov = document.createElement('div');
    ov.className = 'overlay';
    ov.id = 'overlay';
    ov.innerHTML = `<div class="modal" role="dialog" aria-modal="true" aria-label="${esc(title)}">
        <h3>${esc(title)}</h3>
        <div class="modal-body">${body || ''}</div>
        <div class="modal-actions">${acts.map((a, i) =>
          `<button class="btn ${a.cls || 'btn-ghost'}" data-idx="${i}">${esc(a.label)}</button>`).join('')}</div>
      </div>`;
    ov.addEventListener('mousedown', (e) => { if (e.target === ov) closeModal('__dismiss'); });
    $$('.modal-actions [data-idx]', ov).forEach((b) => b.addEventListener('click', () => {
      const a = acts[Number(b.dataset.idx)];
      closeModal(a.value === undefined ? true : a.value);
    }));
    $('#modalRoot').appendChild(ov);
    requestAnimationFrame(() => ov.classList.add('show'));
  });
}

function closeModal(value) {
  const ov = $('#overlay');
  if (ov) {
    ov.classList.remove('show');
    setTimeout(() => { if (ov.parentNode) ov.remove(); }, 140);
  }
  const r = modalResolve;
  modalResolve = null;
  if (r) r(value === undefined ? '__dismiss' : value);
}

async function confirmAction(title, body, okLabel, okCls = 'btn-primary') {
  const v = await showModal({
    title, body,
    actions: [
      { label: '取消', value: false, cls: 'btn-ghost' },
      { label: okLabel, value: true, cls: okCls },
    ],
  });
  return v === true;
}

async function openEnvModal() {
  const env = S.env || {};
  const rows = [
    { name: 'ffmpeg', ok: !!env.ffmpeg, path: env.ffmpeg || '未找到 · 自动退回 Pillow 缩放' },
    { name: 'Calibre', ok: !!env.calibre, path: env.calibre || '未找到 · MOBI / AZW3 无法处理' },
    { name: 'PDF 组件', ok: !!env.pdf, path: env.pdf ? 'pypdfium2 已就绪' : '未找到 · PDF 无法处理' },
  ];
  const body = '<div class="env-list">' + rows.map((r) => `<div class="env-row ${r.ok ? '' : 'missing'}">
      <span class="env-name">${esc(r.name)}</span>
      <span class="env-path" title="${esc(r.path)}">${esc(r.path)}</span>
      <span class="pill ${r.ok ? 'ok' : 'warn'}"><span class="dot"></span>${r.ok ? '已找到' : '缺失'}</span>
    </div>`).join('') + `</div>
    <p style="margin-top:10px">ffmpeg 与 Calibre 为可选组件：缺少 ffmpeg 时自动用 Pillow 缩放；缺少 Calibre 时 MOBI / AZW3 会被跳过。安装后点「重新检测」即时生效，不必重启。</p>`;
  const actions = [
    { label: '关闭', value: 'close', cls: 'btn-ghost' },
    { label: '重新检测', value: 'redetect', cls: 'btn-soft' },
  ];
  if (!env.calibre) actions.push({ label: '打开 Calibre 下载页', value: 'calibre', cls: 'btn-primary' });
  const v = await showModal({ title: '外部工具', body, actions });
  if (v === 'redetect') {
    try {
      const r = await S.api.redetect();
      if (r && r.env) applyEnv(r.env);
      if (r && Array.isArray(r.logs)) r.logs.forEach((l) => pushLog(l.msg, l.level || 'info'));
    } catch (e) { /* ignore */ }
    toast('已重新检测外部工具', 'info');
    openEnvModal();
  } else if (v === 'calibre') {
    try { await S.api.open_url(S.boot.calibre_url); } catch (e) { /* ignore */ }
    toast('已在浏览器打开 Calibre 下载页', 'info');
  }
}

/* ═══════════════════════════════════════════════════════════════════
   开始处理
   ═══════════════════════════════════════════════════════════════════ */
async function askCalibre(count, apply) {
  const body = `<p>列表里有 <b>${count}</b> 个 MOBI / AZW3 文件。这两种格式的正文是压缩流，直接改二进制会破坏目录索引，需要 Calibre 的 <code class="code">ebook-convert</code> 做「转 EPUB → 处理 → 转回原格式」的往返。</p>
    <p>本机暂时没找到 Calibre。它是免费开源软件，装好后会自动识别，不需要额外配置。</p>`;
  const v = await showModal({
    title: '处理 MOBI / AZW3 需要 Calibre',
    body,
    actions: [
      { label: '取消', value: 'cancel', cls: 'btn-ghost' },
      { label: '打开下载页', value: 'download', cls: 'btn-soft' },
      { label: '跳过这些文件，先处理其他', value: 'skip', cls: 'btn-primary' },
    ],
  });
  if (v === 'download') {
    try { await S.api.open_url(S.boot.calibre_url); } catch (e) { /* ignore */ }
    pushLog('已打开 Calibre 下载页：' + S.boot.calibre_url, 'info');
    toast('已在浏览器打开 Calibre 下载页', 'info');
  } else if (v === 'skip') {
    await doStart(apply, true);
  }
}

async function doStart(apply, skipKf8 = false) {
  if (S.busy) return;
  if (!S.files.length) { toast('先添加要处理的文件', 'warn'); return; }

  if (S.cfg.module === 'novel') {
    if (Number(S.cfg.nv_col) > Number(S.cfg.nv_w)) {
      toast('版心宽不能大于屏幕宽，先调整一下', 'warn');
      $('#nvCol').focus();
      return;
    }
  } else if (S.cfg.mode === 'auto' && !device()) {
    toast('请先选择阅读器型号', 'warn');
    return;
  }
  if (S.cfg.out_mode === 'custom' && !String(S.cfg.out_dir || '').trim()) {
    toast('请选择输出目录', 'warn');
    $('#outDir').focus();
    return;
  }

  await saveSettingsNow();

  if (apply && S.cfg.out_mode === 'inplace') {
    const ok = await confirmAction('原地覆盖源文件？',
      `<p>将直接替换列表里的 <b>${S.files.length}</b> 个源文件，<b>原始内容不可恢复</b>。</p>
       <p>已经是目标尺寸的插图会自动跳过，不会被改写。</p>`,
      '确认覆盖', 'btn-danger-soft');
    if (!ok) return;
  }

  S.lastApply = apply;
  S.lastDone = null;
  S.lastScanSummary = null;
  S.lastOpenDir = '';
  $('#btnOpenOut').classList.add('hidden');
  S.progress = { i: 0, n: S.files.length, label: '' };
  S.sub = { a: 0, b: 0 };

  let r;
  try {
    r = await S.api.start(apply, skipKf8);
  } catch (e) {
    toast('启动失败：' + (e && e.message || e), 'err', 4200);
    return;
  }
  if (!r || !r.ok) {
    if (r && r.error === 'calibre') { askCalibre(r.count || 0, apply); return; }
    toast((r && r.message) || '无法开始处理', 'warn', 4000);
    return;
  }
  setBusy(true, 'run');
}

async function onStop() {
  if (!S.busy) return;
  try { await S.api.stop(); } catch (e) { /* ignore */ }
  applyStatus('正在停止…', 'warn');
}

/* ═══════════════════════════════════════════════════════════════════
   Toast
   ═══════════════════════════════════════════════════════════════════ */
function toast(msg, level = 'info', ms = 2800) {
  const root = $('#toastRoot');
  if (!root) return;
  const icons = { ok: ICON.check, warn: ICON.alert, err: ICON.alert, info: ICON.info };
  const el = document.createElement('div');
  el.className = 'toast ' + level;
  el.innerHTML = `<span class="t-ico">${icons[level] || icons.info}</span><span>${esc(msg)}</span>`;
  root.appendChild(el);
  while (root.children.length > 4) root.removeChild(root.firstElementChild);
  setTimeout(() => {
    el.classList.add('out');
    setTimeout(() => { if (el.parentNode) el.remove(); }, 220);
  }, ms);
}

/* ---------- 启动 ---------- */
if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', init);
} else {
  init();
}

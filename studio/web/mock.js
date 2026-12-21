'use strict';
/* ═══════════════════════════════════════════════════════════════════
   浏览器预览用的假后端（?mock=1），仅供截图和调样式使用。
   真正的 Studio 窗口走 window.pywebview.api，不会加载这段数据。
   ═══════════════════════════════════════════════════════════════════ */
window.__createMockApi = function (params) {
  const mode = params.get('mode') === 'novel' ? 'novel' : 'comic';
  const empty = params.get('empty') === '1';

  const catalog = {
    'Kobo': [
      ['Libra H2O / Libra 2 / Libra Colour', 1264, 1680, 7.0, 300, true, '含彩屏款'],
    ],
    '文石 BOOX': [
      ['Note Air 4C / Note Air 5C / Note Air 6 C', 1860, 2480, 10.3, 300, true, '含彩屏款'],
      ['Note Mini C', 1536, 2048, 8.52, 300, true, '彩屏'],
      ['Palma / Palma 2 / Palma 2 Pro / Palma 3', 824, 1648, 6.13, 300, true, '手机形态'],
    ],
    '掌阅 iReader': [
      ['Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra', 1072, 1448, 6.0, 300, true, ''],
      ['Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo', 1264, 1680, 7.0, 300, true, '含彩屏款'],
      ['Ocean 3 Plus / Ocean 4 Plus 典藏版', 1440, 1920, 8.0, 300, true, ''],
    ],
  };
  const presets = [
    ['1920 高（掌阅 Ocean 3 Plus，8 寸）', 1920],
    ['1696 高（7 寸 300ppi）', 1696],
    ['2480 高（10.3 寸 300ppi）', 2480],
  ];

  const env = { ffmpeg: 'C:\\Users\\yeslo\\AppData\\Local\\Programs\\ffmpeg\\ffmpeg.EXE', calibre: '', pdf: true };
  const cfg = {
    mode: 'auto', brand: '掌阅 iReader', model: 'Ocean 3 Plus',
    width: 1440, height: 1920, filter: 'spline', quality: 2,
    out_mode: 'same', out_dir: '', scan_subdirs: true, overwrite: false,
    rotate_spread: false, rotate_dir: 1, module: mode,
    nv_w: 1440, nv_h: 1920, nv_col: 1300, nv_rot_on: true, nv_rot: 2,
  };

  const comicFiles = [
    ['D:\\漫画\\进击的巨人\\进击的巨人 卷01.epub', { name: '进击的巨人 卷01.epub', ext: '.epub', size_mb: 128.4, n_img: 186, h_med: 2048, h_min: 2030, h_max: 2060, verdict: '需缩小', err: '' }],
    ['D:\\漫画\\进击的巨人\\进击的巨人 卷02.epub', { name: '进击的巨人 卷02.epub', ext: '.epub', size_mb: 131.7, n_img: 190, h_med: 1920, h_min: 1918, h_max: 1922, verdict: '点对点', err: '' }],
    ['D:\\漫画\\深海迷航\\深海迷航 01.zip', { name: '深海迷航 01.zip', ext: '.zip', size_mb: 96.2, n_img: 214, h_med: 1600, h_min: 1580, h_max: 1640, verdict: '需放大', err: '' }],
    ['D:\\漫画\\深海迷航\\深海迷航 02.cbz', { name: '深海迷航 02.cbz', ext: '.cbz', size_mb: 88.3, n_img: 198, h_med: 1920, h_min: 1916, h_max: 1924, verdict: '点对点', err: '' }],
    ['D:\\漫画\\杂项\\设定资料集 文字版.epub', { name: '设定资料集 文字版.epub', ext: '.epub', size_mb: 1.9, n_img: 0, h_med: 0, h_min: 0, h_max: 0, kind: 'text', verdict: '文字版', err: '' }],
    ['D:\\漫画\\Kindle 旧收藏\\旧收藏合集.mobi', { name: '旧收藏合集.mobi', ext: '.mobi', size_mb: 12.6, n_img: 120, h_med: 1920, h_min: 1910, h_max: 1930, verdict: '点对点', err: '' }],
    ['D:\\漫画\\杂项\\破损文件.epub', { name: '破损文件.epub', ext: '.epub', size_mb: 0.3, n_img: 0, verdict: '读取失败', err: 'File is not a zip file' }],
  ];
  const novelFiles = [
    ['D:\\轻小说\\持续狩猎史莱姆三百年\\第21卷.epub', { name: '第21卷.epub', ext: '.epub', size_mb: 9.8, page: 21, mixed: 14, need: 32, unrecognized: 5, err: '' }],
    ['D:\\轻小说\\持续狩猎史莱姆三百年\\第22卷.epub', { name: '第22卷.epub', ext: '.epub', size_mb: 10.2, page: 18, mixed: 12, need: 0, unrecognized: 2, err: '' }],
    ['D:\\轻小说\\关于我说出「想交个漂亮多金的女友」后\\03.epub', { name: '03.epub', ext: '.epub', size_mb: 9.3, page: 12, mixed: 9, need: 13, unrecognized: 1, err: '' }],
    ['D:\\轻小说\\变态王子与不笑猫\\01.epub', { name: '01.epub', ext: '.epub', size_mb: 7.1, page: 15, mixed: 6, need: 0, unrecognized: 1, err: '' }],
    ['D:\\轻小说\\Kindle 旧收藏\\某书.mobi', { name: '某书.mobi', ext: '.mobi', size_mb: 6.4, page: 0, mixed: 0, need: null, unrecognized: 0, err: '' }],
    ['D:\\轻小说\\杂项\\损坏的合集.epub', { name: '损坏的合集.epub', ext: '.epub', size_mb: 0.4, page: 0, mixed: 0, need: 0, unrecognized: 0, err: '读取失败：File is not a zip file' }],
  ];

  let files = [];
  let infos = {};
  if (!empty) {
    for (const [p, info] of (mode === 'novel' ? novelFiles : comicFiles)) {
      files.push(p);
      infos[p] = Object.assign({ path: p }, info);
    }
  }

  const logs = [
    { msg: '墨水屏阅读器点对点适配 · Studio 预览版｜引擎与经典界面共用，设置也共用', level: 'info' },
    { msg: 'ffmpeg：C:\\Users\\yeslo\\AppData\\Local\\Programs\\ffmpeg\\ffmpeg.EXE', level: 'muted' },
    { msg: '未找到 Calibre：MOBI / AZW3 无法处理，加入这类文件时会提示。', level: 'warn' },
  ];
  if (!empty) {
    logs.push({ msg: `加入 ${files.length} 个文件（共 ${files.length} 个）`, level: 'info' });
    if (mode === 'novel') {
      logs.push({ msg: '扫描完成：需处理 3 本（共 45 张） · 已适配 2 本', level: 'warn' });
    } else {
      logs.push({ msg: '扫描完成：需处理 2 本 · 点对点 3 本 · 文字版 1 本', level: 'warn' });
    }
  }

  const ok = (v) => Promise.resolve(v);
  return {
    bootstrap: () => ok({
      name: '墨水屏阅读器点对点适配', ui: 'Studio', version: '1.4',
      env, cfg, catalog, presets, filters: ['spline', 'lanczos', 'bicubic', 'bilinear'],
      supported_ext: ['.epub', '.zip', '.cbz', '.pdf', '.mobi', '.azw3'],
      calibre_url: 'https://calibre-ebook.com/download_windows',
      test_epub_name: '屏幕标定测试.epub',
      logs,
      startup_paths: [],
      mock: { files, infos },
    }),
    poll: () => ok({ events: [], busy: false, phase: '' }),
    save_settings: (c) => ok({ ok: true, cfg: c, env }),
    set_theme: () => ok({ ok: true }),
    redetect: () => ok({ env, logs: [] }),
    update_comic_verdicts: () => {
      const v = {};
      for (const p of files) if (infos[p] && infos[p].verdict) v[p] = infos[p].verdict;
      return ok({ verdicts: v });
    },
    rescan: () => ok({ ok: true, started: true }),
    pick_files: () => ok({ paths: [] }),
    pick_folder: () => ok({ paths: [] }),
    add_paths: () => ok({ ok: true, added: 0, files }),
    remove_file: (p) => {
      files = files.filter((f) => f !== p);
      delete infos[p];
      return ok({ ok: true, files });
    },
    clear_files: () => { files = []; infos = {}; return ok({ ok: true, files }); },
    gen_test_page: () => ok({ ok: false, cancelled: true }),
    pick_shot: () => ok({ ok: false, cancelled: true }),
    start: () => ok({ ok: false, error: 'mock', message: '这是浏览器预览，不会真的处理文件' }),
    stop: () => ok({ ok: true }),
    open_url: () => ok({ ok: true }),
    open_folder: () => ok({ ok: false }),
  };
};

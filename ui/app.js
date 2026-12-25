const invoke = window.__TAURI__.core.invoke;

// ---------- formatting helpers ----------
const fmtBytes = (b) => {
  if (b == null) return '—';
  if (b < 1024) return `${b} B`;
  const units = ['KB', 'MB', 'GB', 'TB', 'PB'];
  let i = -1;
  do { b /= 1024; i++; } while (b >= 1024 && i < units.length - 1);
  return `${b >= 100 ? b.toFixed(0) : b.toFixed(1)} ${units[i]}`;
};
const fmtRate = (bps) => {
  if (bps == null) return '—';
  if (bps < 1024) return `${bps} B/s`;
  if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(1)} KB/s`;
  return `${(bps / 1024 / 1024).toFixed(2)} MB/s`;
};
const fmtDur = (sec) => {
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  return d > 0 ? `${d} 天 ${h} 小时` : `${h} 小时 ${m} 分`;
};
const pct = (v) => (v == null ? '—' : `${v.toFixed(1)}%`);
const el = (id) => document.getElementById(id);
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const barClass = (p) => (p >= 90 ? 'crit' : p >= 70 ? 'warn' : '');

// ---------- CPU sparkline history ----------
const CPU_HISTORY_MAX = 60;
const cpuHistory = [];

function sparklineSvg(history) {
  if (!history.length) return '';
  const w = 56, h = 20;
  const step = w / (CPU_HISTORY_MAX - 1);
  const x0 = w - (history.length - 1) * step; // right-aligned, grows leftward
  const points = history
    .map((v, i) => `${(x0 + i * step).toFixed(1)},${(h - (Math.min(v, 100) / 100) * (h - 2) - 1).toFixed(1)}`)
    .join(' ');
  return `<svg class="spark" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
    <polyline points="${points}" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>
  </svg>`;
}

// ---------- renderers ----------
function renderBattery(b) {
  if (!b || !b.present) { el('sec-battery').style.display = 'none'; return; }
  el('sec-battery').style.display = '';
  const stateText = {
    charging: '充电中', discharging: '使用电池', full: '已充满',
    'not-charging': '未充电', empty: '已耗尽', unknown: '—',
  }[b.state] || '—';
  const tte = b.timeToEmptyMin ? `剩余 ${Math.floor(b.timeToEmptyMin / 60)}:${String(b.timeToEmptyMin % 60).padStart(2, '0')}` : '';
  const ttf = b.timeToFullMin ? `充满需 ${Math.floor(b.timeToFullMin / 60)}:${String(b.timeToFullMin % 60).padStart(2, '0')}` : '';
  const timeLine = (tte || ttf)
    ? `<div class="kv">${tte ? `<span>${tte}</span>` : ''}${ttf ? `<span>${ttf}</span>` : ''}</div>`
    : '';
  el('battery').innerHTML = `
    <div class="row"><span class="name">${stateText}${b.powerW != null ? ` · ${(b.powerW).toFixed(1)} W` : ''}</span>
      <span class="big" style="font-size:16px">${b.percent.toFixed(0)}%</span></div>
    <div class="bar ${barClass(100 - b.percent)}"><i style="width:${Math.min(b.percent, 100)}%"></i></div>
    <div class="kv">
      <span>健康度 <b>${b.healthPercent ? b.healthPercent.toFixed(0) + '%' : '—'}</b></span>
      <span>循环 <b>${b.cycleCount ?? '—'}</b></span>
      ${b.temperature != null ? `<span>温度 <b>${b.temperature.toFixed(1)}°C</b></span>` : ''}
    </div>
    ${timeLine}`;
}

function renderCpu(c) {
  if (!c) return;
  el('cpu-hint').textContent = `${c.coreCount} 核 · ${Math.round(c.freqMhz / 100) / 10} GHz`;
  el('cpu-total').innerHTML =
    `<div class="row"><span class="name">总体使用率</span>
      <span class="spark-wrap">${sparklineSvg(cpuHistory)}<span class="big">${c.usage.toFixed(1)}%</span></span></div>
     <div class="bar ${barClass(c.usage)}"><i style="width:${Math.min(c.usage, 100)}%"></i></div>`;
  const cores = (c.cores || []).map((k) =>
    `<div class="core"><i style="height:${Math.min(k.usage, 100)}%"></i><span>${k.usage.toFixed(0)}</span></div>`
  ).join('');
  el('cpu-cores').innerHTML = cores;
  const [l1, l5, l15] = c.loadAvg || [];
  // Two fixed lines: breakdown + load. Never let content toggle wrapping.
  const splitLine = (c.user != null || c.system != null)
    ? `<div class="kv"><span>系统 <b>${(c.system ?? 0).toFixed(1)}%</b></span><span>用户 <b>${(c.user ?? 0).toFixed(1)}%</b></span><span>Nice <b>${(c.nice ?? 0).toFixed(1)}%</b></span></div>`
    : '';
  el('cpu-load').innerHTML =
    `${splitLine}<div class="kv"><span>负载 <b>${l1.toFixed(2)}</b> <b>${l5.toFixed(2)}</b> <b>${l15.toFixed(2)}</b></span></div>`;
  el('uptime').textContent = `运行 ${fmtDur(c.uptimeSec)}`;
}

function renderMemory(m) {
  if (!m) return;
  // Fixed line count: breakdown (2 lines) + optional swap line (stable in practice).
  const breakdown = m.app != null
    ? `<div class="kv"><span>App <b>${fmtBytes(m.app)}</b></span><span>联动 <b>${fmtBytes(m.wired)}</b></span><span>被压缩 <b>${fmtBytes(m.compressed)}</b></span></div>
       <div class="kv"><span>已缓存 <b>${fmtBytes(m.cached)}</b></span><span>可用 <b>${fmtBytes(m.available)}</b></span></div>`
    : `<div class="kv"><span>可用 <b>${fmtBytes(m.available)}</b></span></div>`;
  const swap = m.swapTotal > 0
    ? `<div class="kv"><span>Swap <b>${fmtBytes(m.swapUsed)} / ${fmtBytes(m.swapTotal)}</b></span></div>`
    : '';
  el('memory').innerHTML =
    `<div class="row"><span class="name">已用 / 总计</span>
      <span class="val">${fmtBytes(m.used)} <span class="val dim">/ ${fmtBytes(m.total)}</span></span></div>
     <div class="bar ${barClass(m.percent)}"><i style="width:${Math.min(m.percent, 100)}%"></i></div>
     ${breakdown}${swap}`;
}

function renderNetwork(n) {
  const list = (n && n.interfaces && n.interfaces.length) ? n.interfaces : [];
  if (!list.length) { el('network').innerHTML = '<div class="kv"><span>无活动</span></div>'; return; }
  const rows = list.slice(0, 4).map((i) => `
    <div class="row"><span class="name">${esc(i.name)}${i.primary ? ' <span class="tag">主</span>' : ''}</span>
      <span class="val"><span class="down">↓ ${fmtRate(i.rxRate)}</span> <span class="up">↑ ${fmtRate(i.txRate)}</span></span></div>
    <div class="kv"><span>累计 ↓ <b>${fmtBytes(i.rxTotal)}</b> ↑ <b>${fmtBytes(i.txTotal)}</b></span></div>
  `).join('');
  el('network').innerHTML = rows;
}

function renderDisks(disks) {
  if (!disks || !disks.length) { el('sec-disk').style.display = 'none'; return; }
  el('sec-disk').style.display = '';
  el('disks').innerHTML = disks.map((d) => `
    <div class="row"><span class="name">${esc(d.name)} · ${esc(d.mount)}</span>
      <span class="val">${fmtBytes(d.available)} <span class="val dim">可用 / ${fmtBytes(d.total)}</span></span></div>
    <div class="bar ${barClass(d.percent)}"><i style="width:${Math.min(d.percent, 100)}%"></i></div>
  `).join('');
}

function renderSensors(s) {
  if (!s || !s.available) { el('sec-sensors').style.display = 'none'; return; }
  el('sec-sensors').style.display = '';
  const t = (v) => (v == null ? '—' : `${v.toFixed(1)}°C`);
  const fans = (s.fans || []).map((f) =>
    `<span>风扇${f.id} <b>${f.rpm} RPM</b>${f.max ? `<span class="val dim"> / ${f.max}</span>` : ''}</span>`).join('');
  el('sensors').innerHTML =
    `<div class="row"><span class="name">CPU ${t(s.cpu)}</span><span class="name">GPU ${t(s.gpu)}</span><span class="name">电池 ${t(s.battery)}</span></div>
     ${fans ? `<div class="kv">${fans}</div>` : ''}`;
}

function procRow(pr, valHtml) {
  return `<div class="proc">
    <span class="pname" title="PID ${esc(pr.pid)}">${esc(pr.name)}</span>
    <span class="pval">${valHtml}</span>
    <button class="kill" data-pid="${pr.pid}" title="结束进程 ${esc(pr.pid)}">×</button>
  </div>`;
}

function renderProcesses(p, memTotal) {
  if (!p) return;
  el('proc-cpu').innerHTML = (p.byCpu || []).map((pr) =>
    procRow(pr, `${pr.cpu.toFixed(1)}%`)).join('');
  el('proc-mem').innerHTML = (p.byMem || []).map((pr) =>
    procRow(pr, `${fmtBytes(pr.mem)}${memTotal > 0 ? ` <span class="pdim">${(pr.mem / memTotal * 100).toFixed(1)}%</span>` : ''}`)).join('');
}

// kill process (event delegation, both columns)
document.getElementById('sec-processes').addEventListener('click', async (e) => {
  const btn = e.target.closest('.kill');
  if (!btn) return;
  const pid = Number(btn.dataset.pid);
  if (!pid) return;
  btn.disabled = true;
  try {
    await invoke('kill_process', { pid });
  } catch (err) {
    console.error('kill failed:', err);
    btn.disabled = false;
  }
});

// ---------- main loop ----------
async function tick() {
  try {
    const s = await invoke('get_stats');
    if (!s || !s.cpu) return;
    cpuHistory.push(s.cpu.usage);
    if (cpuHistory.length > CPU_HISTORY_MAX) cpuHistory.shift();
    renderBattery(s.battery);
    renderCpu(s.cpu);
    renderMemory(s.memory);
    renderNetwork(s.network);
    renderDisks(s.disks);
    renderSensors(s.sensors);
    renderProcesses(s.processes, s.memory ? s.memory.total : 0);
  } catch (e) {
    console.error('get_stats failed:', e);
  }
}

setInterval(tick, 1000);
tick();

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    const api = window.__TAURI__?.window || window.__TAURI__?.webviewWindow;
    const w = api?.getCurrentWindow?.() || api?.getCurrentWebviewWindow?.();
    w?.hide?.();
  }
});

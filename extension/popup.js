const DEFAULTS = {
  enabled: true,
  pageGlowEnabled: true,
  pageOpacity: 90,
  directionTop: true,
  directionLeft: true,
  hideTabOnHover: true,
  blendMode: 0,
  barOpacity: 100,
  brightness: 100,
  contrast: 100,
  saturation: 100,
  vibrance: 100,
  spread: 17,
  blur2: 30,
  frameFading: 1.5
};

const CHECKBOX_IDS = ['enabled', 'pageGlowEnabled', 'directionTop', 'directionLeft', 'hideTabOnHover'];
const SLIDER_DEFS = [
  { id: 'pageOpacity', suffix: '%' },
  { id: 'barOpacity', suffix: '%' },
  { id: 'brightness', suffix: '%' },
  { id: 'contrast', suffix: '%' },
  { id: 'saturation', suffix: '%' },
  { id: 'vibrance', suffix: '%' },
  { id: 'spread', suffix: '%' },
  { id: 'blur2', suffix: '' },
  { id: 'frameFading', suffix: '' }
];

function applyToUi(cfg) {
  for (const id of CHECKBOX_IDS) {
    document.getElementById(id).checked = Boolean(cfg[id]);
  }
  document.getElementById('blendMode').value = String(cfg.blendMode ?? 0);
  for (const { id, suffix } of SLIDER_DEFS) {
    const val = cfg[id] ?? DEFAULTS[id];
    document.getElementById(id).value = String(val);
    document.getElementById(`${id}Val`).textContent = `${val}${suffix}`;
  }
}

function savePatch(patch) {
  chrome.storage.local.set(patch);
}

function updateStatus() {
  chrome.runtime.sendMessage({ type: 'getStatus' }, (res) => {
    const badge = document.getElementById('statusBadge');
    if (chrome.runtime.lastError || !res) {
      badge.textContent = 'Offline';
      badge.className = 'badge offline';
      return;
    }
    badge.textContent = res.connected ? 'Connected' : 'App Offline';
    badge.className = `badge ${res.connected ? 'online' : 'offline'}`;
  });
}

document.addEventListener('DOMContentLoaded', () => {
  chrome.storage.local.get(DEFAULTS, applyToUi);
  updateStatus();

  for (const id of CHECKBOX_IDS) {
    document.getElementById(id).addEventListener('change', (e) => {
      savePatch({ [id]: e.target.checked });
    });
  }

  document.getElementById('blendMode').addEventListener('change', (e) => {
    savePatch({ blendMode: Number(e.target.value) });
  });

  for (const { id, suffix } of SLIDER_DEFS) {
    const input = document.getElementById(id);
    const label = document.getElementById(`${id}Val`);
    input.addEventListener('input', (e) => {
      const num = Number(e.target.value);
      label.textContent = `${num}${suffix}`;
      savePatch({ [id]: num });
    });
  }

  document.getElementById('resetBtn').addEventListener('click', () => {
    applyToUi(DEFAULTS);
    savePatch(DEFAULTS);
  });
});

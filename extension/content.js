(() => {
  const TOP_W = 32;
  const TOP_H = 4;
  const LEFT_W = 4;
  const LEFT_H = 16;

  // Low-res GPU-blurred ambient canvas dimensions (ultra-fast <0.1ms/frame)
  const GLOW_W = 64;
  const GLOW_H = 36;

  const isYouTube = /(^|\.)youtube\.com$/i.test(location.hostname);

  const topCanvas = document.createElement('canvas');
  topCanvas.width = TOP_W;
  topCanvas.height = TOP_H;
  const topCtx = topCanvas.getContext('2d', { willReadFrequently: true });

  const leftCanvas = document.createElement('canvas');
  leftCanvas.width = LEFT_W;
  leftCanvas.height = LEFT_H;
  const leftCtx = leftCanvas.getContext('2d', { willReadFrequently: true });

  // Offscreen frame buffer for smooth exponential frame fading on page glow
  const frameBuf = document.createElement('canvas');
  frameBuf.width = GLOW_W;
  frameBuf.height = GLOW_H;
  const frameBufCtx = frameBuf.getContext('2d');

  // Page glow DOM elements (lazily mounted)
  let glowLayer = null;
  let glowCanvas = null;
  let glowCtx = null;
  let pageGlowVisible = false;
  let lastFilterCss = '';
  let lastMaskCss = '';

  let port = null;
  let cfg = {
    enabled: true,
    pageGlowEnabled: true,
    pageOpacity: 90,
    directionTop: true,
    directionLeft: true,
    directionRight: true,
    brightness: 100,
    contrast: 100,
    saturation: 100,
    vibrance: 100,
    blur2: 30,
    spread: 17,
    frameFading: 0,
    framerateLimit: 60
  };

  let lastSentAt = 0;
  let lastGlowDrawAt = 0;
  let isBarActive = false;
  let rafId = null;
  const taintedVideos = new WeakSet();

  function ensureGlowLayer() {
    if (glowLayer && glowLayer.isConnected) return;
    if (!document.body) return;

    glowLayer = document.getElementById('cba-page-glow-layer');
    if (!glowLayer) {
      glowLayer = document.createElement('div');
      glowLayer.id = 'cba-page-glow-layer';
      if (!isYouTube) {
        glowLayer.classList.add('cba-overlay-mode');
      }
      glowCanvas = document.createElement('canvas');
      glowCanvas.id = 'cba-page-glow-canvas';
      glowCanvas.width = GLOW_W;
      glowCanvas.height = GLOW_H;
      glowCtx = glowCanvas.getContext('2d');
      glowLayer.appendChild(glowCanvas);
      document.body.prepend(glowLayer);
    } else {
      glowCanvas = glowLayer.querySelector('#cba-page-glow-canvas');
      glowCtx = glowCanvas ? glowCanvas.getContext('2d') : null;
    }
  }

  function isYouTubeLightMode() {
    if (!isYouTube) return false;
    return !document.documentElement.hasAttribute('dark');
  }

  function setPageGlowActive(active) {
    if (pageGlowVisible === active) return;
    pageGlowVisible = active;
    if (isYouTube) {
      document.documentElement.classList.toggle('cba-yt-ambient', active);
      if (active) {
        document.documentElement.classList.toggle('cba-yt-light', isYouTubeLightMode());
      } else {
        document.documentElement.classList.remove('cba-yt-light', 'cba-scrolled');
      }
    }
    if (glowLayer) {
      glowLayer.classList.toggle('cba-visible', active);
    }
  }

  function updateScrollState() {
    if (!isYouTube || !pageGlowVisible) return;
    document.documentElement.classList.toggle('cba-scrolled', window.scrollY > 40);
  }

  function connectPort() {
    if (port) return;
    try {
      port = chrome.runtime.connect({ name: 'ambilight-stream' });
      port.onMessage.addListener((msg) => {
        if (msg && msg.type === 'config' && msg.config) {
          cfg = { ...cfg, ...msg.config };
          if (!cfg.enabled) {
            sendBarInactive();
            setPageGlowActive(false);
          } else if (!cfg.pageGlowEnabled) {
            setPageGlowActive(false);
          }
        }
      });
      port.onDisconnect.addListener(() => {
        port = null;
        isBarActive = false;
      });
    } catch {
      port = null;
    }
  }

  function sendBarInactive() {
    if (!isBarActive) return;
    isBarActive = false;
    if (port) {
      try {
        port.postMessage({ type: 'inactive' });
      } catch {
        port = null;
      }
    }
  }

  function findPrimaryVideo() {
    const videos = document.querySelectorAll('video');
    let best = null;
    let bestArea = 0;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    for (const v of videos) {
      if (v.readyState < 2 || v.videoWidth === 0 || v.videoHeight === 0) continue;
      if (v.ended) continue;
      const isPlaying = !v.paused;
      if (!isPlaying && !isYouTube) continue;

      const r = v.getBoundingClientRect();
      if (r.width < 200 || r.height < 120) continue;
      const visW = Math.max(0, Math.min(r.right, vw) - Math.max(r.left, 0));
      const visH = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0));
      const area = visW * visH;
      if (area > bestArea) {
        bestArea = area;
        best = { video: v, rect: r, isPlaying };
      }
    }
    return best;
  }

  function sampleEdgeColors(video) {
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    const topStripH = Math.max(4, Math.round(vh * 0.12));
    const leftStripW = Math.max(4, Math.round(vw * 0.12));

    topCtx.drawImage(video, 0, 0, vw, topStripH, 0, 0, TOP_W, TOP_H);
    leftCtx.drawImage(video, 0, 0, leftStripW, vh, 0, 0, LEFT_W, LEFT_H);

    const topData = topCtx.getImageData(0, 0, TOP_W, TOP_H).data;
    const leftData = leftCtx.getImageData(0, 0, LEFT_W, LEFT_H).data;

    const topSamples = new Array(TOP_W * 3);
    for (let x = 0; x < TOP_W; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      for (let y = 0; y < TOP_H; y++) {
        const idx = (y * TOP_W + x) * 4;
        r += topData[idx];
        g += topData[idx + 1];
        b += topData[idx + 2];
      }
      topSamples[x * 3] = Math.round(r / TOP_H);
      topSamples[x * 3 + 1] = Math.round(g / TOP_H);
      topSamples[x * 3 + 2] = Math.round(b / TOP_H);
    }

    const leftSamples = new Array(LEFT_H * 3);
    for (let y = 0; y < LEFT_H; y++) {
      let r = 0;
      let g = 0;
      let b = 0;
      for (let x = 0; x < LEFT_W; x++) {
        const idx = (y * LEFT_W + x) * 4;
        r += leftData[idx];
        g += leftData[idx + 1];
        b += leftData[idx + 2];
      }
      leftSamples[y * 3] = Math.round(r / LEFT_W);
      leftSamples[y * 3 + 1] = Math.round(g / LEFT_W);
      leftSamples[y * 3 + 2] = Math.round(b / LEFT_W);
    }

    return { topSamples, leftSamples };
  }

  function renderPageGlow(video, rect, now) {
    if (!cfg.pageGlowEnabled || Number(cfg.pageOpacity) <= 0) {
      setPageGlowActive(false);
      return;
    }

    ensureGlowLayer();
    if (!glowCanvas || !glowCtx || !frameBufCtx) return;

    const dtSec = Math.min(0.2, Math.max(0.008, (now - lastGlowDrawAt) / 1000));
    lastGlowDrawAt = now;

    // Smooth exponential frame blending matching the native Chrome bar overlay
    const fading = Math.max(0, Number(cfg.frameFading) || 0);
    const tau = fading > 0.01 ? Math.max(0.08, fading * 0.35) : 0.065;
    const blendAlpha = 1 - Math.exp(-dtSec / tau);

    try {
      frameBufCtx.globalAlpha = blendAlpha;
      frameBufCtx.drawImage(video, 0, 0, GLOW_W, GLOW_H);
      frameBufCtx.globalAlpha = 1;
    } catch {
      return;
    }

    glowCtx.clearRect(0, 0, GLOW_W, GLOW_H);
    glowCtx.drawImage(frameBuf, 0, 0);

    // Compute expanded ambient box around the video rectangle
    const spreadFrac = Math.max(0.06, (Number(cfg.spread) || 17) / 100);
    const blurVal = Math.max(8, Number(cfg.blur2) || 30);
    const expandX = Math.max(rect.width * (0.12 + spreadFrac * 0.9), blurVal * 3.2);
    const expandTop = Math.max(rect.height * (0.18 + spreadFrac * 0.95), blurVal * 3.5, 160);
    const expandBottom = Math.max(rect.height * (0.16 + spreadFrac * 0.9), blurVal * 3.2);

    const padLeft = cfg.directionLeft ? expandX : 0;
    const padRight = cfg.directionRight ? expandX : 0;
    const padTop = cfg.directionTop ? expandTop : 0;
    const padBottom = expandBottom;

    const boxLeft = rect.left - padLeft;
    const boxTop = rect.top - padTop;
    const boxW = Math.max(1, rect.width + padLeft + padRight);
    const boxH = Math.max(1, rect.height + padTop + padBottom);

    glowCanvas.style.width = `${boxW}px`;
    glowCanvas.style.height = `${boxH}px`;
    glowCanvas.style.transform = `translate3d(${boxLeft}px, ${boxTop}px, 0)`;

    const lightMode = isYouTubeLightMode();
    const baseOpacity = Math.max(0, Math.min(1.5, (Number(cfg.pageOpacity) || 90) / 100));
    const effectiveOpacity = Math.min(1, baseOpacity * (lightMode ? 0.42 : 0.88));
    glowCanvas.style.opacity = String(effectiveOpacity);

    const brightness = Math.max(30, Number(cfg.brightness) || 100);
    const contrast = Math.max(50, Number(cfg.contrast) || 100);
    const sat = Math.max(
      0,
      (Number(cfg.saturation) || 100) * (0.65 + ((Number(cfg.vibrance) || 100) / 100) * 0.55)
    );
    const blurPx = Math.round(28 + blurVal * 1.45);
    const filterCss = `blur(${blurPx}px) brightness(${brightness}%) contrast(${contrast}%) saturate(${Math.round(sat)}%)`;
    if (filterCss !== lastFilterCss) {
      glowCanvas.style.filter = filterCss;
      lastFilterCss = filterCss;
    }

    // Soft feathered mask so glow never shows a hard box edge, while staying open near top edge to join Chrome's bar
    const maskCss = isYouTube
      ? 'radial-gradient(ellipse 68% 66% at 50% 44%, #000 42%, rgba(0,0,0,0.62) 66%, transparent 98%)'
      : 'radial-gradient(ellipse 66% 64% at 50% 50%, #000 40%, rgba(0,0,0,0.55) 68%, transparent 98%)';
    if (maskCss !== lastMaskCss) {
      glowCanvas.style.webkitMaskImage = maskCss;
      glowCanvas.style.maskImage = maskCss;
      lastMaskCss = maskCss;
    }

    // On generic (non-YouTube) pages, punch out the exact video rectangle so additive screen glow never washes out the video
    if (!isYouTube && glowLayer) {
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const l = Math.max(0, rect.left);
      const t = Math.max(0, rect.top);
      const r = Math.min(vw, rect.right);
      const b = Math.min(vh, rect.bottom);
      glowLayer.style.clipPath = `polygon(evenodd, 0 0, ${vw}px 0, ${vw}px ${vh}px, 0 ${vh}px, 0 0, ${l}px ${t}px, ${r}px ${t}px, ${r}px ${b}px, ${l}px ${b}px, ${l}px ${t}px)`;
    }

    setPageGlowActive(true);
    updateScrollState();
  }

  function tick(now) {
    rafId = requestAnimationFrame(tick);

    if (!cfg.enabled || document.hidden || document.fullscreenElement) {
      sendBarInactive();
      setPageGlowActive(false);
      return;
    }

    const limit = Math.max(10, Math.min(120, Number(cfg.framerateLimit) || 60));
    const minInterval = 1000 / limit;
    if (now - lastSentAt < minInterval) return;

    const primary = findPrimaryVideo();
    if (!primary) {
      sendBarInactive();
      setPageGlowActive(false);
      return;
    }

    lastSentAt = now;

    // 1. Render in-page ambient glow around the video (works even without native .exe!)
    renderPageGlow(primary.video, primary.rect, now);

    // 2. Stream edge RGB samples to Windows GPU overlay for Chrome's tab/address/bookmarks bars
    if (!primary.isPlaying || taintedVideos.has(primary.video)) {
      if (!primary.isPlaying && !isYouTube) {
        sendBarInactive();
      }
      return;
    }

    connectPort();
    if (!port) return;

    let sampled;
    try {
      sampled = sampleEdgeColors(primary.video);
    } catch {
      taintedVideos.add(primary.video);
      sendBarInactive();
      return;
    }

    const dpr = window.devicePixelRatio || 1;
    const vw = Math.max(1, window.innerWidth);
    const { rect } = primary;

    const topChromeHintPx = Math.max(0, Math.round((window.outerHeight - window.innerHeight) * dpr));
    const leftChromeHintPx = Math.max(0, Math.round((window.outerWidth - window.innerWidth) * dpr));

    isBarActive = true;
    try {
      port.postMessage({
        type: 'frame',
        active: true,
        videoLeftRatio: Math.max(0, Math.min(1, rect.left / vw)),
        videoRightRatio: Math.max(0, Math.min(1, rect.right / vw)),
        videoTopPx: rect.top * dpr,
        videoHeightPx: rect.height * dpr,
        topChromeHintPx,
        leftChromeHintPx,
        topSamples: sampled.topSamples,
        leftSamples: sampled.leftSamples
      });
    } catch {
      port = null;
      isBarActive = false;
    }
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      sendBarInactive();
      setPageGlowActive(false);
    }
  });
  document.addEventListener('fullscreenchange', () => {
    if (document.fullscreenElement) {
      sendBarInactive();
      setPageGlowActive(false);
    }
  });
  window.addEventListener('scroll', updateScrollState, { passive: true });
  window.addEventListener('beforeunload', () => {
    sendBarInactive();
    setPageGlowActive(false);
  });

  // Load initial config directly from storage so page glow works immediately even before port reply
  try {
    chrome.storage.local.get(cfg, (stored) => {
      if (!chrome.runtime.lastError && stored) {
        cfg = { ...cfg, ...stored };
      }
    });
  } catch {
    // Ignore
  }

  connectPort();
  rafId = requestAnimationFrame(tick);
  void rafId;
})();

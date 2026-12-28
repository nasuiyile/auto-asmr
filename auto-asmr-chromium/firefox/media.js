// 每个页面复用同一个音频图。关闭时把混音接回原声，再次开启时复用已连接的播放器。
(() => {
  if (globalThis.autoAsmr) return;

  const sources = new WeakSet();
  const encode = (text) => new TextEncoder().encode(text || '');
  let ctx, mix, ready, starting;
  let active = null;
  let gen = 0;

  async function init() {
    ctx = new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
    mix = ctx.createGain();
    mix.connect(ctx.destination);
    await ctx.audioWorklet.addModule(browser.runtime.getURL('worklet.js'));
    const response = await fetch(browser.runtime.getURL('asmr.wasm'));
    if (!response.ok) throw new Error('无法读取 asmr.wasm');
    return response.arrayBuffer();
  }

  function supported(media) {
    return media.currentSrc && !media.mediaKeys &&
      (media.crossOrigin !== null || new URL(media.currentSrc).origin === location.origin);
  }

  function route(media) {
    if (sources.has(media)) return true;
    try {
      ctx.createMediaElementSource(media).connect(mix);
      sources.add(media);
      return true;
    } catch (e) {
      console.warn('[auto-asmr]', e);
      return false;
    }
  }

  function onPlay(e) {
    if (e.target instanceof HTMLMediaElement && supported(e.target)) route(e.target);
  }

  function onMessage({ data }) {
    if (!active) return;
    if (data.type === 'tele') {
      const [az, el, r, act, inDb, outDb, depthCm, engineMs, mode, az2, el2, r2, act2] = data.t;
      active.tele = { az, el, r, act, inDb, outDb, depthCm, engineMs,
        duo: mode > 0, stereo: mode > 1.5, az2, el2, r2, act2 };
    } else if (data.type === 'error' || data.type === 'config-error') {
      active.error = data.detail ? new TextDecoder().decode(data.detail) : data.message;
    }
  }

  async function start() {
    const media = [...document.querySelectorAll('audio,video')].filter(supported);
    if (!media.length) throw new Error('请先播放当前网页的音视频。Firefox 只能处理同源或允许跨域访问的媒体。');
    if (!window.isSecureContext) throw new Error('处理音视频需要 HTTPS 或 localhost');
    ready ??= init().catch((e) => {
      ctx.close();
      ready = null;
      throw e;
    });
    const module = await ready;
    await ctx.resume();
    const { config } = await browser.storage.local.get('config');
    const node = new AudioWorkletNode(ctx, 'auto-asmr', {
      outputChannelCount: [2],
      channelCount: 2,
      channelCountMode: 'explicit',
      // Firefox 的内容脚本和网页分属两个全局环境，传给音频线程的选项需要先复制到网页环境。
      processorOptions: cloneInto({ module, config: encode(config), gen }, window),
    });
    active = { node, tele: null, error: '' };
    node.port.onmessage = onMessage;
    node.onprocessorerror = stop;
    let connected = false;
    for (const element of media) {
      if (route(element)) connected = true;
    }
    if (!connected) {
      stop();
      throw new Error('无法接入网页的播放器，可能已被其他音频处理器占用。');
    }
    mix.disconnect();
    mix.connect(node).connect(ctx.destination);
    document.addEventListener('playing', onPlay, true);
    return { ok: true };
  }

  function stop() {
    if (!active) return;
    document.removeEventListener('playing', onPlay, true);
    mix.disconnect();
    mix.connect(ctx.destination);
    active.node.disconnect();
    active.node.port.onmessage = null;
    active.node.port.postMessage({ type: 'free' });
    active = null;
  }

  browser.storage.onChanged.addListener((changes, area) => {
    if (area === 'local' && changes.config && active) {
      const config = encode(changes.config.newValue);
      active.node.port.postMessage(cloneInto({ type: 'config', config, gen: ++gen }, window));
    }
  });

  browser.runtime.onMessage.addListener((msg) => {
    if (msg.to !== 'media') return;
    if (msg.type === 'status') {
      return Promise.resolve(active && {
        tele: active.tele, error: active.error,
        outputMs: ((ctx.baseLatency || 0) + (ctx.outputLatency || 0)) * 1000,
      });
    }
    if (msg.type === 'stop') {
      return Promise.resolve(starting).then(() => {
        stop();
        return { ok: true };
      });
    }
    if (active) return Promise.resolve({ ok: true });
    starting ??= start().catch((e) => ({ ok: false, error: e.message })).finally(() => { starting = null; });
    return starting;
  });
  globalThis.autoAsmr = true;
})();

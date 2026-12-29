const source = (tabId, type) => browser.tabs.sendMessage(tabId, { to: 'media', type }, { frameId: 0 });

async function setRunning(tabId, on) {
  try {
    if (on) {
      await browser.scripting.executeScript({ target: { tabId }, files: ['media.js'] });
    }
    const result = await source(tabId, on ? 'start' : 'stop');
    await browser.action.setBadgeText({ tabId, text: result.ok && on ? 'ON' : '' });
    return result;
  } catch (e) {
    return { ok: false, error: e.message };
  }
}

async function status(tabId) {
  const tabs = {};
  let outputMs = 0;
  const open = await browser.tabs.query({});
  await Promise.all(open.map(async ({ id }) => {
    if (!(await browser.action.getBadgeText({ tabId: id }))) return;
    const state = await source(id, 'status').catch(() => null);
    if (state) {
      tabs[id] = state;
      if (id === tabId) outputMs = state.outputMs;
    }
  }));
  return { tabs, outputMs };
}

browser.runtime.onMessage.addListener((msg) => {
  if (msg.to !== 'bg') return;
  if (msg.type === 'status') return status(msg.tabId);
  return setRunning(msg.tabId, msg.type === 'start');
});

browser.commands.onCommand.addListener(async (command, tab) => {
  if (command !== 'toggle' || !tab) return;
  const current = await source(tab.id, 'status').catch(() => null);
  const result = await setRunning(tab.id, !current);
  if (!result.ok) console.warn('[auto-asmr]', result.error);
});

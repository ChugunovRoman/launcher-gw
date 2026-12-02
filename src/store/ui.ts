import { writable } from "svelte/store";

/** Hero art of the launcher (served by the backend via get_launcher_bg); "" — none (the view falls back). */
export const launcherBgUrl = writable<string>("");
/** The first, cached attempt is over: until then the home shows no art at all instead of flashing a fallback. */
export const launcherBgReady = writable<boolean>(false);

function persisted(key: string, init: boolean) {
  let start = init;
  try {
    const raw = localStorage.getItem(key);
    if (raw !== null) start = raw === "1";
  } catch {
    /* storage is unavailable */
  }
  const store = writable<boolean>(start);
  store.subscribe((v) => {
    try {
      localStorage.setItem(key, v ? "1" : "0");
    } catch {
      /* ignore */
    }
  });
  return store;
}

/** Sidebar collapsed to icons (64px). */
export const sidebarCollapsed = persisted("gw.ui.sidebarCollapsed", false);

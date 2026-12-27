// A disk probe must fit the 24 MiB IPC budget even with eight 2 MiB screenshots encoded as base64.
// A cache miss gets its own response so one slow host cannot hold up an entire grid.
export type MediaItem = { id: string; path: string; rev?: string; source?: string };
type FetchMedia = (version: string, items: MediaItem[], cacheOnly: boolean) => Promise<(string | null)[]>;
type Job = {
  key: string;
  version: string;
  item: MediaItem;
  promise: Promise<string | null>;
  resolve: (url: string | null) => void;
  consumers: (AbortSignal | undefined)[];
};
const PROBE_SIZE = 8;
const CONCURRENCY = 6;
const CACHE_BYTES = 32 * 1024 * 1024;
const CACHE_ENTRIES = 300;

export function createMediaLoader(fetch: FetchMedia) {
  const cache = new Map<string, string>();
  let total = 0;
  const pending = new Map<string, Job>();
  const probes = new Map<string, Job[]>();
  const downloads: Job[] = [];
  let active = 0;

  function finish(job: Job, url: string | null) {
    pending.delete(job.key);
    if (url) {
      cache.set(job.key, url);
      total += url.length;
      while (cache.size > CACHE_ENTRIES || total > CACHE_BYTES) {
        const first = cache.entries().next().value;
        if (!first) break;
        total -= first[1].length;
        cache.delete(first[0]);
      }
    }
    job.resolve(url);
  }

  function wanted(job: Job): boolean {
    if (job.consumers.some((signal) => !signal?.aborted)) return true;
    finish(job, null);
    return false;
  }

  async function download(job: Job) {
    active++;
    try {
      const [url] = await fetch(job.version, [job.item], false);
      finish(job, url ?? null);
    } catch {
      finish(job, null);
    } finally {
      active--;
      run();
    }
  }

  function run() {
    while (active < CONCURRENCY && downloads.length) {
      const job = downloads.shift()!;
      if (wanted(job)) void download(job);
    }
  }

  async function probe(version: string, jobs: Job[]) {
    const live = jobs.filter(wanted);
    if (!live.length) return;
    try {
      const urls = await fetch(version, live.map((job) => job.item), true);
      live.forEach((job, i) => {
        const url = urls[i];
        if (url) finish(job, url);
        else if (wanted(job)) downloads.push(job);
      });
      run();
    } catch {
      for (const job of live) finish(job, null);
    }
  }

  function flush() {
    const groups = [...probes];
    probes.clear();
    for (const [version, jobs] of groups) {
      for (let i = 0; i < jobs.length; i += PROBE_SIZE) void probe(version, jobs.slice(i, i + PROBE_SIZE));
    }
  }

  return (id: string, rev: string | null | undefined, path: string, version = "", source?: string, signal?: AbortSignal): Promise<string | null> => {
    if (signal?.aborted) return Promise.resolve(null);
    const key = JSON.stringify([source, source ? "" : version, id, rev, path]);
    const cached = cache.get(key);
    if (cached) {
      cache.delete(key);
      cache.set(key, cached);
      return Promise.resolve(cached);
    }
    const current = pending.get(key);
    if (current) {
      current.consumers.push(signal);
      return current.promise;
    }
    let resolve!: Job["resolve"];
    const promise = new Promise<string | null>((done) => (resolve = done));
    const job = { key, version, item: { id, rev: rev || undefined, path, source }, promise, resolve, consumers: [signal] };
    pending.set(key, job);
    if (!probes.size) queueMicrotask(flush);
    const group = probes.get(version) ?? [];
    group.push(job);
    probes.set(version, group);
    return promise;
  };
}

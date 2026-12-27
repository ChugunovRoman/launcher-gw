// node --test scripts/addon-media.test.mjs (Node 22.18+)
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import { createMediaLoader } from "../src/lib/addonMedia.ts";

const icon = "icon.webp";

test("disk hits and fast downloads are visible while the first download is pending", async () => {
  const slow = Promise.withResolvers();
  const downloads = [];
  const load = createMediaLoader(async (_, items, probe) => {
    if (probe) return items.map(({ id }) => id === "cached" ? "disk" : null);
    const [{ id }] = items;
    downloads.push(id);
    return id === "slow" ? slow.promise : ["fast"];
  });
  const first = load("slow", "r", icon);
  assert.deepEqual(await Promise.all([load("cached", "r", icon), load("fast", "r", icon)]), ["disk", "fast"]);
  assert.deepEqual(downloads, ["slow", "fast"]);
  slow.resolve(["slow"]);
  assert.equal(await first, "slow");
});

test("cache probes are bounded, downloads are independent and concurrency is capped across versions", async () => {
  let live = 0, peak = 0, largest = 0, calls = 0;
  const load = createMediaLoader(async (_, items, probe) => {
    if (probe) {
      largest = Math.max(largest, items.length);
      return items.map(() => null);
    }
    assert.equal(items.length, 1);
    calls++;
    peak = Math.max(++live, peak);
    await tick();
    live--;
    return [items[0].id];
  });
  const ids = Array.from({ length: 1000 }, (_, i) => String(i));
  assert.deepEqual(await Promise.all(ids.map((id, i) => load(id, "r", icon, String(i % 2)))), ids);
  assert.deepEqual({ peak, largest, calls }, { peak: 6, largest: 8, calls: 1000 });
});

test("a page change drops queued requests and keeps jobs that still have a consumer", async () => {
  const gate = Promise.withResolvers();
  const old = new AbortController();
  const seen = [];
  const load = createMediaLoader(async (_, items, probe) => {
    if (probe) return items.map(() => null);
    seen.push(items[0].id);
    await gate.promise;
    return [items[0].id];
  });
  const page = Array.from({ length: 50 }, (_, i) => load(String(i), "r", icon, "game", "source", old.signal));
  await tick();
  const shared = load("49", "r", icon, "game", "source");
  old.abort();
  gate.resolve();
  assert.equal(await shared, "49");
  assert.equal((await Promise.all(page)).filter(Boolean).length, 7);
  assert.deepEqual(seen, ["0", "1", "2", "3", "4", "5", "49"]);
});

test("failed downloads retry, revisions and sources stay isolated, and memory is LRU bounded", async () => {
  let n = 0;
  const load = createMediaLoader(async (_, items, probe) => {
    if (probe) return items.map(() => null);
    if (!n++) throw Error("offline");
    return [String(n)];
  });
  const get = (id, rev = "r", source = "a") => load(id, rev, icon, "game", source);
  assert.equal(await get("a"), null);
  assert.deepEqual(await Promise.all([get("a"), get("a")]), ["2", "2"]);
  assert.equal(await get("a", "new"), "3");
  assert.equal(await get("a", "r", "b"), "4");
  for (let i = 0; i < 297; i++) await get(String(i));
  assert.equal(await get("a"), "2");
  await get("extra");
  assert.equal(await get("a"), "2");
  assert.notEqual(await get("a", "new"), "3");
});

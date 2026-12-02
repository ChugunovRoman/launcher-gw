// Mock of the version media and the project news (`media.json` / `news.json` of the release index repo, stage 9).
// The image paths name the built-in art: `media/<slug>/<file>` -> `/static/ui/art/<file>`.

import * as fx from "./fixtures";
import { isEmpty, isOffline } from "./scenario";

type Loc = { ru: string; en?: string };
const pick = (t: Loc | undefined, lang: string): string | null => (t ? ((lang === "en" && t.en) || t.ru) : null);

const MEDIA: Record<string, { cover?: string; banner?: string; screenshots?: string[]; description?: Loc; tagline?: Loc }> = {
  [fx.DEV]: {
    cover: "media/global-war-dev/cover-2.jpg",
    banner: "media/global-war-dev/banner-1.jpg",
    screenshots: ["media/global-war-dev/shot-1.jpg", "media/global-war-dev/shot-2.jpg", "media/global-war-dev/shot-3.jpg", "media/global-war-dev/shot-4.jpg"],
    tagline: { ru: "Война группировок в живой Зоне", en: "A faction war in a living Zone" },
    description: {
      ru: "## Global War Dev\n\nРабочая ветка мода: свежие патчи выходят сюда первыми.\n\n- динамическая война группировок;\n- аддоны и слоты;\n- новые квесты каждую неделю.",
      en: "## Global War Dev\n\nThe working branch of the mod: new patches land here first.\n\n- a dynamic faction war;\n- addons and slots;\n- new quests every week.",
    },
  },
  [fx.HARDCORE]: {
    cover: "media/gw-hardcore/cover-5.jpg",
    tagline: { ru: "Без сохранений и без пощады" },
  },
};

const NEWS = [
  {
    id: "2026-11-20-testers",
    date: "2026-11-20",
    pinned: true,
    title: { ru: "Открыт набор тестеров 0.6", en: "Testers wanted for 0.6" },
    summary: { ru: "Ищем игроков для закрытого теста новой войны группировок", en: "We are looking for players for a closed test of the new faction war" },
    body: { ru: "Заявки принимаем в Discord до конца месяца.\n\n**Что нужно:** 10–15 часов в неделю и подробные отчёты.", en: "Apply in Discord until the end of the month." },
    image: "news/2026-11-20-testers/news-1.jpg",
    link: "https://discord.gg/example",
    versions: [] as string[],
  },
  {
    id: "2026-11-02-devlog12",
    date: "2026-11-02",
    pinned: false,
    title: { ru: "Дневник разработки №12", en: "Dev diary #12" },
    summary: { ru: "Новая система войны группировок: как отряды делят территорию", en: "The new faction war: how squads split the land" },
    body: { ru: "Отряды теперь планируют наступление на несколько точек сразу." },
    image: "news/2026-11-02-devlog12/news-2.jpg",
    link: null,
    versions: [] as string[],
  },
  {
    id: "2026-10-14-devlog11",
    date: "2026-10-14",
    pinned: false,
    title: { ru: "Дневник разработки №11", en: "Dev diary #11" },
    summary: { ru: "Аддоны, слоты и слияние файлов: что изменилось в лаунчере", en: "Addons, slots and file merging in the launcher" },
    body: null as Loc | null,
    image: "news/2026-10-14-devlog11/news-3.jpg",
    link: null,
    versions: [fx.DEV],
  },
];

let seen: string[] = [];

export const mediaHandlers: Record<string, (args: any) => unknown> = {
  get_news_seen: () => [...seen],
  mark_news_seen: ({ ids }: { ids?: string[] }) => {
    for (const id of ids ?? []) if (!seen.includes(id)) seen.push(id);
    return [...seen];
  },
  get_version_media: ({ lang }: { lang?: string }) => {
    if (isOffline || isEmpty) return {};
    const l = lang ?? "ru";
    return Object.fromEntries(
      Object.entries(MEDIA).map(([name, m]) => [
        name,
        {
          cover: m.cover ?? null,
          banner: m.banner ?? null,
          screenshots: m.screenshots ?? [],
          description: pick(m.description, l),
          tagline: pick(m.tagline, l),
        },
      ]),
    );
  },
  get_news: ({ lang }: { lang?: string }) => {
    if (isOffline) return [];
    const l = lang ?? "ru";
    return NEWS.map((n) => ({
      id: n.id,
      date: n.date,
      pinned: n.pinned,
      title: pick(n.title, l),
      summary: pick(n.summary, l),
      body: pick(n.body ?? undefined, l),
      image: n.image,
      link: n.link,
      versions: n.versions,
    }));
  },
  get_index_image: ({ path }: { path: string }) => {
    const file = String(path).split("/").pop() ?? "";
    if (!/^[a-z]+-\d\.jpg$/.test(file)) throw new Error(`mock: no image for ${path}`);
    return `/static/ui/art/${file}`;
  },
  get_index_media_raw: () => [
    { schema: 1, updated_at: "2026-11-20T12:00:00Z", versions: MEDIA },
    { schema: 1, updated_at: "2026-11-20T12:00:00Z", items: NEWS },
  ],
};

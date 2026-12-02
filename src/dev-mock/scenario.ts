// The scenario of the dev mock: `?scenario=default|clean|empty|offline|downloading`, `?view=<currentView>`,
// `?restartDialog=1` (the "launcher updated, restart?" dialog), `?lang=en`.

export type Scenario = "default" | "clean" | "empty" | "offline" | "downloading";

const SCENARIOS: Scenario[] = ["default", "clean", "empty", "offline", "downloading"];

const params = new URLSearchParams(window.location.search);
const raw = (params.get("scenario") ?? "default").toLowerCase();

export const scenario: Scenario = (SCENARIOS as string[]).includes(raw) ? (raw as Scenario) : "default";
if (!(SCENARIOS as string[]).includes(raw)) console.warn(`[mock] unknown scenario '${raw}', using 'default'`);

export const startView: string | null = params.get("view");
/** `?params={"id":"gwd_quests"}`: the route params of `?view` (detail pages). A bad JSON is ignored. */
export const startParams: Record<string, unknown> = (() => {
  try {
    const parsed = JSON.parse(params.get("params") ?? "{}");
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    console.warn("[mock] ?params is not JSON, ignored");
    return {};
  }
})();
export const restartDialog = params.get("restartDialog") === "1";
export const mockLang: string = params.get("lang") === "en" ? "en" : "ru";

/** Problems to show: patches, a downloaded launcher, a plugin waiting for consent. */
export const withProblems = scenario === "default" || scenario === "downloading";
export const isOffline = scenario === "offline";
export const isEmpty = scenario === "empty";

const w = window as any;
w.__mock = w.__mock ?? {};
w.__mock.scenario = scenario;

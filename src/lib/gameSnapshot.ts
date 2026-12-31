// Same tag grammar as the game and Pack's validate_tag. A patch name is
// converted to a tag exactly as it is for the release provider.
export function gameTag(name: string): string {
  const tag = name.trim().replace(/\s+/g, "-");
  const parts = /^[vV]?(\d+(?:\.\d+)*)(?:-([A-Za-z0-9.]+))?$/.exec(tag);
  if (!parts || tag.length > 64 || tag.includes("..") || tag.endsWith(".")) return "";
  const patch = /^patch(\d+)$/i.exec(parts[2] ?? "");
  if (patch && Number(patch[1]) > 4294967295) return "";
  return parts[1].split(".").every((n) => Number(n) <= 4294967295) ? tag : "";
}

export function isDevChannel(name: string): boolean {
  return name.trim().replace(/\s+/g, "-").toLowerCase() === "global-war-dev";
}

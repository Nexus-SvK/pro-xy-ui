import type {ProxyConfig} from "./protocol";

export const APP_TITLE = "PRO-XY UI";

/** Names of the URL replace rules that are switched on. */
export function activeReplaces(config: ProxyConfig | null | undefined): string[] {
  const section = config?.["pro-xy-url-replace"];
  if (!section || section.disabled) {
    return [];
  }
  return (section.replaces ?? []).filter((r) => r && !r.disabled).map((r) => r.name || r.pattern || "unnamed");
}

/** "PRO-XY UI (a, b)" while URL replaces are active, as the legacy app showed. */
export function titleFor(config: ProxyConfig | null | undefined): string {
  const names = activeReplaces(config);
  return names.length ? `${APP_TITLE} (${names.join(", ")})` : APP_TITLE;
}

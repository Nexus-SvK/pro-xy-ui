// What each config list shows and how its items are edited.

import {AUTO_RESPONDER, DELAY, URL_REPLACE, regexError, type Item, type SectionSpec} from "./sections";

export type FieldKind = "text" | "regex" | "number" | "method" | "headers" | "file";

export interface Field {
  key: string;
  label: string;
  kind: FieldKind;
  placeholder?: string;
  help?: string;
  required?: boolean;
}

export interface Column {
  label: string;
  value: (item: Item) => string;
  title?: (item: Item) => string;
  mono?: boolean;
}

export interface ListSchema {
  spec: SectionSpec;
  /** Shown next to each item's switch. */
  label: (item: Item) => string;
  columns: Column[];
  fields: Field[];
  blank: () => Item;
  /** Order matters for this list (first match wins, or applied in order). */
  ordered: boolean;
  orderNote: string;
}

const str = (v: unknown) => (v === undefined || v === null ? "" : String(v));
const short = (s: string, n = 80) => (s.length > n ? `${s.slice(0, n - 2)}…` : s);

export const URL_REPLACE_LIST: ListSchema = {
  spec: URL_REPLACE,
  label: (i) => str(i.name) || str(i.pattern),
  columns: [
    {label: "Pattern", value: (i) => str(i.pattern), mono: true},
    {label: "Replacement", value: (i) => str(i.replacement), mono: true},
  ],
  fields: [
    {key: "name", label: "Name", kind: "text", placeholder: "dev-server", help: "Shown in the window title while active."},
    {key: "pattern", label: "Pattern", kind: "regex", required: true, placeholder: "//localhost:3000/", help: "Regular expression matched against the request URL."},
    {key: "replacement", label: "Replacement", kind: "text", placeholder: "//dev.example.com/", help: "May use groups: $1, $2…"},
  ],
  blank: () => ({name: "", pattern: "", replacement: "", disabled: false}),
  ordered: true,
  orderNote: "Replaces apply in order, each to the result of the one before.",
};

export const DELAY_LIST: ListSchema = {
  spec: DELAY,
  label: (i) => str(i.urlPattern),
  columns: [{label: "Delay", value: (i) => `${str(i.delay)} ms`}],
  fields: [
    {key: "urlPattern", label: "URL pattern", kind: "regex", required: true, placeholder: ".*", help: "Regular expression matched against the request URL (after URL replace)."},
    {key: "delay", label: "Delay (ms)", kind: "number", required: true, placeholder: "2000", help: "When several rules match, their delays add up."},
  ],
  blank: () => ({urlPattern: "", delay: 1000, disabled: false}),
  ordered: false,
  orderNote: "",
};

export const AUTO_RESPONDER_LIST: ListSchema = {
  spec: AUTO_RESPONDER,
  label: (i) => short(str(i.urlPattern)),
  columns: [
    {label: "Target", value: (i) => str(i.target), mono: true},
    {label: "Method", value: (i) => str(i.method) || "any"},
    {label: "Status", value: (i) => str(i.status) || "200"},
    {
      label: "Headers",
      value: (i) => (i.headers && typeof i.headers === "object" ? `${Object.keys(i.headers).length} headers` : ""),
      title: (i) => (i.headers ? JSON.stringify(i.headers, null, 2) : ""),
    },
  ],
  fields: [
    {key: "urlPattern", label: "URL pattern", kind: "regex", required: true, placeholder: "^https://api\\.example\\.com/users$", help: "Regular expression matched against the request URL."},
    {key: "method", label: "Method", kind: "method", placeholder: "any", help: "Empty matches any method."},
    {key: "status", label: "Status", kind: "number", placeholder: "200"},
    {key: "target", label: "Response file", kind: "file", required: true, placeholder: "users.json", help: "Absolute path, or relative to ~/.auto-respond."},
    {key: "headers", label: "Headers (JSON)", kind: "headers", placeholder: '{"content-type": "application/json"}'},
  ],
  blank: () => ({urlPattern: "", method: "", status: 200, target: "", disabled: false}),
  ordered: true,
  orderNote: "The first matching response wins.",
};

export type FormValues = Record<string, string>;

export function toForm(item: Item, schema: ListSchema): FormValues {
  const values: FormValues = {};
  for (const f of schema.fields) {
    const v = item[f.key];
    values[f.key] = f.kind === "headers" ? (v && typeof v === "object" ? JSON.stringify(v, null, 2) : "") : str(v);
  }
  return values;
}

/** Turns form values into an item, keeping keys the form doesn't edit (like "contentType"). */
export function fromForm(values: FormValues, schema: ListSchema, original: Item): {item: Item; errors: Record<string, string>} {
  const item: Item = {...original};
  const errors: Record<string, string> = {};
  for (const f of schema.fields) {
    const raw = (values[f.key] ?? "").trim();
    if (!raw) {
      if (f.required) {
        errors[f.key] = "Required";
      }
      delete item[f.key];
      continue;
    }
    switch (f.kind) {
      case "regex": {
        const err = regexError(raw);
        if (err) errors[f.key] = err;
        item[f.key] = raw;
        break;
      }
      case "number": {
        const n = Number(raw);
        if (!Number.isFinite(n) || n < 0 || !Number.isInteger(n)) errors[f.key] = "A whole number, 0 or more";
        else item[f.key] = n;
        break;
      }
      case "method":
        item[f.key] = raw.toUpperCase();
        break;
      case "headers": {
        try {
          const parsed = JSON.parse(raw);
          if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
            errors[f.key] = 'A JSON object, like {"content-type": "text/plain"}';
          } else {
            item[f.key] = parsed;
          }
        } catch (e) {
          errors[f.key] = `Invalid JSON: ${e instanceof Error ? e.message : e}`;
        }
        break;
      }
      default:
        // Patterns and replacements are kept exactly as typed (spaces may matter).
        item[f.key] = values[f.key];
    }
  }
  if (item.disabled === undefined) {
    item.disabled = false;
  }
  return {item, errors};
}

// Turning captured body bytes into text to show: gunzip, charset, JSON formatting.
// Runs in a worker for large bodies (decode.worker.ts) and inline in tests.

export interface DecodeInput {
  bytes: Uint8Array;
  /** Media type without parameters ("application/json"). */
  mediaType: string;
  charset?: string;
  /** content-encoding header ("gzip", "br", ...). */
  encoding?: string;
  /** Max characters of text to keep. */
  maxChars: number;
  /** The bytes are only the start of the body (cut by the app or the proxy). */
  partial: boolean;
}

export interface Decoded {
  /** Text to show; null for binary bodies. */
  text: string | null;
  /** Notes shown above the body, like the legacy app's "[GZIP decoded]". */
  flags: string[];
  /** Size after decompression. */
  decodedBytes: number;
}

const BINARY_TYPES = /^(image|audio|video|font)\/|^application\/(octet-stream|pdf|zip|gzip|x-tar|x-7z-compressed|wasm|x-protobuf|protobuf|vnd\.)/;
const TEXTUAL_VND = /\+(json|xml)$|^application\/vnd\..*(json|xml|text)/;

export function isJsonType(mediaType: string): boolean {
  return mediaType === "application/json" || mediaType.endsWith("+json") || mediaType === "text/json";
}

/** JSON with object keys sorted and two-space indent, like the legacy app (json-stable-stringify). */
export function stableStringify(value: unknown): string {
  return JSON.stringify(sortKeys(value), null, 2);
}

function sortKeys(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(sortKeys);
  }
  if (value && typeof value === "object") {
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(value).sort()) {
      sorted[key] = sortKeys((value as Record<string, unknown>)[key]);
    }
    return sorted;
  }
  return value;
}

const DECOMPRESS: Record<string, CompressionFormat> = {gzip: "gzip", "x-gzip": "gzip", deflate: "deflate"};

/** Decompresses as far as the data allows: a cut-off stream still yields its start. */
async function decompress(bytes: Uint8Array, format: CompressionFormat, limit: number): Promise<{data: Uint8Array; complete: boolean}> {
  const stream = new Blob([bytes as BlobPart]).stream().pipeThrough(new DecompressionStream(format));
  const reader = stream.getReader();
  const parts: Uint8Array[] = [];
  let size = 0;
  let complete = true;
  try {
    for (;;) {
      const {done, value} = await reader.read();
      if (done) {
        break;
      }
      parts.push(value);
      size += value.byteLength;
      if (size >= limit) {
        complete = false;
        void reader.cancel().catch(() => {});
        break;
      }
    }
  } catch {
    complete = false;
  }
  const data = new Uint8Array(size);
  let offset = 0;
  for (const part of parts) {
    data.set(part, offset);
    offset += part.byteLength;
  }
  return {data, complete};
}

function looksBinary(bytes: Uint8Array): boolean {
  const n = Math.min(bytes.length, 1024);
  for (let i = 0; i < n; i++) {
    if (bytes[i] === 0) {
      return true;
    }
  }
  return false;
}

function textDecoder(charset: string | undefined): TextDecoder {
  try {
    return new TextDecoder(charset || "utf-8");
  } catch {
    return new TextDecoder("utf-8");
  }
}

export async function decodeBody(input: DecodeInput): Promise<Decoded> {
  const flags: string[] = [];
  let bytes = input.bytes;
  let partial = input.partial;
  const encoding = (input.encoding ?? "").trim().toLowerCase();

  if (bytes.length && encoding && encoding !== "identity") {
    const format = DECOMPRESS[encoding];
    if (format && typeof DecompressionStream === "undefined") {
      flags.push(`[${encoding} not decoded: this system's WebKit can't decompress]`);
      return {text: null, flags: [...flags, `[binary, ${bytes.length} bytes]`], decodedBytes: bytes.length};
    }
    if (!format) {
      flags.push(`[${encoding} not decoded]`);
      return {text: null, flags: [...flags, `[binary, ${bytes.length} bytes]`], decodedBytes: bytes.length};
    }
    // Decompress up to ~4 bytes per character kept: enough for the text limit in any charset.
    const {data, complete} = await decompress(bytes, format, input.maxChars * 4);
    if (!data.length && !complete) {
      flags.push(`[${encoding.toUpperCase()} could not be decoded]`);
      return {text: null, flags: [...flags, `[binary, ${bytes.length} bytes]`], decodedBytes: bytes.length};
    }
    flags.push(complete ? `[${encoding.toUpperCase()} decoded]` : `[${encoding.toUpperCase()} partly decoded]`);
    partial ||= !complete;
    bytes = data;
  }

  const type = input.mediaType;
  if (bytes.length && ((BINARY_TYPES.test(type) && !TEXTUAL_VND.test(type)) || looksBinary(bytes))) {
    flags.push(`[binary, ${bytes.length} bytes]`);
    return {text: null, flags, decodedBytes: bytes.length};
  }

  let text = textDecoder(input.charset).decode(bytes);
  if (text && isJsonType(type)) {
    if (partial) {
      flags.push("[JSON not formatted: body incomplete]");
    } else {
      try {
        text = stableStringify(JSON.parse(text));
        flags.push("[JSON formatted & sorted]");
      } catch {
        flags.push("[UNPARSABLE JSON]");
      }
    }
  }
  if (text.length > input.maxChars) {
    text = text.slice(0, input.maxChars);
    flags.push(`[text cut at ${input.maxChars.toLocaleString("en")} characters]`);
  }
  return {text, flags, decodedBytes: bytes.length};
}

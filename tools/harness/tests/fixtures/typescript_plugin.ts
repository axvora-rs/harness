/**
 * Reference AXVORA stdio plugin (TypeScript/Node): capability negotiation.
 *
 * Reads newline-delimited JSON-RPC 2.0 requests on stdin and writes one
 * response line per request on stdout. Implements method
 * `axvora.negotiate` with the same semantics (and error codes) as the
 * Python reference plugin and the Rust fixture in
 * `axvora_harness::contracts`: -32001 unsupported version, -32002 missing
 * capabilities, -32600 invalid request, -32601 unknown method,
 * -32700 parse error. Exits on EOF. Uses only erasable TypeScript syntax
 * so Node >= 23 runs it directly via type stripping (no build step).
 */
import { createInterface } from "node:readline";

const SUPPORTED_VERSION = 1;

interface JsonRpcRequest {
  jsonrpc?: unknown;
  id?: unknown;
  method?: unknown;
  params?: {
    manifest?: { contract_version?: unknown; capabilities?: unknown };
    required?: unknown;
  };
}

type JsonValue = unknown;

function errorResponse(id: JsonValue, code: number, message: string): JsonValue {
  return { jsonrpc: "2.0", id, error: { code, message } };
}

function handle(request: JsonRpcRequest): JsonValue {
  const id = request.id ?? null;
  if (request.jsonrpc !== "2.0") {
    return errorResponse(id, -32600, "missing or invalid jsonrpc version");
  }
  if (request.method !== "axvora.negotiate") {
    return errorResponse(id, -32601, "method not found");
  }
  const manifest = request.params?.manifest;
  if (!manifest || manifest.contract_version !== SUPPORTED_VERSION) {
    return errorResponse(id, -32001, "unsupported contract version");
  }
  const advertised = new Set<string>(
    Array.isArray(manifest.capabilities)
      ? manifest.capabilities.filter((c): c is string => typeof c === "string")
      : [],
  );
  const required: string[] = Array.isArray(request.params?.required)
    ? request.params.required.filter((c): c is string => typeof c === "string")
    : [];
  const missing = required.filter((c) => !advertised.has(c)).sort();
  if (missing.length > 0) {
    return errorResponse(id, -32002, `missing capabilities: ${missing.join(",")}`);
  }
  return {
    jsonrpc: "2.0",
    id,
    result: {
      contract_version: SUPPORTED_VERSION,
      negotiated: [...new Set(required)].sort(),
    },
  };
}

const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", (line: string) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let response: JsonValue;
  try {
    response = handle(JSON.parse(trimmed) as JsonRpcRequest);
  } catch {
    response = errorResponse(null, -32700, "parse error");
  }
  process.stdout.write(JSON.stringify(response) + "\n");
});

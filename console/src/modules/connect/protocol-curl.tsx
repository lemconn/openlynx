import type { ReactNode } from "react";
import type { ApiId } from "@/shared/api";

export type GatewayProtocol = ApiId | "mcp";

export function renderProtocolCurl(
  protocol: GatewayProtocol,
  origin: string,
  targetName: string,
): { endpoint: string; text: string; node: ReactNode } {
  const key = "$OPENLYNX_CLIENT_KEY";
  if (protocol === "mcp") {
    const endpoint = `${origin}/mcp/${targetName}`;
    const payload = `{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"openlynx-client","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}}}`;
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -H "Accept: application/json, text/event-stream" \\\n  -H "MCP-Protocol-Version: 2026-07-28" \\\n  -H "Mcp-Method: tools/list" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Accept: application/json, text/event-stream"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"MCP-Protocol-Version: 2026-07-28"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Mcp-Method: tools/list"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "messages") {
    const endpoint = `${origin}/v1/messages`;
    const payload = `{"model": "${targetName}", "max_tokens": 1024, "messages": [{"role": "user", "content": "Hello"}]}`;
    const text = `curl ${endpoint} \\\n  -H "x-api-key: ${key}" \\\n  -H "anthropic-version: 2023-06-01" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"x-api-key: <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"anthropic-version: 2023-06-01"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "responses") {
    const endpoint = `${origin}/v1/responses`;
    const payload = `{"model": "${targetName}", "input": "Hello"}`;
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "generate-content") {
    const endpoint = `${origin}/v1beta/models/${targetName}:generateContent`;
    const payload = `{"contents": [{"parts": [{"text": "Hello"}]}]}`;
    const text = `curl ${endpoint} \\\n  -H "x-goog-api-key: ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"x-goog-api-key: <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "interactions") {
    const endpoint = `${origin}/v1beta/interactions`;
    const payload = `{"model": "${targetName}", "input": "Hello"}`;
    const text = `curl ${endpoint} \\\n  -H "x-goog-api-key: ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"x-goog-api-key: <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "embeddings") {
    const endpoint = `${origin}/v1/embeddings`;
    const payload = `{"model": "${targetName}", "input": "Hello"}`;
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "embed-content") {
    const endpoint = `${origin}/v1beta/models/${targetName}:embedContent`;
    const payload = `{"content": {"parts": [{"text": "Hello"}]}}`;
    const text = `curl ${endpoint} \\\n  -H "x-goog-api-key: ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"x-goog-api-key: <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "systemone") {
    const endpoint = `${origin}/v1/systemone`;
    const payload = `{"model": "${targetName}", "state": "Hello", "questions": {"ok": {"type": "noul", "instructions": "Is this valid?"}}}`;
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "decisions") {
    const endpoint = `${origin}/v1/decisions`;
    const payload = `{"model": "${targetName}", "state": "Hello", "questions": {"ok": {"type": "noul", "instructions": "Is this valid?"}}}`;
    const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (protocol === "gemini-decisions") {
    const endpoint = `${origin}/v1beta/decisions`;
    const payload = `{"model": "${targetName}", "state": "Hello", "questions": {"ok": {"type": "noul", "instructions": "Is this valid?"}}}`;
    const text = `curl ${endpoint} \\\n  -H "x-goog-api-key: ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      endpoint,
      text,
      node: (
        <>
          <span className="t-f">curl</span> {endpoint} \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"x-goog-api-key: <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  const endpoint = `${origin}/v1/chat/completions`;
  const payload = `{"model": "${targetName}", "messages": [{"role": "user", "content": "Hello"}]}`;
  const text = `curl ${endpoint} \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
  return {
    endpoint,
    text,
    node: (
      <>
        <span className="t-f">curl</span> {endpoint} \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
        {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
      </>
    ),
  };
}

#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readdir, readFile, unlink, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..");
const PROVIDERS_DIR = join(ROOT, "crates/openlynx-provider/src/providers");
const ICONS_DIR = join(ROOT, "console/src/assets/icons");
const MODELS_DEV_PROVIDER_URL = "https://models.dev/experimental/v2.0/providers";
const MODELS_DEV_LOGO_URL = "https://models.dev/logos";

const API_META = {
  "chat-completions": { variant: "Api::ChatCompletions", suffix: "/chat/completions", workload: "chat" },
  responses: { variant: "Api::Responses", suffix: "/responses", workload: "chat" },
  messages: { variant: "Api::Messages", suffix: "/messages", workload: "chat" },
  "generate-content": {
    variant: "Api::GenerateContent",
    suffix: "/models/{model}:generateContent",
    workload: "chat",
  },
  interactions: { variant: "Api::Interactions", suffix: "/interactions", workload: "chat" },
  embeddings: { variant: "Api::Embeddings", suffix: "/embeddings", workload: "embedding" },
  "embed-content": {
    variant: "Api::EmbedContent",
    suffix: "/models/{model}:embedContent",
    workload: "embedding",
  },
  systemone: { variant: "Api::SystemOne", suffix: "/systemone", workload: "decision" },
  decisions: { variant: "Api::Decisions", suffix: "/decisions", workload: "decision" },
  "gemini-decisions": {
    variant: "Api::GeminiDecisions",
    suffix: "/decisions",
    workload: "decision",
  },
};

const CHAT_TIEBREAK = ["interactions", "generate-content", "responses", "messages", "chat-completions"];
const EMBEDDING_TIEBREAK = ["embed-content", "embeddings"];
const DECISION_TIEBREAK = ["systemone", "decisions", "gemini-decisions"];
const MAX_RESOURCE_ID_BYTES = 2048;
const FEATURED_PROVIDERS = new Set(["anthropic", "deepseek", "google", "openai"]);
const NAME_OVERRIDES = { xai: "xAI" };
const CLOUD_PROVIDER_OVERRIDES = {
  azure: {
    name: "Azure AI Foundry",
    endpointMode: "EndpointMode::Required",
    baseUrlPlaceholder: "https://<resource>.services.ai.azure.com",
    doc: "https://learn.microsoft.com/en-us/azure/ai-foundry/",
    keyEnv: "AZURE_API_KEY",
    endpoints: [
      { api: "chat-completions", url: "/openai/v1/chat/completions" },
      { api: "responses", url: "/openai/v1/responses" },
      { api: "messages", url: "/anthropic/v1/messages" },
      { api: "embeddings", url: "/openai/v1/embeddings" },
    ],
  },
  "google-vertex": {
    name: "Google Vertex AI",
    endpointMode: "EndpointMode::Optional",
    baseUrlPlaceholder:
      "https://<location>-aiplatform.googleapis.com/v1/projects/<project>/locations/<location>",
    doc: "https://cloud.google.com/vertex-ai/generative-ai/docs/models",
    keyEnv: "GOOGLE_CLOUD_API_KEY",
    endpoints: [
      {
        api: "generate-content",
        url: "https://aiplatform.googleapis.com/v1/publishers/google/models/{model}:generateContent",
      },
      {
        api: "embed-content",
        url: "https://aiplatform.googleapis.com/v1/publishers/google/models/{model}:embedContent",
      },
    ],
  },
  "amazon-bedrock": {
    name: "Amazon Bedrock",
    endpointMode: "EndpointMode::Optional",
    baseUrlPlaceholder: "https://bedrock-runtime.<region>.amazonaws.com",
    doc: "https://docs.aws.amazon.com/bedrock/latest/userguide/models-supported.html",
    keyEnv: "AWS_BEARER_TOKEN_BEDROCK",
    endpoints: [
      {
        api: "chat-completions",
        url: "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1/chat/completions",
      },
      {
        api: "responses",
        url: "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1/responses",
      },
      {
        api: "messages",
        url: "https://bedrock-runtime.us-east-1.amazonaws.com/anthropic/v1/messages",
      },
    ],
  },
};

function usage() {
  console.error(
    "Usage:\n" +
      "  node scripts/provider.mjs <provider-id> [more-ids...]\n" +
      "  node scripts/provider.mjs --all\n" +
      "  node scripts/provider.mjs --remove <provider-id> [more-ids...] [--with-logo]",
  );
  process.exit(1);
}

function parseArgs(argv) {
  const ids = [];
  let all = false;
  let fromDir = null;
  let skipLogo = false;
  let remove = false;
  let withLogo = false;

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--all") {
      all = true;
    } else if (arg === "--skip-logo") {
      skipLogo = true;
    } else if (arg === "--remove") {
      remove = true;
    } else if (arg === "--with-logo") {
      withLogo = true;
    } else if (arg === "--from-dir") {
      fromDir = argv[++i] ?? usage();
    } else if (arg.startsWith("-")) {
      usage();
    } else {
      ids.push(arg.trim());
    }
  }
  if (remove && (all || fromDir !== null || skipLogo)) usage();
  if (withLogo && !remove) usage();
  return { ids, all, fromDir, skipLogo, remove, withLogo };
}

function moduleNameFor(id) {
  let name = id.replace(/[^a-zA-Z0-9_]/g, "_");
  if (/^[0-9]/.test(name)) name = "p_" + name;
  return name;
}

function formatRustF64(value) {
  return Number.isInteger(value) ? `${value}.0` : String(value);
}

function parseModelCost(raw) {
  if (!raw || typeof raw !== "object") return null;
  const finiteNonNeg = (v) =>
    typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : null;

  if (raw.text && typeof raw.text === "object") {
    const input = finiteNonNeg(raw.text.input?.price ?? raw.text.input);
    if (input === null) return null;
    const output = finiteNonNeg(raw.text.output?.price ?? raw.text.output) ?? 0;
    const cacheRead = finiteNonNeg(
      raw.text.input?.cache?.read?.price ?? raw.text.input?.cache?.read,
    );
    const cw = raw.text.input?.cache?.write;
    const cacheWrite = finiteNonNeg(cw?.["5m"] ?? cw?.price ?? cw?.["1h"] ?? cw);
    return { input, output, cacheRead, cacheWrite };
  }

  const input = finiteNonNeg(raw.input);
  const output = finiteNonNeg(raw.output);
  if (input === null || output === null) return null;
  return {
    input,
    output,
    cacheRead: finiteNonNeg(raw.cache_read),
    cacheWrite: finiteNonNeg(raw.cache_write),
  };
}

function escapeRustStr(value) {
  return JSON.stringify(value);
}

function validGeminiModel(model) {
  const trimmed = model.startsWith("models/") ? model.slice("models/".length) : model;
  return (
    trimmed !== "" &&
    trimmed !== "." &&
    trimmed !== ".." &&
    /^[A-Za-z0-9._-]+$/.test(trimmed)
  );
}

function acceptsCatalogModel(providerId, modelId) {
  if (!modelId || modelId.trim() !== modelId) return false;
  if (/[\x00-\x1f\x7f]/.test(modelId)) return false;
  if (Buffer.byteLength(`${providerId}/${modelId}`, "utf8") > MAX_RESOURCE_ID_BYTES) return false;
  if ((providerId === "google" || providerId === "google-vertex") && !validGeminiModel(modelId))
    return false;
  return true;
}

async function fetchProviderJson(id, fromDir) {
  if (fromDir) {
    for (const candidate of [`models-dev-${id}.json`, `${id}.json`]) {
      const path = join(fromDir, candidate);
      if (existsSync(path)) {
        return JSON.parse(await readFile(path, "utf8"));
      }
    }
  }
  const url = `${MODELS_DEV_PROVIDER_URL}/${encodeURIComponent(id)}.json`;
  const response = await fetch(url, { headers: { Accept: "application/json" } });
  if (!response.ok) {
    throw new Error(`Failed to fetch ${url}: HTTP ${response.status}`);
  }
  return response.json();
}

async function fetchLogo(id) {
  const url = `${MODELS_DEV_LOGO_URL}/${encodeURIComponent(id)}.svg`;
  const response = await fetch(url);
  if (response.status === 404) {
    console.warn(`  logo: ${url} returned 404, skipping`);
    return;
  }
  if (!response.ok) {
    console.warn(`  logo: ${url} returned HTTP ${response.status}, skipping`);
    return;
  }
  const svg = await response.text();
  if (!/<svg\b/i.test(svg)) {
    console.warn(`  logo: ${url} did not return valid SVG, skipping`);
    return;
  }
  await mkdir(ICONS_DIR, { recursive: true });
  const target = join(ICONS_DIR, `${id}.svg`);
  await writeFile(target, svg.endsWith("\n") ? svg : svg + "\n", "utf8");
  console.log(`  logo: saved ${target}`);
}

function buildProviderData(data) {
  const id = data.id;
  if (!id || typeof id !== "string") {
    throw new Error("Provider JSON is missing string field `id`");
  }
  const override = CLOUD_PROVIDER_OVERRIDES[id];
  const rawName = typeof data.name === "string" && data.name.trim() ? data.name.trim() : id;
  const name = override?.name ?? NAME_OVERRIDES[id] ?? rawName;
  const featured = FEATURED_PROVIDERS.has(id);
  const endpointMode = override?.endpointMode ?? "EndpointMode::Fixed";
  const baseUrlPlaceholder = override?.baseUrlPlaceholder ?? null;
  const doc =
    override?.doc ?? (typeof data.doc === "string" && data.doc.trim() ? data.doc.trim() : null);
  const keyEnv =
    override?.keyEnv ??
    (Array.isArray(data.env) && typeof data.env[0] === "string" && data.env[0].trim()
      ? data.env[0].trim()
      : null);

  const rawModels = Object.values(data.models ?? {});
  const recommendedCounts = new Map();
  const apiBases = new Map();
  const models = [];

  for (const model of rawModels) {
    if (model.status === "deprecated") continue;
    if (model.type !== "chat" && model.type !== "embedding" && model.type !== "decision") continue;
    if (
      model.family === "gemini-deep-research" ||
      model.id.startsWith("deep-research-") ||
      model.id.startsWith("antigravity-")
    ) {
      continue;
    }
    const apiMap = model.api ?? {};
    const supportedApis = Object.keys(apiMap)
      .filter((key) => Object.hasOwn(API_META, key))
      .sort((a, b) => Object.keys(API_META).indexOf(a) - Object.keys(API_META).indexOf(b));
    if (supportedApis.length === 0) continue;
    if (!acceptsCatalogModel(id, model.id)) continue;

    if (model.recommended_api && Object.hasOwn(API_META, model.recommended_api)) {
      recommendedCounts.set(
        model.recommended_api,
        (recommendedCounts.get(model.recommended_api) ?? 0) + 1,
      );
    }
    for (const apiKey of supportedApis) {
      const base = apiMap[apiKey]?.base_url;
      if (typeof base === "string" && base.trim() && !apiBases.has(apiKey)) {
        apiBases.set(apiKey, base.trim().replace(/\/+$/, ""));
      }
    }

    const context =
      typeof model.limit?.context === "number" && model.limit.context > 0
        ? Math.trunc(model.limit.context)
        : null;
    const output =
      typeof model.limit?.output === "number" && model.limit.output > 0
        ? Math.trunc(model.limit.output)
        : null;
    const reasoning = Boolean(model.capabilities?.reasoning?.supported);
    const tools = Boolean(model.capabilities?.tools?.supported);
    const inputs = Array.isArray(model.modalities?.input) ? model.modalities.input : [];
    const vision = inputs.some((item) => item.startsWith("image/") || item === "application/pdf");
    const cost = parseModelCost(model.cost);

    models.push({
      id: model.id,
      type: model.type,
      apis: supportedApis,
      context,
      output,
      reasoning,
      tools,
      vision,
      cost,
    });
  }

  models.sort((a, b) => a.id.localeCompare(b.id));
  if (models.length === 0) {
    throw new Error(`Provider '${id}' has no supported chat, embedding, or decision models`);
  }

  const endpoints = [];
  if (override?.endpoints) {
    endpoints.push(...override.endpoints);
  } else {
    const chatApis = [...apiBases.keys()].filter((key) => API_META[key].workload === "chat");
    chatApis.sort(
      (a, b) =>
        (recommendedCounts.get(b) ?? 0) - (recommendedCounts.get(a) ?? 0) ||
        CHAT_TIEBREAK.indexOf(a) - CHAT_TIEBREAK.indexOf(b),
    );
    const embeddingApis = [...apiBases.keys()].filter(
      (key) => API_META[key].workload === "embedding",
    );
    embeddingApis.sort(
      (a, b) =>
        (recommendedCounts.get(b) ?? 0) - (recommendedCounts.get(a) ?? 0) ||
        EMBEDDING_TIEBREAK.indexOf(a) - EMBEDDING_TIEBREAK.indexOf(b),
    );
    const decisionApis = [...apiBases.keys()].filter((key) => API_META[key].workload === "decision");
    decisionApis.sort(
      (a, b) =>
        (recommendedCounts.get(b) ?? 0) - (recommendedCounts.get(a) ?? 0) ||
        DECISION_TIEBREAK.indexOf(a) - DECISION_TIEBREAK.indexOf(b),
    );
    const orderedApis = [...chatApis, ...embeddingApis, ...decisionApis];
    if (orderedApis.length === 0) {
      throw new Error(`Provider '${id}' has no HTTP base_url endpoints for supported APIs`);
    }

    const primaryOrigin = new URL(apiBases.get(orderedApis[0])).origin;
    for (const apiKey of orderedApis) {
      const base = apiBases.get(apiKey);
      const fullUrl = `${base}${API_META[apiKey].suffix}`;
      if (new URL(fullUrl).origin !== primaryOrigin) {
        console.warn(`  skipping cross-origin endpoint for ${id}/${apiKey}: ${fullUrl}`);
        continue;
      }
      endpoints.push({ api: apiKey, url: fullUrl });
    }
    if (endpoints.length === 0) {
      throw new Error(`Provider '${id}' has no valid same-origin endpoints`);
    }
  }

  const validApis = new Set(endpoints.map((e) => e.api));
  const validWorkloads = new Set(endpoints.map((e) => API_META[e.api].workload));
  const compatibleModels = models
    .map((m) => ({ ...m, apis: m.apis.filter((a) => validApis.has(a)) }))
    .filter((m) => m.apis.length > 0 && validWorkloads.has(m.type));
  if (compatibleModels.length === 0) {
    throw new Error(`Provider '${id}' has no models compatible with its primary origin endpoints`);
  }

  return {
    id,
    name,
    featured,
    endpointMode,
    baseUrlPlaceholder,
    doc,
    keyEnv,
    endpoints,
    models: compatibleModels,
  };
}

function renderProviderRust(p) {
  const endpointsLines = p.endpoints
    .map(
      (e) =>
        `        ProviderEndpoint {\n            api: ${API_META[e.api].variant},\n            url: ${escapeRustStr(e.url)},\n        },`,
    )
    .join("\n");

  const modelsLines = p.models
    .map((m) => {
      const apis = m.apis.map((a) => API_META[a].variant).join(", ");
      const modelType =
        m.type === "embedding"
          ? "ModelType::Embedding"
          : m.type === "decision"
            ? "ModelType::Decision"
            : "ModelType::Chat";
      const context = m.context === null ? "None" : `Some(${m.context})`;
      const output = m.output === null ? "None" : `Some(${m.output})`;
      const cost =
        m.cost === null
          ? "None"
          : `Some(ModelCost {\n` +
            `                input: ${formatRustF64(m.cost.input)},\n` +
            `                output: ${formatRustF64(m.cost.output)},\n` +
            `                cache_read: ${m.cost.cacheRead === null ? "None" : `Some(${formatRustF64(m.cost.cacheRead)})`},\n` +
            `                cache_write: ${m.cost.cacheWrite === null ? "None" : `Some(${formatRustF64(m.cost.cacheWrite)})`},\n` +
            `            })`;
      return (
        `        ModelInfo {\n` +
        `            id: ${escapeRustStr(m.id)},\n` +
        `            r#type: ${modelType},\n` +
        `            apis: &[${apis}],\n` +
        `            context: ${context},\n` +
        `            output: ${output},\n` +
        `            reasoning: ${m.reasoning},\n` +
        `            tools: ${m.tools},\n` +
        `            vision: ${m.vision},\n` +
        `            cost: ${cost},\n` +
        `        },`
      );
    })
    .join("\n");

  const docExpr = p.doc ? `Some(${escapeRustStr(p.doc)})` : "None";
  const keyEnvExpr = p.keyEnv ? `Some(${escapeRustStr(p.keyEnv)})` : "None";
  const placeholderExpr = p.baseUrlPlaceholder
    ? `Some(${escapeRustStr(p.baseUrlPlaceholder)})`
    : "None";
  const imports = p.models.some((m) => m.cost !== null)
    ? "Api, EndpointMode, ModelCost, ModelInfo, ModelType, Provider, ProviderEndpoint"
    : "Api, EndpointMode, ModelInfo, ModelType, Provider, ProviderEndpoint";

  return (
    `// Generated from models.dev experimental/v2.0/providers/${p.id}.json. Run \`make provider ID=${p.id}\` to refresh.\n` +
    `use crate::{${imports}};\n\n` +
    `pub const PROVIDER: Provider = Provider {\n` +
    `    id: ${escapeRustStr(p.id)},\n` +
    `    name: ${escapeRustStr(p.name)},\n` +
    `    featured: ${p.featured},\n` +
    `    endpoint_mode: ${p.endpointMode},\n` +
    `    base_url_placeholder: ${placeholderExpr},\n` +
    `    doc: ${docExpr},\n` +
    `    key_env: ${keyEnvExpr},\n` +
    `    models: &[\n${modelsLines}\n    ],\n` +
    `    endpoints: &[\n${endpointsLines}\n    ],\n` +
    `};\n`
  );
}

async function regenerateModRs() {
  const files = (await readdir(PROVIDERS_DIR))
    .filter((file) => file.endsWith(".rs") && file !== "mod.rs")
    .sort();
  const entries = [];
  for (const file of files) {
    const text = await readFile(join(PROVIDERS_DIR, file), "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    const id = match?.[1] ?? file.replace(/\.rs$/, "");
    const modName = file.replace(/\.rs$/, "");
    entries.push({ id, modName });
  }
  const mods = [...entries]
    .sort((a, b) => a.modName.localeCompare(b.modName))
    .map((e) => `mod ${e.modName};`)
    .join("\n");
  const list = [...entries]
    .sort(
      (a, b) =>
        Number(FEATURED_PROVIDERS.has(b.id)) - Number(FEATURED_PROVIDERS.has(a.id)) ||
        a.id.localeCompare(b.id),
    )
    .map((e) => `    &${e.modName}::PROVIDER,`)
    .join("\n");
  const content =
    `// Generated by scripts/provider.mjs. Do not edit manually.\n` +
    `use crate::Provider;\n\n` +
    `${mods}\n\n` +
    `pub const PROVIDERS: &[&Provider] = &[\n${list}\n];\n`;
  await writeFile(join(PROVIDERS_DIR, "mod.rs"), content, "utf8");
}

async function discoverExistingProviderIds() {
  if (!existsSync(PROVIDERS_DIR)) return [];
  const files = (await readdir(PROVIDERS_DIR)).filter((f) => f.endsWith(".rs") && f !== "mod.rs");
  const ids = [];
  for (const file of files) {
    const text = await readFile(join(PROVIDERS_DIR, file), "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    if (match?.[1]) ids.push(match[1]);
  }
  return ids.sort();
}

async function removeProviders(ids, withLogo) {
  if (!existsSync(PROVIDERS_DIR)) {
    throw new Error("Providers directory does not exist");
  }
  const files = (await readdir(PROVIDERS_DIR)).filter((f) => f.endsWith(".rs") && f !== "mod.rs");
  const byId = new Map();
  for (const file of files) {
    const fullPath = join(PROVIDERS_DIR, file);
    const text = await readFile(fullPath, "utf8");
    const match = /\bid:\s*"([^"]+)"/.exec(text);
    const id = match?.[1] ?? file.replace(/\.rs$/, "");
    byId.set(id, fullPath);
    byId.set(file.replace(/\.rs$/, ""), fullPath);
  }

  const uniqueTargets = new Map();
  for (const rawId of ids) {
    const id = rawId.trim();
    const targetFile = byId.get(id);
    if (!targetFile) {
      throw new Error(`Built-in provider '${id}' not found`);
    }
    uniqueTargets.set(targetFile, id);
  }

  if (files.length - uniqueTargets.size < 1) {
    throw new Error("Cannot remove all built-in providers; at least one provider must remain");
  }

  for (const [targetFile, id] of uniqueTargets) {
    await unlink(targetFile);
    console.log(`Removed provider '${id}' (${targetFile})`);
    if (withLogo) {
      const logoFile = join(ICONS_DIR, `${id}.svg`);
      if (existsSync(logoFile)) {
        await unlink(logoFile);
        console.log(`  logo: removed ${logoFile}`);
      }
    }
  }

  await regenerateModRs();
  execFileSync("cargo", ["fmt", "--package", "openlynx-provider"], {
    cwd: ROOT,
    stdio: "inherit",
  });
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  if (options.remove) {
    if (options.ids.length === 0) usage();
    await removeProviders(options.ids, options.withLogo);
    console.log("Done.");
    return;
  }
  const targetIds = options.all ? await discoverExistingProviderIds() : options.ids;
  if (targetIds.length === 0) usage();

  await mkdir(PROVIDERS_DIR, { recursive: true });
  for (const id of targetIds) {
    console.log(`Syncing provider '${id}'...`);
    const modName = moduleNameFor(id);
    const targetFile = join(PROVIDERS_DIR, `${modName}.rs`);
    const json = await fetchProviderJson(id, options.fromDir);
    const parsed = buildProviderData(json);
    await writeFile(targetFile, renderProviderRust(parsed), "utf8");
    console.log(
      `  rust: wrote ${targetFile} (${parsed.models.length} models, ${parsed.endpoints.length} endpoints)`,
    );
    if (!options.skipLogo) {
      await fetchLogo(id);
    }
  }

  await regenerateModRs();
  execFileSync("cargo", ["fmt", "--package", "openlynx-provider"], {
    cwd: ROOT,
    stdio: "inherit",
  });
  console.log("Done.");
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
});

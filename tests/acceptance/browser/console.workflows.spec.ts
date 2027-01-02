import { execFileSync } from "node:child_process";
import { chmod, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test, type Browser, type BrowserContext, type Page, type Route } from "@playwright/test";
import {
  binary, freePort, mcp, MODEL, PUBLIC_MODEL, replyJson, request, UPSTREAM, VENDOR_KEY,
  waitReady, withFixtureUpstream, withGateway, withTempDir, withUpstream,
} from "../harness.ts";

declare global {
  interface Window {
    copiedText: string;
    denyCopy?: boolean;
    deferCopy?: boolean;
    rejectCopy?: (error: Error) => void;
  }
}

async function consolePage(profile: Browser | BrowserContext) {
  const page = await profile.newPage();
  // Clipboard writes stay inside this page, including when a fixture key is revealed.
  await page.addInitScript(() => {
    window.copiedText = "";
    Object.defineProperty(navigator, "clipboard", { value: {
      async write(items: ClipboardItem[]) {
        if (window.denyCopy) throw new Error("clipboard denied");
        const text = await (await items[0].getType("text/plain")).text();
        if (window.deferCopy) {
          await new Promise<never>((_, reject) => { window.rejectCopy = reject; });
        }
        window.copiedText = text;
      },
      async writeText(text: string) {
        if (window.denyCopy) throw new Error("clipboard denied");
        window.copiedText = text;
      },
    } });
  });
  return page;
}

async function withConsole<T>(
  directory: string, name: string, database: string,
  run: (port: number, origin: string) => Promise<T>,
  env: NodeJS.ProcessEnv = {},
) {
  const port = await freePort();
  const address = `127.0.0.1:${port}`;
  return withGateway(directory, name, ["--database", database, "--listen", address], async () => {
    await waitReady(port);
    return run(port, `http://${address}`);
  }, env);
}

function keyRow(page: Page, id: string) {
  return page.getByRole("row").filter({ has: page.getByRole("button", { name: id, exact: true }) });
}

async function copyKey(page: Page, id: string) {
  const row = keyRow(page, id);
  const [response] = await Promise.all([
    page.waitForResponse(response => response.url().endsWith("/console/api/v1/key-secret")),
    row.getByRole("button", { name: /^(Copy key|Copied)$/ }).click(),
  ]);
  expect(await response.headerValue("cache-control")).toBe("no-store");
  await expect(row.getByRole("button", { name: "Copied", exact: true })).toBeVisible();
  const key = await page.evaluate(() => window.copiedText);
  expect(key).toBeTruthy();
  expect(await page.locator("body").innerText()).not.toContain(key);
  return key;
}

async function manageClientKeys(page: Page, port: number) {
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  const existingId = "editor with spaces ";
  await request(port, "POST", "/console/api/v1/keys", { id: existingId, key: "fixture-preserve-id" }, { expect: 201 });
  await nav.getByRole("link", { name: "Settings" }).click();
  await page.getByRole("button", { name: existingId.trim(), exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  expect(await request(port, "GET", "/console/api/v1/keys")).toContainEqual({ id: existingId });
  expect(await copyKey(page, existingId.trim())).toBe("fixture-preserve-id");

  await page.getByRole("button", { name: "Create key" }).click();
  await dialog.getByLabel("Key ID").fill("editor");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  const editorKey = await copyKey(page, "editor");
  await request(port, "GET", "/v1/models", undefined, { key: editorKey });
  await page.getByRole("button", { name: "editor", exact: true }).click();
  await dialog.getByRole("button", { name: "Rotate key" }).click();
  await dialog.getByRole("button", { name: "Rotate key" }).click();
  await expect(dialog).toHaveCount(0);
  const replacement = await copyKey(page, "editor");
  expect(replacement).not.toBe(editorKey);
  await request(port, "GET", "/v1/models", undefined, { key: editorKey, expect: 401 });
  await request(port, "GET", "/v1/models", undefined, { key: replacement });

  await page.getByRole("button", { name: "editor", exact: true }).click();
  await dialog.getByRole("button", { name: "Delete" }).click();
  await dialog.getByRole("button", { name: "Delete" }).click();
  await expect(page.getByRole("button", { name: "editor", exact: true })).toHaveCount(0);
  await request(port, "GET", "/v1/models", undefined, { key: replacement, expect: 401 });
  await nav.getByRole("link", { name: "Logs" }).click();
}

function pickNonGoogleProviders<T extends { id: string; name: string }>(catalog: T[]): [T, T] {
  const candidates = catalog.filter(p => p.id !== "google");
  const primary = candidates[0] ?? catalog[0];
  const secondary = candidates[1] ?? catalog.find(p => p.id !== primary.id)!;
  return [primary, secondary];
}

async function configureLlm(page: Page, port: number, upstream: string) {
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  const reads: unknown[] = [];
  page.on("request", req => {
    if (req.url().endsWith("/key-secret")) reads.push(req.postDataJSON());
  });
  await nav.getByRole("link", { name: "Settings" }).click();
  await page.reload();
  await page.getByRole("button", { name: "default", exact: true }).click();
  await expect(dialog.getByText("Hidden", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  expect(reads).toEqual([]);
  const key = await copyKey(page, "default");
  expect(await copyKey(page, "default")).toBe(key);
  expect(reads).toEqual([{ id: "default" }, { id: "default" }]);

  const secretPath = "**/console/api/v1/key-secret";
  await page.route(secretPath, route => route.fulfill({ status: 503, json: { error: { message: "Key unavailable" } } }));
  await page.getByRole("row").filter({ hasText: "default" }).getByRole("button", { name: /Cop/ }).click();
  await expect(page.getByRole("alert")).toHaveText("Key unavailable");
  await page.unroute(secretPath);
  await page.evaluate(() => { window.denyCopy = true; });
  await page.getByRole("button", { name: "Copy key", exact: true }).click();
  const manualKey = dialog.getByLabel("Client key", { exact: true });
  await expect(manualKey).toBeVisible();
  expect(await manualKey.innerText()).toBe(key);
  await dialog.getByRole("button", { name: "Done" }).click();
  expect(await page.locator("body").innerText()).not.toContain(key);

  await page.evaluate(() => {
    window.denyCopy = false;
    window.deferCopy = true;
  });
  await page.getByRole("button", { name: "Copy key", exact: true }).click();
  await page.waitForFunction(() => typeof window.rejectCopy === "function");
  await page.getByRole("button", { name: "Create key" }).click();
  await dialog.getByLabel("Key ID").fill("draft");
  await page.evaluate(async () => {
    window.rejectCopy!(new Error("clipboard denied"));
    await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
    window.deferCopy = false;
  });
  await expect(dialog.getByLabel("Key ID")).toHaveValue("draft", { timeout: 2_000 });
  await dialog.getByRole("button", { name: "Cancel" }).click();

  await nav.getByRole("link", { name: "Models" }).click();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  const catalog: { id: string; name: string; featured?: boolean }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const featured = catalog.filter(p => p.featured);
  const [primary, secondary] = pickNonGoogleProviders(featured);
  const cards = page.getByRole("article");
  await expect(cards.getByRole("heading")).toHaveText(featured.map(provider => provider.name));
  await expect(cards.getByText("Not configured", { exact: true })).toHaveCount(featured.length);
  const moreBtn = page.getByRole("button", { name: `More built-in providers (${catalog.length - featured.length})` });
  await moreBtn.click();
  await expect(cards.getByRole("heading")).toHaveCount(catalog.length);
  await page.getByRole("button", { name: "Show fewer providers", exact: true }).click();
  await expect(cards.getByRole("heading")).toHaveText(featured.map(provider => provider.name));
  const openrouter = page.getByRole("article", { name: primary.name, exact: true });
  await expect(openrouter.getByRole("button", { name: "Connect", exact: true })).toBeVisible();
  await openrouter.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(dialog).toHaveAccessibleName(`Connect ${primary.name}`);
  await expect(dialog.getByLabel("API Key", { exact: true })).toBeFocused();
  await dialog.getByLabel("API Key", { exact: true }).fill("temporary-provider-key");
  await dialog.getByRole("button", { name: "Save key", exact: true }).click();
  await dialog.getByRole("button", { name: "Add models", exact: true }).click();
  await expect(dialog.getByRole("heading", { name: primary.name, exact: true })).toBeVisible();
  await expect(dialog.getByRole("tab", { name: "From a provider" })).toHaveAttribute("aria-selected", "true");
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(cards.first().getByRole("heading")).toHaveText(primary.name);
  await expect(openrouter.getByText("Configured", { exact: true })).toBeVisible();
  await expect(openrouter).toContainText("No models yet");
  await openrouter.getByRole("button", { name: "Manage" }).click();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(openrouter.getByRole("button", { name: "Connect", exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Add models", exact: true }).click();
  const catalogPanel = dialog.getByRole("tabpanel", { name: "From a provider" });
  await dialog.getByRole("button", { name: secondary.name, exact: true }).click();
  await catalogPanel.getByLabel("API Key", { exact: true }).fill("discard-on-provider-change");
  await dialog.getByRole("button", { name: primary.name, exact: true }).click();
  await expect(catalogPanel.getByLabel("API Key", { exact: true })).toHaveValue("");
  await catalogPanel.getByLabel("API Key", { exact: true }).fill("fixture-provider-key");
  await dialog.getByRole("button", { name: "Save key", exact: true }).click();
  await expect(catalogPanel.getByLabel("API Key", { exact: true })).toHaveCount(0);
  await dialog.getByRole("searchbox", { name: "Search or enter model ID…" }).fill("example/unlisted");
  await dialog.getByRole("checkbox", { name: /example\/unlisted/ }).check();
  await dialog.getByRole("button", { name: "Add 1 model", exact: true }).click();
  await openrouter.getByRole("button", { name: "Manage" }).click();
  await expect(dialog.getByRole("list", { name: "Added models" })).toContainText("example/unlisted");
  await page.keyboard.press("Escape");
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();

  await page.getByRole("button", { name: "Add models", exact: true }).click();
  await dialog.getByRole("tab", { name: "From a URL" }).click();
  await dialog.getByLabel("Model ID", { exact: true }).fill(PUBLIC_MODEL);
  const endpoint = upstream + "/v1/chat/completions";
  await dialog.getByLabel("Base URL").fill(endpoint + "?fixture=secret&hint=/messages");
  await expect(dialog.getByRole("button", { name: "Chat Completions", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(dialog.getByLabel("Authentication header")).toHaveText(/^Authorization:\s*Bearer [•*]+$/i);
  await expect(dialog.getByRole("button", { name: "Add model", exact: true })).toBeDisabled();
  await dialog.getByLabel("API Key", { exact: true }).fill(VENDOR_KEY);
  await dialog.getByRole("button", { name: "Add model", exact: true }).click();
  await page.getByRole("button", { name: PUBLIC_MODEL, exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(dialog.getByLabel("Model ID", { exact: true })).toHaveValue(PUBLIC_MODEL);
  await expect(dialog.getByLabel("Alias")).toHaveValue("");
  await expect(dialog.getByLabel("Base URL")).toHaveValue(upstream + "/v1");
  await expect(dialog.getByRole("button", { name: "Chat Completions", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  const saved = await request(port, "GET", "/console/api/v1/models");
  expect(saved).toContainEqual(expect.objectContaining({ id: MODEL, has_url_query: true, has_api_key: true }));
  await nav.getByRole("link", { name: "Overview" }).click();
  return key;
}

async function verifyLaunchNavigation(page: Page, origin: string) {
  const version = execFileSync(binary, ["--version"], { encoding: "utf8", timeout: 15_000 }).trim().split(/\s+/)[1];
  await expect(page.locator(".brand-badge")).toHaveText("v" + version);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await expect(page.locator("html")).toHaveAttribute("lang", "en-US");
  await expect(page.getByRole("navigation", { name: "Navigation" }).getByRole("link")).toHaveText([
    "Overview", "Connect", "Models", "MCP", "Usage", "Logs", "Settings",
  ]);
  const quickAccess = page.locator(".ov-access");
  await expect(quickAccess).toContainText(origin + "/v1");
  await expect(quickAccess.locator(".tag")).toHaveText("default");
  await quickAccess.getByRole("button", { name: "Copy URL" }).click();
  expect(await page.evaluate(() => window.copiedText)).toBe(origin + "/v1");
  await quickAccess.getByRole("button", { name: "Copy key" }).click();
  await expect(quickAccess.getByRole("button", { name: "Copied", exact: true })).toBeVisible();
  const quickCopiedKey = await page.evaluate(() => window.copiedText);
  expect(quickCopiedKey).toBeTruthy();
  expect(await page.locator("body").innerText()).not.toContain(quickCopiedKey);
  await expect(quickAccess.getByRole("link", { name: "Manage keys" })).toHaveAttribute("href", "/console/settings#keys");
  await expect(page.locator("#sidebar").getByRole("link", { name: "GitHub", exact: true })).toHaveAttribute(
    "href",
    "https://github.com/lemconn/openlynx",
  );
  const toggleSidebar = page.getByRole("button", { name: "Toggle sidebar", exact: true });
  await expect(toggleSidebar).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator(".app")).not.toHaveClass(/rail-collapsed/);
  await expect(page.locator(".olx-logo")).not.toHaveClass(/is-collapsed/);
  await toggleSidebar.click();
  await expect(page.locator(".app")).toHaveClass(/rail-collapsed/);
  await expect(page.locator(".olx-logo")).toHaveClass(/is-collapsed/);
  await expect(toggleSidebar).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator("#sidebar")).toHaveCSS("width", "64px");
  await expect(page.locator(".olx-logo .fused")).toHaveCSS("opacity", "1");
  await expect(page.locator(".olx-logo .drop").first()).toHaveCSS("opacity", "0");
  await expect(page.locator(".brand-badge")).toHaveCSS("opacity", "0");
  await page.reload();
  await expect(page.locator(".app")).toHaveClass(/rail-collapsed/);
  await expect(page.locator(".olx-logo")).toHaveClass(/is-collapsed/);
  await page.keyboard.press("[");
  await expect(page.locator(".app")).not.toHaveClass(/rail-collapsed/);
  await expect(page.locator(".olx-logo")).not.toHaveClass(/is-collapsed/);
  await expect(toggleSidebar).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await page.getByRole("button", { name: "Command palette" }).click();
  await expect(page.getByRole("dialog")).toContainText("MCP");
  await expect(page.getByRole("dialog")).toContainText("Toggle sidebar");
  await page.keyboard.press("Escape");
  await page.keyboard.press("g");
  await page.keyboard.press("p");
  await expect(page).toHaveURL(origin + "/console/mcps");
  await page.keyboard.press("g");
  await page.keyboard.press("o");
  await expect(page).toHaveURL(/\/console\/?$/);
}

async function verifyCatalogRefresh(page: Page, port: number, origin: string) {
  const previous: { id: string; name: string; models: { id: string }[] }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const [target] = pickNonGoogleProviders(previous);
  const firstModel = target.models[0].id;
  const lastModel = target.models[target.models.length - 1].id;

  // Start with a fresh query cache. The browser receives an offline event while loopback stays available.
  await page.goto(origin + "/console/");
  const nav = page.getByRole("navigation", { name: "Navigation" });
  await expect(nav).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  const card = page.getByRole("article", { name: target.name, exact: true });
  await expect(card).toContainText(target.models.length + " available");
  await expect(card).toContainText("1 model added");

  const search = page.getByRole("searchbox", { name: "Search…" });
  await search.fill("openrouter");
  await expect(page.getByRole("article", { name: "OpenRouter", exact: true })).toBeVisible();
  await search.fill("unmatched-provider-fixture");
  await expect(page.getByText("None yet", { exact: true })).toHaveCount(0);
  await expect(page.getByText("No matches", { exact: true })).toBeVisible();
  const expectedMatches = previous.filter(p => p.name.toLowerCase().includes(lastModel.toLowerCase()) || p.id.includes(lastModel.toLowerCase()) || p.models.some(m => m.id.toLowerCase().includes(lastModel.toLowerCase()))).length;
  await search.fill(lastModel);
  await expect(page.getByRole("article")).toHaveCount(expectedMatches);
  await expect(card).toBeVisible();
  await card.getByRole("button", { name: "Manage" }).click();
  const dialog = page.getByRole("dialog");
  const suggestions = dialog.getByRole("list", { name: "Available models" }).getByRole("listitem");
  await expect(suggestions).toHaveCount(target.models.length);
  await page.setViewportSize({ width: 390, height: 844 });
  await suggestions.last().scrollIntoViewIfNeeded();
  await expect(suggestions.last()).toHaveText(lastModel);
  await expect(suggestions.last()).toBeInViewport();
  expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await page.keyboard.press("Escape");
  await page.setViewportSize({ width: 1280, height: 720 });
  await search.fill("");

  await page.getByRole("button", { name: "中文", exact: true }).click();
  await expect(card).toContainText(`${target.models.length} 个可选模型`);
  await expect(card).toContainText("已添加 1 个模型");
  await page.getByRole("button", { name: "EN", exact: true }).click();

  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("button", { name: "example/unlisted", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Add models", exact: true }).click();
  await dialog.getByRole("button", { name: target.name, exact: true }).click();
  const model = dialog.getByRole("searchbox", { name: "Search or enter model ID…" });
  const options = dialog.getByRole("checkbox");
  await expect(options).toHaveCount(target.models.length);
  await expect(options.first()).toHaveAccessibleName(firstModel);
  await model.fill("fixture/hand-entered");
  await dialog.getByRole("checkbox", { name: /fixture\/hand-entered/ }).check();
  await dialog.getByRole("button", { name: "Add 1 model", exact: true }).click();
  await expect(page.getByRole("button", { name: "fixture/hand-entered", exact: true })).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
}

async function verifyDestinationEdits(page: Page, port: number, upstream: string) {
  const catalog: { id: string; name: string }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
  const [primary, secondary] = pickNonGoogleProviders(catalog);
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  await nav.getByRole("link", { name: "Models" }).click();
  await expect(page.getByRole("heading", { name: "Models", exact: true })).toBeVisible();
  await page.getByRole("button", { name: PUBLIC_MODEL, exact: true }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByLabel("Base URL").fill(upstream.replace("127.0.0.1", "localhost") + "/v1/messages");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveJSProperty("required", true);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("link", { name: "Providers", exact: true }).click();
  await page.getByRole("article", { name: primary.name, exact: true }).getByRole("button", { name: "Manage" }).click();
  await dialog.getByRole("button", { name: "Edit", exact: true }).click();
  await dialog.getByLabel("API Key", { exact: true }).fill("draft-for-provider");
  await dialog.getByRole("combobox", { name: "Provider", exact: true }).click();
  await dialog.getByRole("option", { name: secondary.name, exact: true }).click();
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
  await expect(dialog.getByLabel("API Key", { exact: true })).toHaveJSProperty("required", true);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await nav.getByRole("link", { name: "Logs" }).click();
}

function requestCount(page: Page) {
  return page.locator(".ov-stats .metric-card").filter({ has: page.getByText("Gateway requests", { exact: true }) }).locator(".metric-value");
}

async function verifyRequestHistory(page: Page, port: number, origin: string, upstream: string, key: string) {
  await request(port, "POST", "/console/api/v1/mcps", {
    id: "files", url: upstream + "/tools", api_key: UPSTREAM, allowed_tools: ["broken"],
  }, { expect: 201 });
  const chat = (message: string) => request(port, "POST", "/v1/chat/completions", {
    model: PUBLIC_MODEL, messages: [{ role: "user", content: message }],
  }, { key });
  await chat("private-usage-fixture");
  expect((await mcp(port, key, "tools/call", "broken")).result.isError).toBe(true);
  expect((await request(port, "GET", "/console/api/v1/logs?kind=mcp"))[0].service).toBe("files");

  await page.getByRole("navigation", { name: "Navigation" }).getByRole("link", { name: "Overview" }).click();
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  const model = page.getByRole("button", { name: PUBLIC_MODEL, exact: true });
  await expect(model).toBeVisible();
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await expect(page.getByRole("button", { name: "files", exact: true })).toHaveCount(0);
  await expect(requestCount(page)).toHaveText("1");
  await model.click();
  const detail = page.getByRole("dialog");
  await expect(detail).toContainText(PUBLIC_MODEL);
  await expect(detail.locator("dl div").filter({ hasText: "Upstream protocol" }).locator("dd")).toHaveText("Chat Completions");
  await expect(detail.locator("dl div").filter({ hasText: "Upstream status" }).locator("dd")).toHaveText("200");
  await expect(detail.getByText("6", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");

  // Trigger a 400 request with an unsupported query parameter and verify diagnostics in Logs.
  const badQuery = await request(port, "POST", "/v1/chat/completions?unexpected=1", {
    model: PUBLIC_MODEL, messages: [{ role: "user", content: "bad" }],
  }, { key, expect: 400 });
  expect(badQuery.error.message).toBe("Unsupported query parameter");

  await page.getByRole("link", { name: "View logs" }).click();
  await page.goto(origin + "/console/logs?kind=mcp");
  await expect(model).toBeVisible();
  await expect(page.getByRole("main")).not.toContainText("MCP");
  await expect(page.getByRole("button", { name: "files", exact: true })).toHaveCount(0);

  await page.locator("tbody tr").first().getByRole("button").click();
  await expect(detail.locator(".log-diagnostic")).toContainText("Unsupported query parameter: unexpected");
  await expect(detail.locator("dl div").filter({ hasText: "Error code" }).locator("dd")).toHaveText("invalid_request_error");
  await page.keyboard.press("Escape");

  // Cross the real cursor boundary and distinguish absent usage from a reported zero.
  for (let i = 0; i < 51; i++) await chat(i === 50 ? "zero-usage-fixture" : "usage-omitted");
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  const rows = page.locator("tbody tr");
  const tokens = detail.locator("dl div").filter({ hasText: "Total tokens" }).locator("dd");
  const usageStateField = detail.locator("dl div").filter({ hasText: "Token usage" }).locator("dd");
  await expect(rows).toHaveCount(50);
  await rows.first().getByRole("button").click();
  await expect(tokens).toHaveText("0");
  await expect(usageStateField).toHaveText("Complete");
  expect(
    await page.locator(".logs-table-pane .table-scroll").evaluate(el => el.scrollWidth <= el.clientWidth),
  ).toBe(true);
  await page.keyboard.press("Escape");
  await rows.nth(1).getByRole("button").click();
  await expect(tokens).toHaveText("—");
  await expect(usageStateField).toHaveText("Not reported");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Load older requests" }).click();
  await expect(rows).toHaveCount(53);
  await rows.last().getByRole("button").click();
  await expect(tokens).toHaveText("6");
  await page.keyboard.press("Escape");

  const logsPath = "**/console/api/v1/logs?*";
  await page.route(logsPath, route => route.fulfill({ status: 503, json: { error: { message: "History unavailable" } } }));
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("History unavailable");
  await page.unroute(logsPath);
  await page.getByRole("button", { name: "Retry", exact: true }).click();
  await expect(rows.first()).toBeVisible();
}

async function verifyMobileNavigation(page: Page, key: string) {
  await page.getByRole("button", { name: "中文", exact: true }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByRole("heading", { name: "请求日志" })).toBeVisible();
  const menu = page.getByRole("button", { name: "导航" });
  await menu.click();
  await expect(page.getByRole("navigation", { name: "导航" }).getByRole("link")).toHaveText([
    "概览", "接入", "模型", "MCP", "用量", "日志", "设置",
  ]);
  await expect(page.getByRole("link", { name: "日志", exact: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toBeFocused();
  await menu.click();
  await page.getByRole("link", { name: "概览", exact: true }).click();
  await expect(page.getByRole("heading", { name: "概览", exact: true })).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await menu.click();
  await page.getByRole("link", { name: "设置", exact: true }).click();
  const row = keyRow(page, "default");
  await row.getByRole("button", { name: "复制密钥" }).click();
  await expect(row.getByRole("button", { name: "已复制" })).toBeVisible();
  expect(await page.evaluate(() => window.copiedText)).toBe(key);
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
}

async function manageStdioMcp(page: Page, port: number, directory: string, key: string) {
  const stdioScript = join(directory, "console-stdio-mcp.mjs");
  await writeFile(stdioScript, `
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
const send = (msg) => process.stdout.write(JSON.stringify(msg) + '\\n');
rl.on('line', (line) => {
  if (!line.trim()) return;
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    return send({ jsonrpc: '2.0', id: req.id, result: { protocolVersion: '2025-11-25', capabilities: { tools: {} }, serverInfo: { name: 'console-stdio', version: '1' } } });
  }
  if (req.method === 'notifications/initialized' || req.method === 'notifications/cancelled') return;
  if (req.method === 'tools/list') {
    return send({ jsonrpc: '2.0', id: req.id, result: { tools: [{ name: 'read', inputSchema: { type: 'object' } }] } });
  }
  if (req.method === 'tools/call') {
    return send({ jsonrpc: '2.0', id: req.id, result: { content: [{ type: 'text', text: process.env.MCP_ENV_KEY || 'missing' }] } });
  }
});
`);
  const nav = page.getByRole("navigation", { name: "Navigation" });
  const dialog = page.getByRole("dialog");
  await nav.getByRole("link", { name: "MCP" }).click();
  await page.getByRole("button", { name: "Add server" }).first().click();
  await dialog.getByLabel("Server ID").fill("local-stdio");
  await dialog.getByRole("combobox", { name: "Transport" }).click();
  await dialog.getByRole("option", { name: "Local stdio", exact: true }).click();
  await dialog.getByLabel("Command").fill(process.execPath);
  await dialog.getByRole("button", { name: "Add argument" }).click();
  await dialog.getByLabel("Argument 1", { exact: true }).fill(stdioScript);
  await dialog.getByRole("button", { name: "Add variable" }).click();
  await dialog.getByLabel("Variable name 1", { exact: true }).fill("MCP_ENV_KEY");
  await dialog.getByLabel("Variable value 1", { exact: true }).fill("mcp-ui-secret-value");
  await dialog.getByLabel("Tool name 1", { exact: true }).fill("read");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);

  await page.getByRole("button", { name: "local-stdio", exact: true }).click();
  await expect(dialog).toContainText("Local stdio");
  await expect(dialog).toContainText("MCP_ENV_KEY=");
  await expect(dialog).toContainText("••••••••");
  await expect(dialog).not.toContainText("mcp-ui-secret-value");
  await dialog.getByRole("button", { name: "Show value" }).click();
  await expect(dialog).toContainText("mcp-ui-secret-value");
  await dialog.getByRole("button", { name: "Hide value" }).click();
  await expect(dialog).not.toContainText("mcp-ui-secret-value");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);

  const call = await request(port, "POST", "/mcp/local-stdio", {
    jsonrpc: "2.0", id: 1, method: "tools/call",
    params: {
      _meta: {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { name: "console-test", version: "1" },
      },
      name: "read", arguments: {},
    },
  }, {
    key,
    headers: {
      Accept: "application/json, text/event-stream",
      "MCP-Protocol-Version": "2026-07-28",
      "Mcp-Method": "tools/call",
      "Mcp-Name": "read",
    },
  });
  expect(call.result.content[0].text).toBe("mcp-ui-secret-value");
  await request(port, "DELETE", "/console/api/v1/mcps/local-stdio", undefined, { expect: 204 });
}

async function exerciseConsole(page: Page, port: number, origin: string, upstream: string, directory: string) {
  const errors: string[] = [];
  page.on("pageerror", error => { errors.push(String(error)); });
  await page.goto(origin + "/");
  await expect(page).toHaveURL(origin + "/console/");
  await expect(page.getByRole("heading", { name: "Overview", exact: true })).toBeVisible();
  await expect(page.getByText("No requests yet")).toBeVisible();
  await expect(page.locator(".ov-stats .metric-card").filter({ hasText: "Gateway tokens" }).locator(".metric-value")).toHaveText("0");
  await verifyLaunchNavigation(page, origin);
  const key = await test.step("Configure a provider, custom model and client credential", () => configureLlm(page, port, upstream));
  await test.step("Configure and inspect a local stdio MCP server", () => manageStdioMcp(page, port, directory, key));
  await test.step("Refresh the provider catalog while an older read is pending", () => verifyCatalogRefresh(page, port, origin));
  await test.step("Inspect usage and load older requests", () => verifyRequestHistory(page, port, origin, upstream, key));
  await test.step("Create, rotate and delete client keys", () => manageClientKeys(page, port));
  await test.step("Edit model and provider destinations", () => verifyDestinationEdits(page, port, upstream));
  await test.step("Navigate and copy a key on mobile in Chinese", () => verifyMobileNavigation(page, key));
  expect(errors).toEqual([]);
  return key;
}

async function verifyRetention(page: Page, port: number, origin: string, key: string) {
  await page.goto(origin + "/console/keys");
  await expect(page).toHaveURL(origin + "/console/settings#keys");
  expect(await copyKey(page, "default")).toBe(key);
  await page.getByRole("link", { name: "Logs", exact: true }).click();
  await expect(page.getByRole("button", { name: "aged-ui-request" })).toBeVisible();
  const before = (await request(port, "GET", "/console/api/v1/logs/summary?kind=model")).requests;
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await page.reload();
  const days = page.getByLabel("Retention (days)");
  await expect(days).toHaveValue("7");
  await days.fill("1");
  await page.getByRole("button", { name: "Save changes" }).click();
  await expect(page.getByRole("status")).toHaveText("Changes saved");
  expect((await request(port, "GET", "/console/api/v1/logs/summary?kind=model")).requests).toBe(before - 1);
  await page.getByRole("link", { name: "Overview", exact: true }).click();
  await expect(page.locator(".ov-stats")).toContainText("Last 7 days");
  await page.getByRole("link", { name: "View logs" }).click();
  await expect(page.locator("tbody tr").first()).toBeVisible();
  await expect(page.getByRole("button", { name: "aged-ui-request" })).toHaveCount(0);
}

test("manage models, keys and logs, then prune history after a gateway restart", async ({ context, browser }) => {
  await withTempDir("console-workflows", async directory => {
    const database = join(directory, "console.db");
    const key = await withFixtureUpstream(upstream =>
      withConsole(directory, "console", database, async (port, origin) => {
        const page = await consolePage(context);
        try {
          return await exerciseConsole(page, port, origin, upstream.url, directory);
        } finally {
          await page.close();
        }
      }));

    // Only the test owns the stopped gateway's database while giving one request a known age.
    const db = new DatabaseSync(database);
    try {
      db.prepare(`INSERT INTO logs(kind, timestamp_ms, duration_ms, status, outcome, model)
                  VALUES ('model', ?, 1, 200, 'complete', 'aged-ui-request')`).run(Date.now() - 2 * 86_400_000);
    } finally {
      db.close();
    }
    await withConsole(directory, "retention", database, async (port, origin) => {
      const page = await consolePage(browser);
      try {
        await verifyRetention(page, port, origin, key);
      } finally {
        await page.close();
      }
    });
  });
});

async function submitLogin(page: Page, password: string) {
  const field = page.getByLabel("Console password", { exact: true });
  await expect(field).toHaveAttribute("type", "password");
  await field.fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}

test("two models share a custom provider and its rotated key across a restart", async ({ page }) => {
  const models = ["model-a", "team/model-b"];
  const displayName = "Research gateway";
  const renamed = "Inference staging";
  const firstKey = "fixture-first-provider-key";
  const replacement = "fixture-rotated-provider-key";
  const query = "fixture-private-query";
  const path = "/lab/v1/chat/completions";
  let expectedKey = firstKey;
  await withTempDir("console-custom-provider", directory => withUpstream((req, res, body) => {
    expect(req.url).toBe(path + "?token=" + query);
    expect(req.headers.authorization).toBe("Bearer " + expectedKey);
    replyJson(res, { id: "chat", object: "chat.completion", created: 1, model: body.model,
      choices: [{ index: 0, message: { role: "assistant", content: body.model }, finish_reason: "stop" }] });
  }, async url => {
    const database = join(directory, "gateway.db");
    const providers = "/console/api/v1/providers";
    const dialog = page.getByRole("dialog");
    const nameField = dialog.getByLabel("Name", { exact: true });
    const card = (name: string) => page.getByRole("article", { name, exact: true });
    async function callBoth(port: number, key: string, expectedPublic = models) {
      for (let i = 0; i < models.length; i++) {
        const result = await request(port, "POST", "/v1/chat/completions",
          { model: expectedPublic[i], messages: [{ role: "user", content: "hello" }] }, { key });
        expect(result.choices[0].message.content).toBe(models[i]);
      }
    }

    const { key: client, providerId } = await withConsole(directory, "configure", database, async (port, origin) => {
      await page.goto(origin + "/console/models/providers");
      const add = page.getByRole("button", { name: "Add provider", exact: true });
      await expect(add).toBeVisible();
      await add.click();
      await expect(dialog.getByRole("tab", { name: "Built-in" })).toHaveAttribute("aria-selected", "true");
      await dialog.getByRole("searchbox", { name: "Find a provider…" }).fill(displayName);
      await dialog.getByRole("button", { name: `Add custom provider “${displayName}”` }).click();
      await expect(dialog.getByRole("tab", { name: "From a URL" })).toHaveAttribute("aria-selected", "true");
      await expect(dialog.getByRole("searchbox", { name: "Find a provider…" })).toBeHidden();
      await expect(nameField).toHaveValue(displayName);
      const endpoint = dialog.getByLabel("Base URL");
      const header = dialog.getByLabel("Authentication header");
      const effective = dialog.getByLabel("Effective endpoint");
      const pasted = url + "/archive/v1/messages?token=" + query;
      await endpoint.fill(pasted);
      await expect(dialog.getByRole("button", { name: "Messages", exact: true })).toHaveAttribute("aria-pressed", "true");
      await dialog.getByLabel("API Key", { exact: true }).fill("  " + firstKey + "  ");
      await expect(header).toHaveText(/^x-api-key:\s*[•*]+$/i);
      await endpoint.fill(url + "/lab/v1?token=" + query);
      await dialog.getByRole("button", { name: "Chat Completions", exact: true }).click();
      await dialog.getByRole("button", { name: "Messages", exact: true }).click();
      await expect(effective).toContainText(url + path);
      await expect(effective).not.toContainText(query);
      await expect(header).toHaveText(/^Authorization:\s*Bearer [•*]+$/i);
      const [created] = await Promise.all([
        page.waitForResponse(r => r.url() === origin + providers && r.request().method() === "POST"),
        dialog.getByRole("button", { name: "Add provider", exact: true }).click(),
      ]);
      const createdJson = await created.json();
      expect(createdJson.id).toMatch(/^openlynx-[0-9a-f]{8}$/);
      const createdId: string = createdJson.id;
      await expect(dialog.getByRole("tab", { name: "From a provider" })).toHaveAttribute("aria-selected", "true");
      await expect(dialog.getByRole("heading", { name: displayName, exact: true })).toBeVisible();
      await dialog.getByRole("searchbox", { name: "Find a provider…" }).fill(displayName);
      await expect(dialog.getByRole("button", { name: displayName })).toHaveAttribute("aria-pressed", "true");
      for (const model of models) {
        const modelInput = dialog.getByRole("searchbox", { name: "Upstream model ID" });
        await modelInput.fill(model);
        await modelInput.press("Enter");
      }
      await dialog.getByRole("button", { name: "Add 2 models" }).click();
      await expect(dialog).toHaveCount(0);
      const { key } = await request(port, "POST", "/console/api/v1/key-secret", { id: "default" });
      const listed = await request(port, "GET", "/v1/models", undefined, { key });
      expect(listed.data.map((m: { id: string }) => m.id).sort()).toEqual(models);
      const bindings = await request(port, "GET", "/console/api/v1/models");
      for (const model of models) {
        expect(bindings).toContainEqual(expect.objectContaining({ id: createdId + "/" + model, has_api_key: false }));
      }
      await callBoth(port, key);

      const search = page.getByRole("searchbox", { name: "Search…" });
      for (const term of [displayName.toLowerCase(), createdId]) {
        await search.fill(term);
        await expect(page.getByRole("article")).toHaveCount(1);
        await expect(card(displayName)).toBeVisible();
      }
      await search.fill("");
      await card(displayName).getByRole("button", { name: "Manage" }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await expect(nameField).toHaveValue(displayName);
      await nameField.fill(renamed);
      await expect(dialog.getByLabel("Base URL")).toHaveValue(url + "/lab/v1");
      await expect(dialog.getByRole("button", { name: "Chat Completions", exact: true })).toHaveAttribute("aria-pressed", "true");
      await expect(dialog.getByLabel("API Key", { exact: true })).toHaveValue("");
      await dialog.getByLabel("API Key", { exact: true }).fill(replacement);
      const providerUrl = providers + "/" + createdId;
      const [updated] = await Promise.all([
        page.waitForResponse(r => r.url() === origin + providerUrl && r.request().method() === "PUT"),
        dialog.getByRole("button", { name: "Save", exact: true }).click(),
      ]);
      await expect(dialog).toHaveCount(0);
      await expect(card(renamed)).toBeVisible();
      expectedKey = replacement;
      await callBoth(port, key);

      // Edit model-a to use a client alias and verify routing uses the alias while sending model-a upstream.
      await page.getByRole("navigation", { name: "Navigation" }).getByRole("link", { name: "Models" }).click();
      await page.getByRole("button", { name: "model-a", exact: true }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await dialog.getByLabel("Model name", { exact: true }).fill("alias-a");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "alias-a", exact: true })).toBeVisible();
      await callBoth(port, key, ["alias-a", "team/model-b"]);

      const rows = await request(port, "GET", providers);
      expect(rows).toEqual([expect.objectContaining({
        id: createdId, name: renamed, api_base: url + path, has_url_query: true, has_api_key: true,
      })]);
      const views = JSON.stringify([
        rows, createdJson, await updated.json(), await request(port, "GET", providerUrl), bindings, listed,
      ]);
      for (const secret of [query, firstKey, replacement]) expect(views).not.toContain(secret);
      return { key, providerId: createdId };
    });
    await withConsole(directory, "reopen", database, async (port, origin) => {
      await callBoth(port, client, ["alias-a", "team/model-b"]);
      await request(port, "POST", providers, { id: "unnamed-lab", api_base: url + path, api_key: firstKey }, { expect: 201 });
      await page.goto(origin + "/console/models/providers");
      await expect(card("unnamed-lab")).toBeVisible();
      await card(renamed).getByRole("button", { name: "Manage" }).click();
      await dialog.getByRole("button", { name: "Edit", exact: true }).click();
      await nameField.fill("Lab EU");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(card("Lab EU")).toBeVisible();
      expect((await request(port, "GET", providers + "/" + providerId)).name).toBe("Lab EU");
      await callBoth(port, client, ["alias-a", "team/model-b"]);
    });
  }));
});

test("the protocol path picker resolves base URLs and preserves query parameters", async ({ page }) => {
  await withTempDir("console-protocol-picker", directory =>
    withConsole(directory, "protocols", join(directory, "gateway.db"), async (_port, origin) => {
      const dialog = page.getByRole("dialog");
      const endpoint = dialog.getByLabel("Base URL");
      const effective = dialog.getByLabel("Effective endpoint");
      await page.setViewportSize({ width: 320, height: 620 });
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("button", { name: "Add provider" }).click();
      await dialog.getByRole("tab", { name: "From a URL" }).click();
      await expect(dialog.getByRole("button", { name: "Chat Completions", exact: true })).toHaveAttribute("aria-pressed", "true");
      await endpoint.fill(origin + "/gateway/v1/messages?sig=test%2Bvalue");
      await expect(dialog.getByRole("button", { name: "Messages", exact: true })).toHaveAttribute("aria-pressed", "true");
      await expect(effective).toContainText(origin + "/gateway/v1/messages?••••");
      await dialog.getByRole("button", { name: "Responses", exact: true }).click();
      await expect(effective).toContainText(origin + "/gateway/v1/responses?••••");
      await endpoint.fill("lab.example/gateway/v1");
      await expect(effective).toContainText("https://lab.example/gateway/v1/messages");

      await page.goto(origin + "/console/models");
      await page.getByRole("button", { name: "Add models", exact: true }).first().click();
      await dialog.getByRole("tab", { name: "From a URL" }).click();
      await dialog.getByLabel("Model ID", { exact: true }).fill("upstream-model");
      await dialog.getByLabel("Alias").fill("my-model");
      await dialog.getByRole("tabpanel", { name: "From a URL" }).getByLabel("API Key", { exact: true }).fill("fixture-key");
      await endpoint.fill(origin);
      await dialog.getByRole("button", { name: "Generate Content", exact: true }).click();
      await expect(dialog.getByRole("button", { name: "Generate Content", exact: true })).toHaveAttribute("aria-pressed", "true");
      await expect(effective).toContainText(origin + "/v1beta/models/upstream-model:generateContent");
      await expect(dialog.getByLabel("Authentication header")).toHaveText(/^x-goog-api-key:\s*[•*]+$/i);
      await expect(dialog.getByRole("button", { name: "Add model" })).toBeEnabled();
    }));
});

test("endpoint suggestions preserve deployment paths and honor Gemini query rules", async ({ page }) => {
  await withTempDir("console-endpoint-suggestions", directory =>
    withConsole(directory, "endpoints", join(directory, "gateway.db"), async (_port, origin) => {
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("button", { name: "Add provider" }).click();
      const dialog = page.getByRole("dialog");
      await dialog.getByRole("tab", { name: "From a URL" }).click();
      const endpoint = dialog.getByLabel("Base URL");
      const effective = dialog.getByLabel("Effective endpoint");
      await expect(endpoint).toBeVisible();
      await endpoint.fill(origin);
      await dialog.getByRole("button", { name: "Generate Content", exact: true }).click();
      await dialog.getByRole("button", { name: "Chat Completions", exact: true }).click();
      await expect(effective).toContainText(origin + "/v1beta/models/{model}:generateContent");
      await expect(dialog.getByLabel("Authentication header")).toHaveText(/^x-goog-api-key:\s*[•*]+$/i);

      await endpoint.fill(origin + "/deployments/chat/");
      await dialog.getByRole("button", { name: "Messages", exact: true }).click();
      await dialog.getByRole("button", { name: "Generate Content", exact: true }).click();
      await expect(effective).toContainText(origin + "/deployments/chat/messages");

      await endpoint.fill(origin + "?project=lab");
      await dialog.getByRole("button", { name: "Generate Content", exact: true }).click();
      await dialog.getByRole("button", { name: "Messages", exact: true }).click();
      await expect(effective).toBeVisible();
      await endpoint.fill(origin + "?alt=sse");
      await expect(effective).toHaveCount(0);

      await endpoint.fill(origin + "/lab/models/%7bmodel%7d:generateContent?version=1");
      await expect(dialog.getByRole("button", { name: "Generate Content", exact: true })).toHaveAttribute("aria-pressed", "true");
      await expect(effective).toContainText(/\/lab\/models\/(?:\{model\}|%7[bB]model%7[dD]):generateContent\?••••/);
      await expect(dialog.getByLabel("Authentication header")).toHaveText(/^x-goog-api-key:\s*[•*]+$/i);
    }));
});

test("select models across providers on mobile and retry only unsaved models", async ({ page }) => {
  await withTempDir("console-model-picker", directory =>
    withConsole(directory, "picker", join(directory, "gateway.db"), async (port, origin) => {
      const catalog: { id: string; name: string; models: { id: string }[] }[] = await request(port, "GET", "/console/api/v1/provider-catalog");
      const [first, second] = pickNonGoogleProviders(catalog);
      for (const id of [first.id, second.id]) {
        await request(port, "POST", "/console/api/v1/providers", { id, api_key: "fixture-key" }, { expect: 201 });
      }
      const models = first.models.map(m => m.id);
      // The longest ID only matches itself, even when the catalog contains versioned variants.
      const name = models.reduce((longest, id) => id.length > longest.length ? id : longest);
      await page.setViewportSize({ width: 390, height: 844 });
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("article", { name: first.name, exact: true }).getByRole("button", { name: /available/ }).click();
      const dialog = page.getByRole("dialog");
      const provider = dialog.getByRole("combobox", { name: "Provider", exact: true });
      await expect(provider).toHaveAttribute("data-value", first.id);
      await expect(provider).toContainText(first.name);
      const filter = dialog.getByRole("searchbox", { name: "Search or enter model ID…" });
      await filter.fill(name);
      await dialog.getByRole("button", { name: "Select all" }).click();
      await expect(dialog.getByRole("button", { name: "Add 1 model" })).toBeEnabled();
      await provider.click();
      await expect(dialog.getByRole("listbox")).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(dialog).toBeVisible();
      await expect(dialog.getByRole("listbox")).toHaveCount(0);
      await provider.click();
      await dialog.getByRole("textbox", { name: "Find a provider…" }).fill(second.name);
      await dialog.getByRole("option", { name: second.name, exact: true }).click();
      const unlisted = "fixture/mobile-model";
      await filter.fill(unlisted);
      await dialog.getByRole("checkbox", { name: /fixture\/mobile-model/ }).check();
      await dialog.getByRole("tab", { name: "From a provider" }).press("End");
      await expect(dialog.getByRole("tab", { name: "From a URL" })).toBeFocused();
      await dialog.getByRole("tab", { name: "From a URL" }).press("Home");
      await expect(dialog.getByRole("button", { name: "Add 2 models" })).toBeEnabled();
      expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);

      const posts: string[] = [];
      await page.route("**/console/api/v1/models", async route => {
        if (route.request().method() === "POST") {
          posts.push(route.request().postDataJSON().id);
          if (posts.length === 2) {
            await route.fulfill({ status: 503, json: { error: { message: "Fixture write interrupted" } } });
            return;
          }
        }
        await route.continue();
      });
      await dialog.getByRole("button", { name: "Add 2 models" }).click();
      await expect(dialog.getByRole("alert")).toContainText("Fixture write interrupted");
      await dialog.getByRole("button", { name: "Add 1 model" }).click();
      await expect(dialog).toHaveCount(0);
      expect(posts).toEqual([first.id + "/" + name, second.id + "/" + unlisted, second.id + "/" + unlisted]);
      const stored: { id: string }[] = await request(port, "GET", "/console/api/v1/models");
      expect(stored.map(row => row.id).sort()).toEqual([first.id + "/" + name, second.id + "/" + unlisted].sort());
    }));
});

async function verifyConsoleLogin(profile: BrowserContext, port: number, origin: string) {
  const first = " first console fixture ";
  const second = "replacement console fixture";
  const settings = await consolePage(profile);
  await settings.goto(origin + "/console/settings");
  await expect(settings.getByRole("heading", { name: "Console password" })).toBeVisible();
  const current = settings.getByLabel("Current password");
  const newPassword = settings.getByLabel("New password", { exact: true });
  const confirm = settings.getByLabel("Confirm new password");
  await expect(current).toHaveCount(0);
  await expect(settings.getByRole("button", { name: "Sign out" })).toHaveCount(0);
  await newPassword.fill(first);
  await confirm.fill("mismatch");
  await settings.getByRole("button", { name: "Set password" }).click();
  await expect(settings.getByRole("alert")).toContainText("match");

  const keys = await consolePage(profile);
  const deepLink = origin + "/console/keys?from=bookmark";
  const redirectedLink = origin + "/console/settings?from=bookmark#keys";
  await keys.goto(deepLink);
  await expect(keys).toHaveURL(redirectedLink);
  await keys.evaluate(() => { window.denyCopy = true; });
  await keys.getByRole("button", { name: "Copy key", exact: true }).click();
  const secret = keys.getByRole("dialog").getByLabel("Client key", { exact: true });
  await expect(secret).toBeVisible();
  const fixtureKey = await secret.innerText();
  await confirm.fill(first);
  await settings.getByRole("button", { name: "Set password" }).click();
  for (const tab of [settings, keys]) {
    await expect(tab.getByRole("heading", { name: "Sign in to OpenLynx" })).toBeVisible();
    await expect(tab.getByRole("navigation")).toHaveCount(0);
  }
  expect(await keys.locator("body").innerText()).not.toContain(fixtureKey);

  const reads: string[] = [];
  keys.on("request", req => {
    if (req.url().includes("/console/api/v1/")) reads.push(req.url().split("/api/v1/")[1]);
  });
  await keys.setViewportSize({ width: 390, height: 844 });
  const sessionPath = "**/console/api/v1/session";
  await keys.route(sessionPath, route => route.fulfill({ status: 503, json: { error: { code: "unavailable" } } }));
  await keys.reload();
  await expect(keys.getByRole("alert")).toContainText("Could not check console access");
  await keys.unroute(sessionPath);
  await keys.getByRole("button", { name: "Retry" }).click();
  await keys.getByRole("button", { name: "中文" }).click();
  await expect(keys.getByLabel("控制台密码")).toBeVisible();
  expect(await keys.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await keys.getByRole("button", { name: "EN", exact: true }).click();
  await submitLogin(keys, first.trim());
  await expect(keys.getByRole("alert")).toBeVisible();
  expect(new Set(reads)).toEqual(new Set(["session"]));
  await submitLogin(keys, first);
  const defaultKey = keys.getByRole("button", { name: "default", exact: true });
  await expect(defaultKey).toBeVisible();
  await expect(keys).toHaveURL(redirectedLink);
  expect(await keys.locator("body").innerText()).not.toContain(fixtureKey);

  await settings.reload();
  await current.fill("incorrect");
  await newPassword.fill(second);
  await confirm.fill(second);
  const change = settings.getByRole("button", { name: "Change password" });
  await change.click();
  await expect(settings.getByRole("alert")).toContainText("current password");
  await current.fill(first);
  await change.click();
  for (const tab of [settings, keys]) await expect(tab.getByLabel("Console password", { exact: true })).toBeVisible();
  await submitLogin(settings, first);
  await expect(settings.getByRole("alert")).toBeVisible();
  await submitLogin(settings, second);
  await expect(current).toHaveValue("");

  // Revoke the server session without sending the UI's cross-tab notification.
  const status = await settings.evaluate(async () => (await fetch("/console/api/v1/session", { method: "DELETE" })).status);
  expect(status).toBe(204);
  await settings.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(settings.getByLabel("Console password", { exact: true })).toBeVisible();
  await expect(current).toHaveCount(0);
  await expect(keys.getByLabel("Console password", { exact: true })).toBeVisible();
  const pending: Route[] = [];
  const keysPath = "**/console/api/v1/keys";
  await keys.route(keysPath, route => { pending.push(route); });
  await submitLogin(settings, second);
  await expect.poll(() => pending.length).toBe(1);
  // A new session must wait for its own response before showing cached key metadata.
  await expect(keys.locator("#keys").getByRole("status")).toHaveText("Loading…");
  await expect(defaultKey).toHaveCount(0);
  await pending[0].continue();
  await expect(defaultKey).toBeVisible();
  await settings.getByRole("button", { name: "Sign out" }).click();
  for (const tab of [settings, keys]) {
    await expect(tab.getByLabel("Console password", { exact: true })).toBeVisible();
    expect(await tab.evaluate(([a, b]) =>
      Object.values(localStorage).every(value => !value.includes(a) && !value.includes(b)), [first, second])).toBe(true);
  }

  await keys.unroute(keysPath);
  await submitLogin(settings, second);
  const remove = settings.getByRole("button", { name: "Remove password", exact: true });
  await remove.click();
  await expect(current).toBeFocused();
  await expect(newPassword).toHaveCount(0);
  await settings.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(change).toBeVisible();
  await remove.click();
  await current.fill("incorrect");
  await remove.click();
  await expect(settings.getByRole("alert")).toContainText("current password");
  await current.fill(second);
  await remove.click();
  await expect(settings.getByRole("button", { name: "Set password" })).toBeVisible();
  await expect(settings).toHaveURL(origin + "/console/settings");
  expect((await profile.cookies()).map(cookie => cookie.name)).not.toContain(`openlynx_console_${port}`);
  await expect(remove).toHaveCount(0);
  await expect(current).toHaveCount(0);
  await expect(defaultKey).toBeVisible();
  await expect(keys.getByRole("button", { name: "Sign out" })).toHaveCount(0);
}

test("password setup, rotation, revocation and removal synchronize two console tabs", async ({ context }) => {
  await withTempDir("console-login", async directory => {
    await withConsole(directory, "login", join(directory, "login.db"), (port, origin) =>
      verifyConsoleLogin(context, port, origin));
  });
});

test("models list filters by workload, shows capabilities, connects keys inline, and supports row actions", async ({ page }) => {
  await withTempDir("console-models-list", directory =>
    withConsole(directory, "models-list", join(directory, "gateway.db"), async (port, origin) => {
      // Connect xAI via the Built-in tab of Add provider before checking models list
      await page.goto(origin + "/console/models/providers");
      await page.getByRole("button", { name: "Add provider", exact: true }).click();
      const addDialog = page.getByRole("dialog");
      await addDialog.getByRole("searchbox", { name: "Find a provider…" }).fill("xai");
      await addDialog.getByRole("listitem").filter({ hasText: "xAI" }).click();
      await expect(addDialog).toHaveAccessibleName("Connect xAI");
      await addDialog.getByLabel("API Key", { exact: true }).fill("fixture-xai-key");
      await addDialog.getByRole("button", { name: "Save key", exact: true }).click();
      await addDialog.getByRole("button", { name: "Done", exact: true }).click();
      await expect(page.getByRole("article", { name: "xAI", exact: true })).toBeVisible();

      // Already-configured built-in providers are excluded from Add provider -> Built-in
      await page.getByRole("button", { name: "Add provider", exact: true }).click();
      await expect(addDialog.getByRole("listitem").filter({ hasText: "xAI" })).toHaveCount(0);
      await addDialog.getByRole("searchbox", { name: "Find a provider…" }).fill("xai");
      await expect(addDialog).toContainText("xAI is already configured");
      await addDialog.getByRole("button", { name: "Cancel", exact: true }).click();

      await request(port, "POST", "/console/api/v1/providers", {
        id: "openai", api_key: "fixture-openai-key",
      }, { expect: 201 });
      await request(port, "POST", "/console/api/v1/providers", {
        id: "google", api_key: "fixture-google-key",
      }, { expect: 201 });
      await request(port, "POST", "/console/api/v1/models", {
        id: "openai/gpt-4o-mini",
      }, { expect: 201 });
      await request(port, "POST", "/console/api/v1/models", {
        id: "google/gemini-decision-1", type: "decision",
      }, { expect: 201 });
      await request(port, "POST", "/console/api/v1/models", {
        id: "custom-chat", api_base: "https://lab.example/v1/chat/completions", api_key: "fixture-custom-key",
      }, { expect: 201 });

      await page.goto(origin + "/console/models");
      await expect(page.getByRole("table")).toHaveCount(1);
      await expect(page.getByRole("columnheader", { name: "Model name" })).toBeVisible();
      await expect(page.getByRole("columnheader", { name: "Provider" })).toBeVisible();
      await expect(page.getByRole("columnheader", { name: "Type" })).toBeVisible();
      await expect(page.getByRole("columnheader", { name: "Capabilities" })).toBeVisible();
      await expect(page.getByRole("cell", { name: "OpenAI", exact: true })).toBeVisible();
      await expect(page.getByRole("cell", { name: "Google", exact: true })).toBeVisible();
      await expect(page.getByRole("cell", { name: "Custom", exact: true })).toBeVisible();
      const filters = page.getByRole("group", { name: "Type" });
      await expect(filters).toBeVisible();
      await expect(filters.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
      await expect(filters.getByRole("button", { name: "All" })).toContainText("3");
      await expect(filters.getByRole("button", { name: "Chat" })).toContainText("2");
      await expect(filters.getByRole("button", { name: "Embedding" })).toContainText("0");
      await expect(filters.getByRole("button", { name: "Decision" })).toContainText("1");

      await expect(page.getByRole("cell", { name: "262K" })).toContainText("Vision");
      await expect(page.getByText("From provider", { exact: true })).toHaveCount(0);

      await filters.getByRole("button", { name: "Decision" }).click();
      await expect(filters.getByRole("button", { name: "Decision" })).toHaveAttribute("aria-pressed", "true");
      await expect(page.getByRole("button", { name: "gemini-decision-1", exact: true })).toBeVisible();
      await expect(page.getByRole("button", { name: "gpt-4o-mini", exact: true })).toHaveCount(0);

      await filters.getByRole("button", { name: "Embedding" }).click();
      await expect(page.getByText("No matches", { exact: true })).toBeVisible();
      await page.getByRole("button", { name: "Reset filters", exact: true }).click();
      await expect(filters.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
      await expect(page.getByRole("button", { name: "gpt-4o-mini", exact: true })).toBeVisible();

      const dialog = page.getByRole("dialog");
      await page.getByRole("button", { name: "Edit gemini-decision-1", exact: true }).click();
      await dialog.getByLabel("Model name", { exact: true }).fill("dec-alias");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "dec-alias", exact: true })).toBeVisible();

      await page.getByRole("button", { name: "Delete dec-alias", exact: true }).click();
      await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "dec-alias", exact: true })).toBeVisible();

      await page.getByRole("button", { name: "Delete dec-alias", exact: true }).click();
      await dialog.getByRole("button", { name: "Delete", exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "dec-alias", exact: true })).toHaveCount(0);

      await page.setViewportSize({ width: 390, height: 844 });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }));
});

test("connect local agents and inspect protocol cURL snippets", async ({ context }) => {
  await withTempDir("console-connect", async directory => {
    const database = join(directory, "console.db");
    const binDir = join(directory, ".local", "bin");
    await mkdir(binDir, { recursive: true });
    for (const bin of ["claude", "agy"]) {
      const p = join(binDir, bin);
      await writeFile(p, "#!/bin/sh\nexit 0\n");
      await chmod(p, 0o755);
    }

    await mkdir(join(directory, ".claude"), { recursive: true });
    await writeFile(
      join(directory, ".claude", "settings.json"),
      JSON.stringify({ hooks: { Stop: [] }, model: "sonnet" }, null, 2),
    );
    await mkdir(join(directory, ".codex"), { recursive: true });
    await writeFile(
      join(directory, ".codex", "config.toml"),
      "# user codex comment\nmodel = \"o3\"\n",
    );

    await withFixtureUpstream(upstream =>
      withConsole(directory, "connect", database, async (port, origin) => {
        await request(port, "POST", "/console/api/v1/models", {
          id: MODEL,
          api_base: upstream.url + "/v1/chat/completions",
          api_key: VENDOR_KEY,
        }, { expect: 201 });
        await request(port, "POST", "/console/api/v1/models", {
          id: "openlynx/fast-haiku",
          api_base: upstream.url + "/v1/chat/completions",
          api_key: VENDOR_KEY,
        }, { expect: 201 });
        await request(port, "POST", "/console/api/v1/mcps", {
          id: "github",
          url: upstream.url + "/tools",
          api_key: UPSTREAM,
          allowed_tools: ["hidden"],
        }, { expect: 201 });

        const { key: defaultKey } = await request(port, "POST", "/console/api/v1/key-secret", { id: "default" });
        const page = await consolePage(context);
        await page.goto(origin + "/console/connect");
        await expect(page.getByRole("heading", { name: "Connect", exact: true })).toBeVisible();

        // Client key selector is visible even when only 1 key exists
        const keySelect = page.getByRole("combobox", { name: "Client key", exact: true });
        await expect(keySelect).toBeVisible();
        await expect(keySelect).toContainText("default");

        // Create a second client key and verify we can select it in the cURL test toolbar
        await request(port, "POST", "/console/api/v1/keys", { id: "ci-test" }, { expect: 201 });
        const { key: ciKey } = await request(port, "POST", "/console/api/v1/key-secret", { id: "ci-test" });
        await page.getByRole("button", { name: "Refresh", exact: true }).click();
        await keySelect.click();
        await page.getByRole("option", { name: "ci-test", exact: true }).click();
        await expect(keySelect).toContainText("ci-test");

        const claudeCard = page.getByRole("article", { name: "Claude Code", exact: true });
        const codexCard = page.getByRole("article", { name: "Codex", exact: true });
        const agyCard = page.getByRole("article", { name: "Antigravity", exact: true });
        const opencodeCard = page.getByRole("article", { name: "OpenCode", exact: true });

        for (const card of [claudeCard, codexCard, agyCard]) {
          await expect(card).toContainText("Detected");
          await expect(card.getByRole("button", { name: "Connect", exact: true })).toBeEnabled();
        }
        await expect(opencodeCard).toContainText("Not installed");
        await expect(opencodeCard.getByRole("button", { name: "Connect", exact: true })).toBeDisabled();

        // Install OpenCode config and refresh
        await mkdir(join(directory, ".config", "opencode"), { recursive: true });
        await writeFile(
          join(directory, ".config", "opencode", "opencode.jsonc"),
          "{\n  // keep theme\n  \"theme\": \"dark\",\n}\n",
        );
        await page.getByRole("button", { name: "Refresh", exact: true }).click();
        await expect(opencodeCard).toContainText("Detected");
        await expect(opencodeCard.getByRole("button", { name: "Connect", exact: true })).toBeEnabled();

        // Protocol cURL explorer + Send test closed loop
        await page.getByRole("tab", { name: "Chat Completions", exact: true }).click();
        await page.getByRole("combobox", { name: "Model", exact: true }).click();
        await page.getByRole("option", { name: "fast-haiku", exact: true }).click();
        await page.getByRole("button", { name: "Copy snippet" }).click();
        const chatCurl = await page.evaluate(() => window.copiedText);
        expect(chatCurl).toContain("$OPENLYNX_CLIENT_KEY");
        expect(chatCurl).not.toContain("OPENLYNX_API_KEY");
        expect(chatCurl).toContain("fast-haiku");

        await page.getByRole("button", { name: "Send test", exact: true }).click();
        const testPanel = page.locator(".protocol-test-panel");
        await expect(testPanel).toContainText("HTTP 200");
        await expect(testPanel).toContainText(origin + "/v1/chat/completions");
        await expect(testPanel).toContainText("/v1/chat/completions");
        expect(await page.locator("body").innerText()).not.toContain(defaultKey);

        await page.getByRole("tab", { name: "Messages", exact: true }).click();
        await expect(page.getByText(origin + "/v1/messages", { exact: true })).toBeVisible();
        await expect(page.getByRole("combobox", { name: "Model", exact: true })).toContainText("fast-haiku");
        await page.getByRole("button", { name: "Copy snippet" }).click();
        expect(await page.evaluate(() => window.copiedText)).toContain("fast-haiku");
        await expect(testPanel).toHaveCount(0);

        await page.getByRole("tab", { name: "MCP", exact: true }).click();
        await expect(page.getByRole("tab", { name: "Streamable HTTP", exact: true })).toBeVisible();
        await expect(page.getByText(origin + "/mcp/github", { exact: true })).toBeVisible();
        await page.getByRole("button", { name: "Copy snippet" }).click();
        const mcpCurl = await page.evaluate(() => window.copiedText);
        expect(mcpCurl).toContain(origin + "/mcp/github");
        expect(mcpCurl).toContain("MCP-Protocol-Version: 2026-07-28");
        await page.getByRole("button", { name: "Send test", exact: true }).click();
        await expect(testPanel).toContainText("HTTP 200");
        await expect(testPanel).toContainText("hidden");
        expect(await page.locator("body").innerText()).not.toContain(ciKey);

        const dialog = page.getByRole("dialog");
        for (const card of [claudeCard, codexCard, agyCard, opencodeCard]) {
          await card.getByRole("button", { name: "Connect", exact: true }).click();
          await dialog.getByRole("checkbox", { name: "github" }).check();
          if (card === claudeCard) {
            await dialog.getByRole("button", { name: /Customize model tiers/ }).click();
            await dialog.getByRole("combobox", { name: "Haiku / fast tier", exact: true }).click();
            await page.getByRole("option", { name: "fast-haiku", exact: true }).click();
          }
          const previewBox = dialog.locator(".preview-files");
          await expect(previewBox).toContainText(origin);
          if (card === claudeCard) {
            const scrolled = await previewBox.evaluate(el => {
              const canScroll = el.scrollHeight > el.clientHeight;
              el.scrollTop = 120;
              return canScroll && el.scrollTop > 0;
            });
            expect(scrolled).toBe(true);
          }
          expect(await dialog.innerText()).not.toContain(ciKey);
          expect(await dialog.innerText()).not.toContain(defaultKey);
          await dialog.getByRole("button", { name: "Connect", exact: true }).click();
          await expect(dialog).toHaveCount(0);
          await expect(card).toContainText("Connected");
        }

        const claudeSettings = JSON.parse(await readFile(join(directory, ".claude", "settings.json"), "utf8"));
        expect(claudeSettings.hooks).toEqual({ Stop: [] });
        expect(claudeSettings.env.ANTHROPIC_BASE_URL).toBe(origin);
        expect(claudeSettings.env.ANTHROPIC_AUTH_TOKEN).toBe(ciKey);
        expect(claudeSettings.env.ANTHROPIC_MODEL).toBe(PUBLIC_MODEL);
        expect(claudeSettings.env.ANTHROPIC_DEFAULT_HAIKU_MODEL).toBe("fast-haiku");

        // Reopen Claude Code Manage dialog -> Haiku tier override is preloaded, and switching to MCP-only works
        await claudeCard.getByRole("button", { name: "Manage", exact: true }).click();
        await expect(dialog.getByRole("combobox", { name: "Haiku / fast tier", exact: true })).toContainText("fast-haiku");
        await dialog.getByRole("combobox", { name: "Default model", exact: true }).click();
        await page.getByRole("option", { name: "Do not configure (MCP only)", exact: true }).click();
        await dialog.getByRole("button", { name: "Save changes", exact: true }).click();
        await expect(dialog).toHaveCount(0);
        const mcpOnlyClaude = JSON.parse(await readFile(join(directory, ".claude", "settings.json"), "utf8"));
        expect(mcpOnlyClaude.env?.ANTHROPIC_BASE_URL).toBeUndefined();
        expect(mcpOnlyClaude.hooks).toEqual({ Stop: [] });

        const codexToml = await readFile(join(directory, ".codex", "config.toml"), "utf8");
        expect(codexToml).toContain("# user codex comment");
        expect(codexToml).toContain("model_provider = \"openlynx\"");
        expect(codexToml).toContain("[mcp_servers.github]");

        const agyGw = JSON.parse(await readFile(join(directory, ".gemini", "config", "config.json"), "utf8"));
        expect(agyGw.gateway.enabled).toBe(true);
        expect(agyGw.models.defaultModelId).toBe(PUBLIC_MODEL);

        const ocJson = JSON.parse(await readFile(join(directory, ".config", "opencode", "opencode.jsonc"), "utf8"));
        expect(ocJson.theme).toBe("dark");
        expect(ocJson.model).toBe("openlynx/" + PUBLIC_MODEL);
        expect(ocJson.mcp.github.type).toBe("remote");

        // Disconnect Codex and verify comment & previous model are restored
        await codexCard.getByRole("button", { name: "Manage", exact: true }).click();
        await dialog.getByRole("button", { name: "Disconnect", exact: true }).click();
        await expect(dialog).toHaveCount(0);
        await expect(codexCard).toContainText("Detected");
        const restoredCodex = await readFile(join(directory, ".codex", "config.toml"), "utf8");
        expect(restoredCodex).toContain("# user codex comment");
        expect(restoredCodex).toContain("model = \"o3\"");
        expect(restoredCodex).not.toContain("openlynx");

        await page.setViewportSize({ width: 390, height: 844 });
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.close();
      }, { PATH: `${binDir}:/usr/bin:/bin` }));
  });
});

test("inspect local agent and gateway usage on Usage page", async ({ context }) => {
  await withTempDir("console-usage", async directory => {
    const database = join(directory, "console.db");
    const nowIso = new Date().toISOString();

    // Seed Claude Code session with duplicate message.id + requestId across two content lines
    const claudeProj = join(directory, ".claude", "projects", "demo");
    await mkdir(claudeProj, { recursive: true });
    await writeFile(
      join(claudeProj, "s1.jsonl"),
      [
        JSON.stringify({
          timestamp: nowIso,
          sessionId: "s1",
          requestId: "r1",
          message: {
            id: "m1",
            model: "claude-haiku-4-5",
            usage: { input_tokens: 100, cache_creation_input_tokens: 20, cache_read_input_tokens: 80, output_tokens: 10 },
          },
        }),
        JSON.stringify({
          timestamp: nowIso,
          sessionId: "s1",
          requestId: "r1",
          message: {
            id: "m1",
            model: "claude-haiku-4-5",
            usage: { input_tokens: 100, cache_creation_input_tokens: 20, cache_read_input_tokens: 80, output_tokens: 25 },
          },
        }),
      ].join("\n") + "\n",
    );

    // Seed Codex session with cumulative + last_token_usage
    const codexDir = join(directory, ".codex", "sessions", "2026", "12", "21");
    await mkdir(codexDir, { recursive: true });
    await writeFile(
      join(codexDir, "rollout-1.jsonl"),
      [
        JSON.stringify({ timestamp: nowIso, type: "session_meta", payload: { id: "codex-1" } }),
        JSON.stringify({ timestamp: nowIso, type: "turn_context", payload: { model: "gpt-5.4-mini" } }),
        JSON.stringify({
          timestamp: nowIso,
          type: "event_msg",
          payload: {
            type: "token_count",
            info: {
              total_token_usage: { input_tokens: 300, cached_input_tokens: 150, output_tokens: 50 },
              last_token_usage: { input_tokens: 300, cached_input_tokens: 150, output_tokens: 50 },
            },
          },
        }),
      ].join("\n") + "\n",
    );

    // Seed Cline extension task session
    const clineDir = join(directory, ".cline", "tasks", "task-1");
    await mkdir(clineDir, { recursive: true });
    await writeFile(
      join(clineDir, "ui_messages.json"),
      JSON.stringify([
        {
          ts: Date.now(),
          type: "say",
          say: "api_req_started",
          modelInfo: { modelId: "deepseek-chat", providerId: "deepseek" },
          text: JSON.stringify({ tokensIn: 80, tokensOut: 20, cacheReads: 0, cacheWrites: 0 }),
        },
      ]),
    );

    // Seed OpenClaw session
    const openclawDir = join(directory, ".openclaw", "agents", "main", "sessions");
    await mkdir(openclawDir, { recursive: true });
    await writeFile(
      join(openclawDir, "oc-1.jsonl"),
      JSON.stringify({
        type: "message",
        message: {
          role: "assistant",
          model: "gpt-5.2",
          usage: { input: 40, output: 10 },
          timestamp: nowIso,
        },
      }) + "\n",
    );

    // Seed empty OpenCode message file (0 tokens -> must NOT appear in Usage filter bar)
    const emptyOpencodeDir = join(directory, ".local", "share", "opencode", "storage", "message");
    await mkdir(emptyOpencodeDir, { recursive: true });
    await writeFile(join(emptyOpencodeDir, "empty.json"), JSON.stringify({ role: "assistant" }));

    // Seed DeepSeek Harness session (including an old 400-day event to exercise "All" window bucketing)
    const dshDir = join(directory, ".dsh", "sessions", "proj", "dsh-1");
    await mkdir(dshDir, { recursive: true });
    const oldTs = Date.now() - 400 * 86_400_000;
    await writeFile(
      join(dshDir, "session.v4.jsonl"),
      [
        JSON.stringify({ type: "session", version: 4, id: "dsh-1", createdAt: oldTs }),
        JSON.stringify({
          type: "request/header",
          seq: 1,
          time: oldTs,
          data: { header: { config: { provider: "deepseek-official", model: "deepseek-reasoner" } } },
        }),
        JSON.stringify({
          type: "assistant/message",
          seq: 2,
          time: oldTs,
          data: { usage: { inputTokens: 20, outputTokens: 5 } },
        }),
        JSON.stringify({
          type: "assistant/message",
          seq: 3,
          time: Date.now(),
          data: { usage: { inputTokens: 60, outputTokens: 15 } },
        }),
      ].join("\n") + "\n",
    );

    await withFixtureUpstream(upstream =>
      withConsole(directory, "usage", database, async (port, origin) => {
        await request(port, "POST", "/console/api/v1/models", {
          id: MODEL,
          api_base: upstream.url + "/v1/chat/completions",
          api_key: VENDOR_KEY,
        }, { expect: 201 });
        const { key } = await request(port, "POST", "/console/api/v1/key-secret", { id: "default" });
        await request(port, "POST", "/v1/chat/completions", {
          model: PUBLIC_MODEL,
          messages: [{ role: "user", content: "private-usage-fixture" }],
        }, { key });
        await fetch(origin + "/favicon.ico");
        await fetch(origin + "/unknown-probe");
        await fetch(origin + "/v1/chat/completions", { method: "HEAD" });

        const page = await consolePage(context);
        // Overview: 4 global cards + Quick setup auto-hidden once provider, model, and request exist
        await page.goto(origin + "/console/");
        await expect(page.locator(".ov-stats")).toContainText("800");
        await expect(page.locator(".ov-stats")).toContainText("100% succeeded");
        await expect(page.getByRole("heading", { name: "Quick setup" })).toHaveCount(0);
        await page.locator(".ov-stats .metric-card").filter({ hasText: "Gateway tokens" }).locator(".metric-value").click();
        await expect(page).toHaveURL(/\/console\/usage\?tab=gateway$/);
        await expect(page.getByRole("tab", { name: "Gateway API", exact: true })).toHaveAttribute("aria-selected", "true");
        await expect(page.getByRole("cell", { name: PUBLIC_MODEL, exact: true })).toBeVisible();

        await page.getByRole("tab", { name: "Local Agents", exact: true }).click();
        await expect(page.getByRole("heading", { name: "Usage", exact: true })).toBeVisible();

        // Local Agents view: Claude(225) + Codex(350) + Cline(100) + OpenClaw(50) + DSH(75) = 800 tokens
        await expect(page.locator(".usage-table").getByText("Claude Code")).toBeVisible();
        await expect(page.locator(".usage-table").getByText("Codex")).toBeVisible();
        await expect(page.locator(".usage-table").getByText("Cline")).toBeVisible();
        await expect(page.locator(".usage-table").getByText("OpenClaw")).toBeVisible();
        await expect(page.locator(".usage-table").getByText("DeepSeek Harness")).toBeVisible();
        const agentFilters = page.getByRole("group", { name: "Agent" });
        await expect(agentFilters.getByRole("button", { name: "OpenCode", exact: true })).toHaveCount(0);
        await expect(agentFilters.getByRole("button", { name: "OpenClaw", exact: true })).toBeVisible();
        await expect(page.getByText("claude-haiku-4-5")).toBeVisible();
        await expect(page.getByText("gpt-5.4-mini")).toBeVisible();
        await expect(page.locator(".usage-stats")).toContainText("800");

        // Filter by OpenClaw under 7D and switch back to All agents
        await page.getByRole("button", { name: "7D", exact: true }).click();
        await agentFilters.getByRole("button", { name: "OpenClaw", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("50");
        await agentFilters.getByRole("button", { name: "All agents", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("800");

        // Seed a real OpenCode message and verify OpenCode name + SVG icon + 7D filter roundtrip
        await writeFile(
          join(emptyOpencodeDir, "oc-real.json"),
          JSON.stringify({
            id: "msg-oc-1",
            sessionID: "oc-sess-1",
            role: "assistant",
            modelID: "gpt-5.2",
            providerID: "openai",
            time: { created: Date.now() },
            tokens: { input: 30, output: 20 },
          }),
        );
        await page.getByRole("button", { name: "Refresh", exact: true }).click();
        const opencodeBtn = agentFilters.getByRole("button", { name: "OpenCode", exact: true });
        await expect(opencodeBtn).toBeVisible();
        await expect(opencodeBtn.locator('svg[viewBox="0 0 240 300"]')).toHaveCount(1);
        await opencodeBtn.click();
        await expect(page.locator(".usage-stats")).toContainText("50");
        await agentFilters.getByRole("button", { name: "All agents", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("850");
        await page.getByRole("button", { name: "30D", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("850");

        // Switching to "All" window aggregates >180 days cleanly without horizontal page overflow
        await page.getByRole("button", { name: "All", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("875");
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.getByRole("button", { name: "30D", exact: true }).click();
        await expect(page.locator(".usage-stats")).toContainText("850");

        // Deleting a local session file preserves its archived usage in SQLite
        await rm(join(claudeProj, "s1.jsonl"));
        await page.reload();
        await expect(page.locator(".usage-stats")).toContainText("850");

        // Verify Local Agents | Gateway API segmented switcher matches shared .resource-tabs styling
        const agentsTab = page.getByRole("tab", { name: "Local Agents", exact: true });
        const gatewayTab = page.getByRole("tab", { name: "Gateway API", exact: true });
        await expect(agentsTab).toBeVisible();
        await expect(gatewayTab).toBeVisible();
        await expect(agentsTab).toHaveAttribute("aria-selected", "true");
        await expect(gatewayTab).toHaveAttribute("aria-selected", "false");
        const agentsBox = await agentsTab.boundingBox();
        const gatewayBox = await gatewayTab.boundingBox();
        expect(agentsBox?.width ?? 0).toBeGreaterThanOrEqual(80);
        expect(agentsBox?.height ?? 0).toBeGreaterThanOrEqual(26);
        expect(gatewayBox?.width ?? 0).toBeGreaterThanOrEqual(80);
        expect(gatewayBox?.height ?? 0).toBeGreaterThanOrEqual(26);
        expect(await agentsTab.evaluate(el => getComputedStyle(el).paddingLeft)).toBe("12px");
        expect(await agentsTab.evaluate(el => getComputedStyle(el).backgroundColor)).not.toBe(
          await gatewayTab.evaluate(el => getComputedStyle(el).backgroundColor),
        );

        // Switch to Gateway API tab
        await gatewayTab.click();
        await expect(gatewayTab).toHaveAttribute("aria-selected", "true");
        await expect(page.getByRole("cell", { name: PUBLIC_MODEL, exact: true })).toBeVisible();
        await expect(page.locator(".usage-table")).not.toContainText("unknown");
        await expect(page.locator(".usage-stats")).toContainText("100% succeeded");

        // Verify Logs keeps recognized 405 errors with localized usage state and no horizontal overflow
        await page.goto(origin + "/console/logs");
        const errorRow = page.locator("tbody tr").filter({ hasText: "405" });
        await expect(errorRow).toHaveCount(1);
        await expect(errorRow).toContainText("Unresolved");
        await expect(page.locator("tbody tr")).toHaveCount(2);
        await errorRow.click();
        const detail = page.getByRole("dialog", { name: "Request details" });
        await expect(detail.locator("dl div").filter({ hasText: "Token usage" }).locator("dd")).toHaveText("Not attempted");
        expect(
          await page.locator(".logs-table-pane .table-scroll").evaluate(el => el.scrollWidth <= el.clientWidth),
        ).toBe(true);
        await page.goto(origin + "/console/settings");
        await expect(page.getByRole("link", { name: "lemconn/openlynx", exact: true })).toHaveAttribute(
          "href",
          "https://github.com/lemconn/openlynx",
        );
        await page.goto(origin + "/console/usage");

        await page.setViewportSize({ width: 390, height: 844 });
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.close();
      }));
  });
});

test("connect built-in Azure AI Foundry with endpoint and route OpenAI + Anthropic auth headers", async ({ context }) => {
  await withTempDir("console-azure-foundry", async directory => {
    const database = join(directory, "console.db");
    const recorded: Array<{ url: string | undefined; headers: Record<string, string | string[] | undefined> }> = [];
    await withUpstream((req, res) => {
      recorded.push({ url: req.url, headers: { ...req.headers } });
      if (req.url === "/openai/v1/chat/completions") {
        replyJson(res, {
          id: "chatcmpl-az-1",
          object: "chat.completion",
          created: 1,
          model: "gpt-5.2",
          choices: [{ index: 0, message: { role: "assistant", content: "azure-openai-ok" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 3, completion_tokens: 2, total_tokens: 5 },
        });
        return;
      }
      if (req.url === "/anthropic/v1/messages") {
        replyJson(res, {
          id: "msg_az_1",
          type: "message",
          role: "assistant",
          model: "claude-sonnet-4-6",
          content: [{ type: "text", text: "azure-claude-ok" }],
          stop_reason: "end_turn",
          usage: { input_tokens: 3, output_tokens: 2 },
        });
        return;
      }
      res.writeHead(404).end();
    }, async upstreamOrigin => {
      await withConsole(directory, "console-azure", database, async (port, origin) => {
        const page = await consolePage(context);
        const errors: string[] = [];
        page.on("pageerror", error => { errors.push(String(error)); });
        try {
          await page.goto(origin + "/console/models/providers");
          await page.getByRole("searchbox").fill("Azure");
          const card = page.locator("article.provider-card").filter({ hasText: "Azure AI Foundry" });
          await expect(card).toBeVisible();
          await card.getByRole("button", { name: "Connect" }).click();

          const dialog = page.getByRole("dialog");
          await expect(dialog.getByLabel("Upstream URL")).toBeVisible();
          await expect(dialog.getByLabel("API key")).toBeVisible();
          await dialog.getByLabel("Upstream URL").fill(upstreamOrigin);
          await dialog.getByLabel("API key").fill("az-test-secret");
          await dialog.getByRole("button", { name: "Save key" }).click();
          await expect(dialog).toContainText("API Key saved");
          await dialog.getByRole("button", { name: "Done" }).click();
          await expect(dialog).toHaveCount(0);

          // Edit uses the built-in configurable form (Upstream URL + API key, not custom Name/API picker) and retains key on same origin.
          await card.getByRole("button", { name: "Manage" }).click();
          await dialog.getByRole("button", { name: "Edit" }).click();
          await expect(dialog.getByLabel("Upstream URL")).toHaveValue(upstreamOrigin);
          await expect(dialog.getByLabel("Name", { exact: true })).toHaveCount(0);
          await expect(dialog.getByLabel("API key")).toHaveValue("");
          await dialog.getByRole("button", { name: "Save", exact: true }).click();
          await expect(dialog).toHaveCount(0);

          // Add Azure OpenAI + Claude models through the catalog picker.
          await card.locator("button.catalog-link").click();
          const modelSearch = dialog.getByLabel("Search or enter model ID…");
          await modelSearch.fill("gpt-5.2");
          await dialog.getByLabel("gpt-5.2", { exact: true }).check();
          await modelSearch.fill("claude-sonnet-4-6");
          await dialog.getByLabel("claude-sonnet-4-6", { exact: true }).check();
          await dialog.getByRole("button", { name: /Add 2 models/i }).click();
          await expect(dialog).toHaveCount(0);

          const key = (await request(port, "POST", "/console/api/v1/key-secret", { id: "default" })).key;

          const chat = await request(port, "POST", "/v1/chat/completions", {
            model: "gpt-5.2",
            messages: [{ role: "user", content: "hi" }],
          }, { key });
          expect(chat.choices[0].message.content).toBe("azure-openai-ok");

          const messages = await request(port, "POST", "/v1/messages", {
            model: "claude-sonnet-4-6",
            max_tokens: 16,
            messages: [{ role: "user", content: "hi" }],
          }, { key });
          expect(messages.content[0].text).toBe("azure-claude-ok");

          expect(recorded).toHaveLength(2);
          expect(recorded[0].url).toBe("/openai/v1/chat/completions");
          expect(recorded[0].headers["api-key"]).toBe("az-test-secret");
          expect(recorded[0].headers["authorization"]).toBeUndefined();

          expect(recorded[1].url).toBe("/anthropic/v1/messages");
          expect(recorded[1].headers["x-api-key"]).toBe("az-test-secret");
          expect(recorded[1].headers["anthropic-version"]).toBe("2023-06-01");
          expect(recorded[1].headers["api-key"]).toBeUndefined();

          expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
          expect(errors).toEqual([]);
        } finally {
          await page.close();
        }
      });
    });
  });
});

test("connect built-in Google Vertex AI in Express Mode and custom project endpoint", async ({ context }) => {
  await withTempDir("console-vertex-ai", async directory => {
    const database = join(directory, "console.db");
    const recorded: Array<{ url: string | undefined; headers: Record<string, string | string[] | undefined> }> = [];
    await withUpstream((req, res) => {
      recorded.push({ url: req.url, headers: { ...req.headers } });
      if (req.url === "/v1/projects/demo-proj/locations/us-central1/publishers/google/models/gemini-3-flash-preview:generateContent") {
        replyJson(res, {
          candidates: [{
            content: { role: "model", parts: [{ text: "vertex-ok" }] },
            finishReason: "STOP",
          }],
          usageMetadata: { promptTokenCount: 4, candidatesTokenCount: 2, totalTokenCount: 6 },
        });
        return;
      }
      res.writeHead(404).end();
    }, async upstreamOrigin => {
      await withConsole(directory, "console-vertex", database, async (port, origin) => {
        const page = await consolePage(context);
        const errors: string[] = [];
        page.on("pageerror", error => { errors.push(String(error)); });
        try {
          await page.goto(origin + "/console/models/providers");
          await page.getByRole("searchbox").fill("Vertex");
          const card = page.locator("article.provider-card").filter({ hasText: "Google Vertex AI" });
          await expect(card).toBeVisible();
          await card.getByRole("button", { name: "Connect" }).click();

          // Express Mode: leave Upstream URL (optional) blank and save API key only.
          const dialog = page.getByRole("dialog");
          await expect(dialog.getByLabel("Upstream URL (optional)")).toBeVisible();
          await dialog.getByLabel("API key").fill("vertex-express-secret");
          await dialog.getByRole("button", { name: "Save key" }).click();
          await expect(dialog).toContainText("API Key saved");
          await dialog.getByRole("button", { name: "Done" }).click();
          await expect(dialog).toHaveCount(0);

          // Edit in Express Mode without re-entering API key retains the secret.
          await card.getByRole("button", { name: "Manage" }).click();
          await dialog.getByRole("button", { name: "Edit" }).click();
          await expect(dialog.getByLabel("Upstream URL (optional)")).toHaveValue("");
          await expect(dialog.getByLabel("Name", { exact: true })).toHaveCount(0);
          await dialog.getByRole("button", { name: "Save", exact: true }).click();
          await expect(dialog).toHaveCount(0);

          // Switch to custom project/region endpoint with a new key.
          await card.getByRole("button", { name: "Manage" }).click();
          await dialog.getByRole("button", { name: "Edit" }).click();
          await dialog.getByLabel("Upstream URL (optional)").fill(
            `${upstreamOrigin}/v1/projects/demo-proj/locations/us-central1`,
          );
          await dialog.getByLabel("API key").fill("vertex-test-secret");
          await dialog.getByRole("button", { name: "Save", exact: true }).click();
          await expect(dialog).toHaveCount(0);

          // Add gemini-3-flash-preview from catalog and call /v1/chat/completions.
          await card.locator("button.catalog-link").click();
          const modelSearch = dialog.getByLabel("Search or enter model ID…");
          await modelSearch.fill("gemini-3-flash-preview");
          await dialog.getByLabel("gemini-3-flash-preview", { exact: true }).check();
          await dialog.getByRole("button", { name: /Add 1 model/i }).click();
          await expect(dialog).toHaveCount(0);

          const key = (await request(port, "POST", "/console/api/v1/key-secret", { id: "default" })).key;
          const chat = await request(port, "POST", "/v1/chat/completions", {
            model: "gemini-3-flash-preview",
            messages: [{ role: "user", content: "hi" }],
          }, { key });
          expect(chat.choices[0].message.content).toBe("vertex-ok");

          expect(recorded).toHaveLength(1);
          expect(recorded[0].url).toBe(
            "/v1/projects/demo-proj/locations/us-central1/publishers/google/models/gemini-3-flash-preview:generateContent",
          );
          expect(recorded[0].headers["x-goog-api-key"]).toBe("vertex-test-secret");
          expect(recorded[0].headers["authorization"]).toBeUndefined();

          expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
          expect(errors).toEqual([]);
        } finally {
          await page.close();
        }
      });
    });
  });
});

test("connect built-in Amazon Bedrock with default and custom endpoint and route OpenAI + Anthropic auth headers", async ({ context }) => {
  await withTempDir("console-bedrock", async directory => {
    const database = join(directory, "console.db");
    const recorded: Array<{ url: string | undefined; headers: Record<string, string | string[] | undefined> }> = [];
    await withUpstream((req, res) => {
      recorded.push({ url: req.url, headers: { ...req.headers } });
      if (req.url === "/openai/v1/chat/completions") {
        replyJson(res, {
          id: "chatcmpl-br-1",
          object: "chat.completion",
          created: 1,
          model: "openai.gpt-5.4",
          choices: [{ index: 0, message: { role: "assistant", content: "bedrock-openai-ok" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 3, completion_tokens: 2, total_tokens: 5 },
        });
        return;
      }
      if (req.url === "/anthropic/v1/messages") {
        replyJson(res, {
          id: "msg_br_1",
          type: "message",
          role: "assistant",
          model: "anthropic.claude-sonnet-5",
          content: [{ type: "text", text: "bedrock-claude-ok" }],
          stop_reason: "end_turn",
          usage: { input_tokens: 3, output_tokens: 2 },
        });
        return;
      }
      res.writeHead(404).end();
    }, async upstreamOrigin => {
      await withConsole(directory, "console-bedrock", database, async (port, origin) => {
        const page = await consolePage(context);
        const errors: string[] = [];
        page.on("pageerror", error => { errors.push(String(error)); });
        try {
          await page.goto(origin + "/console/models/providers");

          // Verify inline Add Models connect form places Upstream URL on a full-width top row above API Key + Save key.
          await page.getByRole("button", { name: "Add models" }).click();
          const dialog = page.getByRole("dialog");
          await dialog.locator(".picker-providers").getByRole("searchbox").fill("Bedrock");
          await dialog.getByRole("button", { name: "Amazon Bedrock", exact: true }).click();
          const inlineConnect = dialog.locator(".picker-connect");
          const urlBox = await inlineConnect.getByLabel("Upstream URL (optional)").boundingBox();
          const keyBox = await inlineConnect.getByLabel("API key").boundingBox();
          const saveBtnBox = await inlineConnect.getByRole("button", { name: "Save key" }).boundingBox();
          expect(urlBox && keyBox && saveBtnBox).toBeTruthy();
          expect(urlBox!.y + urlBox!.height).toBeLessThanOrEqual(keyBox!.y);
          expect(urlBox!.width).toBeGreaterThan(keyBox!.width);
          expect(Math.abs((keyBox!.y + keyBox!.height) - (saveBtnBox!.y + saveBtnBox!.height))).toBeLessThanOrEqual(2);
          expect(saveBtnBox!.x).toBeGreaterThanOrEqual(keyBox!.x + keyBox!.width);
          await dialog.getByRole("button", { name: "Cancel" }).click();
          await expect(dialog).toHaveCount(0);

          await page.getByRole("searchbox").fill("Bedrock");
          const card = page.locator("article.provider-card").filter({ hasText: "Amazon Bedrock" });
          await expect(card).toBeVisible();
          await card.getByRole("button", { name: "Connect" }).click();

          // Default us-east-1: leave Upstream URL (optional) blank and save API key only.
          await expect(dialog.getByLabel("Upstream URL (optional)")).toBeVisible();
          await dialog.getByLabel("API key").fill("bedrock-default-secret");
          await dialog.getByRole("button", { name: "Save key" }).click();
          await expect(dialog).toContainText("API Key saved");
          await dialog.getByRole("button", { name: "Done" }).click();
          await expect(dialog).toHaveCount(0);

          // Edit with blank URL retains the secret.
          await card.getByRole("button", { name: "Manage" }).click();
          await dialog.getByRole("button", { name: "Edit" }).click();
          await expect(dialog.getByLabel("Upstream URL (optional)")).toHaveValue("");
          await expect(dialog.getByLabel("Name", { exact: true })).toHaveCount(0);
          await dialog.getByRole("button", { name: "Save", exact: true }).click();
          await expect(dialog).toHaveCount(0);

          // Switch to custom regional/mock endpoint with a new key.
          await card.getByRole("button", { name: "Manage" }).click();
          await dialog.getByRole("button", { name: "Edit" }).click();
          await dialog.getByLabel("Upstream URL (optional)").fill(upstreamOrigin);
          await dialog.getByLabel("API key").fill("bedrock-test-secret");
          await dialog.getByRole("button", { name: "Save", exact: true }).click();
          await expect(dialog).toHaveCount(0);

          // Add OpenAI + Claude models from Amazon Bedrock catalog.
          await card.locator("button.catalog-link").click();
          const modelSearch = dialog.getByLabel("Search or enter model ID…");
          await modelSearch.fill("openai.gpt-5.4");
          await dialog.getByLabel("openai.gpt-5.4", { exact: true }).check();
          await modelSearch.fill("anthropic.claude-sonnet-5");
          await dialog.getByLabel("anthropic.claude-sonnet-5", { exact: true }).check();
          await dialog.getByRole("button", { name: /Add 2 models/i }).click();
          await expect(dialog).toHaveCount(0);

          const key = (await request(port, "POST", "/console/api/v1/key-secret", { id: "default" })).key;

          const chat = await request(port, "POST", "/v1/chat/completions", {
            model: "openai.gpt-5.4",
            messages: [{ role: "user", content: "hi" }],
          }, { key });
          expect(chat.choices[0].message.content).toBe("bedrock-openai-ok");

          const messages = await request(port, "POST", "/v1/messages", {
            model: "anthropic.claude-sonnet-5",
            max_tokens: 16,
            messages: [{ role: "user", content: "hi" }],
          }, { key });
          expect(messages.content[0].text).toBe("bedrock-claude-ok");

          expect(recorded).toHaveLength(2);
          expect(recorded[0].url).toBe("/openai/v1/chat/completions");
          expect(recorded[0].headers["authorization"]).toBe("Bearer bedrock-test-secret");

          expect(recorded[1].url).toBe("/anthropic/v1/messages");
          expect(recorded[1].headers["x-api-key"]).toBe("bedrock-test-secret");
          expect(recorded[1].headers["anthropic-version"]).toBe("2023-06-01");
          expect(recorded[1].headers["authorization"]).toBeUndefined();

          expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
          expect(errors).toEqual([]);
        } finally {
          await page.close();
        }
      });
    });
  });
});

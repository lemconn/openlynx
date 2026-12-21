import { useState, type ReactNode } from "react";
import { Copy as CopyIcon } from "lucide-react";
import type { ModelWorkload } from "@/shared/api";
import type { Copy } from "@/shared/i18n";
import { useToast } from "@/ui/toast-context";

type LlmSnip = "cURL" | "Python" | "Claude Code" | "Codex CLI";

function renderLlmSnippet(
  tab: LlmSnip,
  origin: string,
  model: string,
  workload: ModelWorkload,
): { text: string; node: ReactNode } {
  const key = "$OPENLYNX_CLIENT_KEY";
  if (workload === "decision") {
    if (tab === "Python") {
      const text = `import requests\n\nreply = requests.post(\n    "${origin}/v1/systemone",\n    headers={"Authorization": f"Bearer ${key}"},\n    json={\n        "model": "${model}",\n        "state": "Requesting a refund for a duplicate charge.",\n        "questions": {"refund": {"type": "noul", "instructions": "Is this a refund request?"}},\n    },\n).json()`;
      return {
        text,
        node: (
          <>
            <span className="t-k">import</span> requests{"\n\n"}
            reply = requests.<span className="t-f">post</span>({"\n"}
            {"    "}<span className="t-s">"{origin}/v1/systemone"</span>,{"\n"}
            {"    "}headers=&#123;<span className="t-s">"Authorization"</span>: <span className="t-s">f"Bearer <span className="t-v">{key}</span>"</span>&#125;,{"\n"}
            {"    "}json=&#123;{"\n"}
            {"        "}<span className="t-s">"model"</span>: <span className="t-s">"{model}"</span>,{"\n"}
            {"        "}<span className="t-s">"state"</span>: <span className="t-s">"Requesting a refund for a duplicate charge."</span>,{"\n"}
            {"        "}<span className="t-s">"questions"</span>: &#123;<span className="t-s">"refund"</span>: &#123;<span className="t-s">"type"</span>: <span className="t-s">"noul"</span>, <span className="t-s">"instructions"</span>: <span className="t-s">"Is this a refund request?"</span>&#125;&#125;,{"\n"}
            {"    "}&#125;,{"\n"}).<span className="t-f">json</span>()
          </>
        ),
      };
    }
    const payload = `{"model": "${model}", "state": "Hello", "questions": {"ok": {"type": "noul", "instructions": "Is this valid?"}}}`;
    const text = `curl ${origin}/v1/systemone \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '${payload}'`;
    return {
      text,
      node: (
        <>
          <span className="t-f">curl</span> {origin}/v1/systemone \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{payload}'</span>
        </>
      ),
    };
  }
  if (workload === "embedding") {
    if (tab === "Python") {
      const text = `from openai import OpenAI\n\nclient = OpenAI(base_url="${origin}/v1", api_key="${key}")\nreply = client.embeddings.create(\n    model="${model}",\n    input="Hello",\n)`;
      return {
        text,
        node: (
          <>
            <span className="t-k">from</span> openai <span className="t-k">import</span> OpenAI{"\n\n"}
            client = <span className="t-f">OpenAI</span>(base_url=<span className="t-s">"{origin}/v1"</span>, api_key=<span className="t-s">"<span className="t-v">{key}</span>"</span>){"\n"}
            reply = client.embeddings.<span className="t-f">create</span>({"\n"}
            {"    "}model=<span className="t-s">"{model}"</span>,{"\n"}
            {"    "}input=<span className="t-s">"Hello"</span>,{"\n"})
          </>
        ),
      };
    }
    const text = `curl ${origin}/v1/embeddings \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model": "${model}", "input": "Hello"}'`;
    return {
      text,
      node: (
        <>
          <span className="t-f">curl</span> {origin}/v1/embeddings \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
          {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
          {"  "}<span className="t-k">-d</span> <span className="t-s">'{`{"model": "${model}", "input": "Hello"}`}'</span>
        </>
      ),
    };
  }
  if (tab === "Python") {
    const text = `from openai import OpenAI\n\nclient = OpenAI(base_url="${origin}/v1", api_key="${key}")\nreply = client.chat.completions.create(\n    model="${model}",\n    messages=[{"role": "user", "content": "Hello"}],\n)`;
    return {
      text,
      node: (
        <>
          <span className="t-k">from</span> openai <span className="t-k">import</span> OpenAI{"\n\n"}
          client = <span className="t-f">OpenAI</span>(base_url=<span className="t-s">"{origin}/v1"</span>, api_key=<span className="t-s">"<span className="t-v">{key}</span>"</span>){"\n"}
          reply = client.chat.completions.<span className="t-f">create</span>({"\n"}
          {"    "}model=<span className="t-s">"{model}"</span>,{"\n"}
          {"    "}messages=[&#123;<span className="t-s">"role"</span>: <span className="t-s">"user"</span>, <span className="t-s">"content"</span>: <span className="t-s">"Hello"</span>&#125;],{"\n"})
        </>
      ),
    };
  }
  if (tab === "Claude Code") {
    const text = `export ANTHROPIC_BASE_URL=${origin}\nexport ANTHROPIC_AUTH_TOKEN=${key}\nclaude --model ${model}`;
    return {
      text,
      node: (
        <>
          <span className="t-k">export</span> ANTHROPIC_BASE_URL=<span className="t-s">{origin}</span>{"\n"}
          <span className="t-k">export</span> ANTHROPIC_AUTH_TOKEN=<span className="t-v">{key}</span>{"\n"}
          <span className="t-f">claude</span> <span className="t-k">--model</span> {model}
        </>
      ),
    };
  }
  if (tab === "Codex CLI") {
    const text = `[model_providers.openlynx]\nname = "OpenLynx"\nbase_url = "${origin}/v1"\nenv_key = "OPENLYNX_CLIENT_KEY"`;
    return {
      text,
      node: (
        <>
          <span className="t-k">[model_providers.openlynx]</span>{"\n"}
          name = <span className="t-s">"OpenLynx"</span>{"\n"}
          base_url = <span className="t-s">"{origin}/v1"</span>{"\n"}
          env_key = <span className="t-s">"OPENLYNX_CLIENT_KEY"</span>
        </>
      ),
    };
  }
  const text = `curl ${origin}/v1/chat/completions \\\n  -H "Authorization: Bearer ${key}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model": "${model}", "messages": [{"role": "user", "content": "Hello"}]}'`;
  return {
    text,
    node: (
      <>
        <span className="t-f">curl</span> {origin}/v1/chat/completions \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Authorization: Bearer <span className="t-v">{key}</span>"</span> \{"\n"}
        {"  "}<span className="t-k">-H</span> <span className="t-s">"Content-Type: application/json"</span> \{"\n"}
        {"  "}<span className="t-k">-d</span> <span className="t-s">'{`{"model": "${model}", "messages": [{"role": "user", "content": "Hello"}]}`}'</span>
      </>
    ),
  };
}

export function LlmSnippetBox({
  origin,
  model,
  c,
  workload = "chat",
  tabs = ["cURL", "Python", "Claude Code", "Codex CLI"],
}: {
  origin: string;
  model: string;
  c: Copy;
  workload?: ModelWorkload;
  tabs?: readonly LlmSnip[];
}) {
  const effectiveTabs = workload === "embedding" || workload === "decision"
    ? tabs.filter(t => t === "cURL" || t === "Python")
    : tabs;
  const [llmTab, setLlmTab] = useState<LlmSnip>(effectiveTabs[0] ?? "cURL");
  const activeTab = effectiveTabs.includes(llmTab) ? llmTab : (effectiveTabs[0] ?? "cURL");
  const notify = useToast();
  const snippet = renderLlmSnippet(activeTab, origin, model, workload);
  return (
    <div className="code-box">
      <div className="code-tabs" role="tablist" aria-label={c.clientSnippets}>
        {effectiveTabs.map(tab => (
          <button key={tab} type="button" role="tab" aria-selected={activeTab === tab} onClick={() => setLlmTab(tab)}>
            {tab}
          </button>
        ))}
        <button
          type="button"
          className="icon-button sm copy-snip"
          aria-label={c.copySnippet}
          onClick={() => {
            navigator.clipboard?.writeText(snippet.text).then(() => notify(c.snippetCopied)).catch(() => {});
          }}
        >
          <CopyIcon />
        </button>
      </div>
      <pre>{snippet.node}</pre>
    </div>
  );
}

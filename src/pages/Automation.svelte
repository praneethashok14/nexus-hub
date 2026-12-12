<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { app } from "../lib/state.svelte";
  import { api, type Rule, type Trigger, type Act, type Action, type LogEntry, type ProviderInfo } from "../lib/api";
  import { ago, dateTime } from "../lib/format";
  import { confirmAsk } from "../lib/dialogs";
  import Icon from "../components/Icon.svelte";

  let { active }: { active: boolean } = $props();
  let rules = $state<Rule[]>([]);
  let log = $state<LogEntry[]>([]);
  let actions = $state<Action[]>([]);
  let providers = $state<ProviderInfo[]>([]);
  let aiModels = $state<Record<string, string[]>>({});
  const modelsFor = (pid: string) => aiModels[pid || app.settings?.ai.default_provider || ""] ?? [];
  // Load the model list for the provider of the Ask AI action being edited.
  $effect(() => {
    const a = editing?.action;
    if (a?.type !== "ai_prompt") return;
    const id = a.provider || app.settings?.ai.default_provider || "";
    if (!id || aiModels[id]) return;
    aiModels[id] = [];
    api.aiModels(id).then((m) => (aiModels[id] = m)).catch(() => {});
  });
  let editing = $state<Rule | null>(null);

  const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
  const TRIGGERS: Record<Trigger["type"], { label: string; make: () => Trigger }> = {
    daily: { label: "Every day at a time", make: () => ({ type: "daily", time: "09:00", days: [] }) },
    interval: { label: "Every few minutes", make: () => ({ type: "interval", minutes: 60 }) },
    startup: { label: "When NEXUS starts", make: () => ({ type: "startup" }) },
    battery_below: { label: "Battery drops below", make: () => ({ type: "battery_below", percent: 20 }) },
    cpu_above: { label: "CPU stays above", make: () => ({ type: "cpu_above", percent: 90, minutes: 2 }) },
  };
  const ACTS: Record<Act["type"], { label: string; make: () => Act }> = {
    notify: { label: "Show a notification", make: () => ({ type: "notify", title: "", body: "" }) },
    run_action: { label: "Run a quick action", make: () => ({ type: "run_action", action_id: "" }) },
    command: { label: "Run a command", make: () => ({ type: "command", command: "", notify_output: false }) },
    ai_prompt: { label: "Ask AI and notify the answer", make: () => ({ type: "ai_prompt", provider: "", model: "", prompt: "" }) },
  };

  async function load() {
    [rules, log] = await Promise.all([api.autoList(), api.autoLog(100)]).catch(() => [[], []] as [Rule[], LogEntry[]]);
  }
  $effect(() => {
    if (!active) return;
    load();
    api.actionsList().then((a) => (actions = a));
    api.aiProviders().then((p) => (providers = p));
    const un = listen("automation-ran", load);
    return () => {
      un.then((f) => f());
    };
  });

  function describe(r: Rule): string {
    const t = r.trigger;
    const when =
      t.type === "daily" ? `Every ${t.days.length && t.days.length < 7 ? t.days.map((d) => DAYS[d]).join(", ") : "day"} at ${t.time}`
      : t.type === "interval" ? `Every ${t.minutes} min`
      : t.type === "startup" ? "When NEXUS starts"
      : t.type === "battery_below" ? `Battery below ${t.percent}%`
      : `CPU above ${t.percent}% for ${t.minutes} min`;
    const a = r.action;
    const what =
      a.type === "notify" ? `notify “${a.title}”`
      : a.type === "run_action" ? `run “${actions.find((x) => x.id === a.action_id)?.name ?? a.action_id}”`
      : a.type === "command" ? `run ${a.command}`
      : `ask AI “${a.prompt.slice(0, 40)}${a.prompt.length > 40 ? "…" : ""}”`;
    return `${when} → ${what}`;
  }

  function newRule() {
    editing = { id: "", name: "", enabled: true, trigger: TRIGGERS.daily.make(), action: ACTS.notify.make(), last_run: null };
  }
  async function save() {
    if (!editing) return;
    const r = await app.attempt(() => api.autoSave($state.snapshot(editing!) as Rule), "Rule saved");
    if (r) {
      editing = null;
      load();
    }
  }
  async function toggle(r: Rule) {
    await app.attempt(() => api.autoSave({ ...$state.snapshot(r), enabled: !r.enabled } as Rule));
    load();
  }
  async function del(r: Rule) {
    if (!(await confirmAsk(`Delete the rule “${r.name}”?`))) return;
    await app.attempt(() => api.autoDelete(r.id));
    editing = null;
    load();
  }
  async function runNow(r: Rule) {
    await app.attempt(() => api.autoRunNow(r.id), `Ran “${r.name}”`);
    load();
  }
  function toggleDay(d: number) {
    if (editing?.trigger.type !== "daily") return;
    const days = editing.trigger.days;
    const i = days.indexOf(d);
    if (i >= 0) days.splice(i, 1);
    else days.push(d);
    days.sort();
  }
</script>

<div class="page">
  <div class="page-head">
    <h1 class="grow">Automation</h1>
    <span class="muted small">Rules run while NEXUS is open or in the tray.</span>
    <button class="primary" onclick={newRule}><Icon name="Plus" size={16} /> New rule</button>
  </div>
  <div class="page-body">
    {#if editing}
      {@const t = editing.trigger}
      {@const a = editing.action}
      <div class="card editor">
        <h2>{editing.id ? "Edit rule" : "New rule"}</h2>
        <label class="field"><span>Name</span><input type="text" bind:value={editing.name} placeholder="Morning reminder" /></label>
        <div class="split">
          <div class="col">
            <label class="field"><span>When</span>
              <select value={t.type} onchange={(e) => (editing!.trigger = TRIGGERS[e.currentTarget.value as Trigger["type"]].make())}>
                {#each Object.entries(TRIGGERS) as [k, v]}<option value={k}>{v.label}</option>{/each}
              </select>
            </label>
            {#if t.type === "daily"}
              <label class="field"><span>Time</span><input type="time" bind:value={t.time} /></label>
              <div class="row wrap">
                {#each DAYS as d, i}
                  <button class="day" class:active={t.days.includes(i)} onclick={() => toggleDay(i)}>{d}</button>
                {/each}
              </div>
              <span class="muted small">{t.days.length ? "Only on the selected days." : "No days selected means every day."} A run missed by more than 15 minutes (computer off) is skipped.</span>
            {:else if t.type === "interval"}
              <label class="field"><span>Minutes</span><input type="number" min="1" bind:value={t.minutes} /></label>
            {:else if t.type === "battery_below"}
              <label class="field"><span>Percent</span><input type="number" min="1" max="100" bind:value={t.percent} /></label>
              <span class="muted small">Fires once while discharging, then again after charging.</span>
            {:else if t.type === "cpu_above"}
              <label class="field"><span>Percent</span><input type="number" min="1" max="100" bind:value={t.percent} /></label>
              <label class="field"><span>For at least (minutes)</span><input type="number" min="1" bind:value={t.minutes} /></label>
            {/if}
          </div>
          <div class="col">
            <label class="field"><span>Then</span>
              <select value={a.type} onchange={(e) => (editing!.action = ACTS[e.currentTarget.value as Act["type"]].make())}>
                {#each Object.entries(ACTS) as [k, v]}<option value={k}>{v.label}</option>{/each}
              </select>
            </label>
            {#if a.type === "notify"}
              <label class="field"><span>Title</span><input type="text" bind:value={a.title} /></label>
              <label class="field"><span>Text</span><input type="text" bind:value={a.body} /></label>
            {:else if a.type === "run_action"}
              <label class="field"><span>Action</span>
                <select bind:value={a.action_id}>
                  <option value="">Choose…</option>
                  {#each actions as x (x.id)}<option value={x.id}>{x.name}</option>{/each}
                </select>
              </label>
            {:else if a.type === "command"}
              <label class="field"><span>Command</span><input type="text" class="mono" bind:value={a.command} placeholder="notify-send hello" /></label>
              <label class="check"><input type="checkbox" bind:checked={a.notify_output} /> Show the output as a notification</label>
            {:else if a.type === "ai_prompt"}
              <label class="field"><span>Provider</span>
                <select bind:value={a.provider}>
                  <option value="">Default ({providers.find((p) => p.id === app.settings?.ai.default_provider)?.name})</option>
                  {#each providers.filter((p) => app.settings?.ai.providers[p.id]?.enabled) as p}<option value={p.id}>{p.name}</option>{/each}
                </select>
              </label>
              <label class="field"><span>Model (empty = provider's default)</span>
                <input type="text" list="automation-models" bind:value={a.model} placeholder={app.settings?.ai.providers[a.provider || app.settings?.ai.default_provider]?.model ?? ""} />
                <datalist id="automation-models">{#each modelsFor(a.provider) as m}<option value={m}></option>{/each}</datalist>
              </label>
              <label class="field"><span>Prompt</span><textarea rows="3" bind:value={a.prompt} placeholder="Give me one tip for learning Rust today."></textarea></label>
            {/if}
          </div>
        </div>
        <div class="row" style="margin-top: 12px">
          {#if editing.id}<button class="danger" onclick={() => del(editing!)}>Delete</button>{/if}
          <div class="grow"></div>
          <button onclick={() => (editing = null)}>Cancel</button>
          <button class="primary" onclick={save}>Save</button>
        </div>
      </div>
    {/if}

    <div class="list rules">
      {#each rules as r (r.id)}
        <div class="card rule" class:off={!r.enabled}>
          <label class="check" title={r.enabled ? "On" : "Off"}><input type="checkbox" checked={r.enabled} onchange={() => toggle(r)} /></label>
          <div class="grow">
            <div class="ellipsis"><b>{r.name}</b></div>
            <div class="muted small ellipsis">{describe(r)}{r.last_run ? ` · last ran ${ago(r.last_run)}` : ""}</div>
          </div>
          <button class="ghost" onclick={() => runNow(r)}><Icon name="Play" size={15} /> Run now</button>
          <button class="ghost icon" title="Edit" onclick={() => (editing = structuredClone($state.snapshot(r)))}><Icon name="Pencil" size={15} /></button>
        </div>
      {:else}
        {#if !editing}
          <div class="empty"><div class="big">No rules yet</div>For example: every weekday at 09:00, show “Stand-up in 5 minutes”.</div>
        {/if}
      {/each}
    </div>

    {#if log.length}
      <div class="row" style="margin-top: 20px"><h2 class="grow">Recent runs</h2><button class="ghost small" onclick={async () => { await api.autoClearLog(); load(); }}>Clear</button></div>
      <div class="card log">
        {#each log as l (l.id)}
          <div class="entry">
            <Icon name={l.ok ? "Check" : "CircleAlert"} size={15} class={l.ok ? "ok-text" : "danger-text"} />
            <span class="when muted small">{dateTime(l.at)}</span>
            <b class="small">{l.name}</b>
            <span class="small msg selectable">{l.message}</span>
          </div>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .editor { margin-bottom: 16px; display: flex; flex-direction: column; gap: 10px; max-width: 900px; }
  .split { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }
  .day { padding: 0 8px; height: 28px; }
  .rules { gap: 6px; max-width: 900px; }
  .rule { display: flex; align-items: center; gap: 12px; }
  .rule.off { opacity: 0.6; }
  .log { max-width: 900px; max-height: 340px; overflow-y: auto; padding: 4px 10px; }
  .entry { display: grid; grid-template-columns: 18px 150px 160px 1fr; gap: 8px; align-items: baseline; padding: 5px 0; border-bottom: 1px solid var(--border); }
  .entry:last-child { border-bottom: none; }
  .msg { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 80px; overflow: hidden; }
</style>

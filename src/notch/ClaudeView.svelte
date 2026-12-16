<script lang="ts">
  // What Claude Code is waiting for: a permission, a plan, or a question. The card only
  // passes on what you press; closing it decides nothing.
  import { onMount } from "svelte";
  import { fade } from "svelte/transition";
  import { api, type ClaudeRequest } from "../lib/api";
  import { renderMarkdown } from "../lib/markdown";
  import Icon from "../components/Icon.svelte";
  import { notch } from "./store.svelte";

  let { req, dur }: { req: ClaudeRequest; dur: number } = $props();

  // A card that opens under a moving pointer must not catch a click meant for something else.
  let armed = $state(false);
  onMount(() => {
    const t = setTimeout(() => (armed = true), 700);
    return () => clearTimeout(t);
  });

  const draft = $derived(notch.claudeDraft(req.id));
  const questions = $derived(Array.isArray(req.questions) ? req.questions : []);
  const index = $derived(notch.claude.findIndex((r) => r.id === req.id));
  const busy = $derived(notch.claudeSending || notch.claudeFlash !== null || !armed);
  /** One plain question: pressing an option sends it. */
  const instant = $derived(questions.length === 1 && !questions[0].multiSelect);
  const lines = $derived(req.command ? req.command.split("\n").length : 0);

  function answerFor(i: number): string {
    const q = questions[i];
    const own = (draft.custom[i] ?? "").trim();
    const picks = draft.picks[i] ?? [];
    if (q.multiSelect) return [...picks, ...(own ? [own] : [])].join(", ");
    return own || picks[0] || "";
  }
  const complete = $derived(questions.length > 0 && questions.every((_, i) => answerFor(i) !== ""));

  function pick(i: number, label: string) {
    const q = questions[i];
    const picks = draft.picks[i] ?? [];
    if (q.multiSelect) draft.picks[i] = picks.includes(label) ? picks.filter((p) => p !== label) : [...picks, label];
    else {
      draft.picks[i] = [label];
      draft.custom[i] = "";
      if (instant) send();
    }
  }
  function send() {
    if (busy || !complete) return;
    notch.claudeRespond(req, "answer", { answers: Object.fromEntries(questions.map((q, i) => [q.question, answerFor(i)])) });
  }
  function typed(e: KeyboardEvent, go: () => void) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      go();
    }
  }
  function changePlan() {
    const m = draft.feedback.trim();
    if (!busy && m) notch.claudeRespond(req, "deny", { message: m });
  }
  function minimise(e: MouseEvent) {
    e.stopPropagation(); // the pill underneath opens on a click
    notch.close();
  }
  const grab = () => api.notchKeyboard("grab");
</script>

<div class="claude {req.kind}">
  <div class="head">
    <span class="mark"><Icon name={req.kind === "question" ? "MessageCircleQuestion" : req.kind === "plan" ? "ListChecks" : "ShieldAlert"} size={19} /></span>
    <div class="titles">
      <div class="kind">{req.kind === "question" ? "Claude asks" : req.kind === "plan" ? "Claude's plan" : "Claude needs permission"}{#if req.agent} · {req.agent}{/if}</div>
      <div class="title ellipsis">{req.title}</div>
    </div>
    {#if req.project}<span class="proj ellipsis" title={req.cwd}><Icon name="Folder" size={12} /> {req.project}</span>{/if}
    {#if notch.claude.length > 1 && index >= 0}
      <span class="nav">
        <button class="n-btn tiny" aria-label="Previous request" disabled={index === 0 || notch.claudeSending} onclick={() => notch.claudeShow(index - 1)}><Icon name="ChevronLeft" size={13} /></button>
        <span>{index + 1} of {notch.claude.length}</span>
        <button class="n-btn tiny" aria-label="Next request" disabled={index === notch.claude.length - 1 || notch.claudeSending} onclick={() => notch.claudeShow(index + 1)}><Icon name="ChevronRight" size={13} /></button>
      </span>
    {/if}
    <button class="n-btn tiny" title="Open the rest of the Notch" aria-label="Open the rest of the Notch" onclick={() => notch.openPanel()}><Icon name="LayoutGrid" size={13} /></button>
    <button class="n-btn tiny" title="Later (keeps waiting)" aria-label="Minimise; the request keeps waiting" onclick={minimise}><Icon name="ChevronUp" size={14} /></button>
  </div>

  {#if notch.claudeFlash}
    <div class="flash" class:bad={!notch.claudeFlash.ok} in:fade={{ duration: dur * 0.3 }} role="status">
      <Icon name={notch.claudeFlash.ok ? "CircleCheck" : "CircleAlert"} size={20} /> {notch.claudeFlash.text}
    </div>
  {:else}
    <div class="scroll">
      {#if req.context}<div class="context">{req.context}</div>{/if}
      {#if req.description}<div class="desc">{req.description}</div>{/if}
      {#if req.command}
        <pre class="code cmd selectable">{req.command}</pre>
        {#if lines > 8}<div class="note">{lines} lines. Scroll to see the whole command.</div>{/if}
      {/if}
      {#if req.file}<div class="file selectable"><Icon name="File" size={13} /> <span>{req.file}</span></div>{/if}
      {#each req.changes as c}
        <div class="diff selectable">
          {#if c.old}<pre class="old">{c.old}</pre>{/if}
          {#if c.new}<pre class="new">{c.new}</pre>{:else if !c.old}<div class="note pad">Empty</div>{/if}
        </div>
      {/each}
      {#if req.details}<pre class="code selectable">{req.details}</pre>{/if}
      {#if req.plan}<div class="plantext md selectable">{@html renderMarkdown(req.plan)}</div>{/if}
      {#each questions as q, i}
        <div class="q" role="group" aria-label={q.question}>
          <div class="qtext selectable">{q.question}</div>
          {#if q.multiSelect}<div class="note">Pick as many as you like</div>{/if}
          <div class="opts">
            {#each q.options ?? [] as o}
              {@const on = (draft.picks[i] ?? []).includes(o.label)}
              <button class="opt" class:on aria-pressed={on} disabled={busy} onclick={() => pick(i, o.label)}>
                {#if !instant}<span class="tick" class:sq={q.multiSelect}>{#if on}<Icon name="Check" size={11} strokeWidth={3} />{/if}</span>{/if}
                <span class="otext"><b>{o.label}</b>{#if o.description}<span>{o.description}</span>{/if}</span>
              </button>
            {/each}
          </div>
          <div class="own">
            <input type="text" placeholder="Or type your own answer…" aria-label={`Your own answer to: ${q.question}`} bind:value={draft.custom[i]}
              onfocus={grab} oninput={() => { if (!q.multiSelect && draft.custom[i]) draft.picks[i] = []; }} onkeydown={(e) => typed(e, send)} />
            {#if questions.length === 1}<button class="n-btn small go" disabled={busy || !complete} onclick={send}><Icon name="Send" size={13} /> Send</button>{/if}
          </div>
        </div>
      {/each}
      {#if req.cut}<div class="note warn">This is shortened. See Claude for all of it before you allow it.</div>{/if}
    </div>

    <div class="acts">
      <button class="link" disabled={busy} onclick={() => notch.claudeRespond(req, "dismiss")}>Answer in Claude instead</button>
      <span class="grow"></span>
      {#if req.kind === "question"}
        {#if questions.length > 1}<button class="n-btn go" disabled={busy || !complete} onclick={send}><Icon name="Send" size={14} /> Send answers</button>{/if}
      {:else if req.kind === "plan"}
        <button class="n-btn go" disabled={busy} onclick={() => notch.claudeRespond(req, "allow")}>Approve plan</button>
      {:else}
        <button class="n-btn danger" disabled={busy} onclick={() => notch.claudeRespond(req, "deny")}>Don't Allow</button>
        <button class="n-btn" disabled={busy || !req.session_scope} onclick={() => notch.claudeRespond(req, "allow_session")}
          title={req.session_scope ? `Until this Claude session ends: ${req.session_scope}` : "Claude has no rule narrow enough for this one, so it can only be allowed once"}>Allow for this session</button>
        <button class="n-btn go" disabled={busy} onclick={() => notch.claudeRespond(req, "allow")}>Allow</button>
      {/if}
    </div>
    {#if req.kind === "plan"}
      <div class="own">
        <input type="text" placeholder="Or say what to change…" aria-label="What to change in the plan" bind:value={draft.feedback} onfocus={grab} onkeydown={(e) => typed(e, changePlan)} />
        <button class="n-btn small" disabled={busy || !draft.feedback.trim()} onclick={changePlan}>Keep planning</button>
      </div>
    {:else if req.session_scope}
      <div class="note scope" title={req.session_scope}>This session: {req.session_scope}</div>
    {/if}
  {/if}
</div>

<style>
  .claude { --c: #ffb340; display: flex; flex-direction: column; gap: 10px; max-height: 474px; }
  .claude.question { --c: #7aa7ff; }
  .claude.plan { --c: #46d3b4; }
  .head { display: flex; align-items: center; gap: 8px; flex: none; }
  .mark { width: 36px; height: 36px; flex: none; border-radius: 12px; display: grid; place-items: center; color: var(--c); background: color-mix(in srgb, var(--c) 18%, transparent); }
  .titles { flex: 1; min-width: 0; }
  .kind { font-size: 11px; font-weight: 600; letter-spacing: 0.02em; color: var(--c); }
  .title { font-weight: 600; font-size: 14px; }
  :global(html.n-light) .kind, :global(html.n-light) .mark { color: color-mix(in srgb, var(--c) 62%, #000); }
  .proj { display: inline-flex; align-items: center; gap: 4px; max-width: 130px; padding: 2px 8px; border-radius: 9px; background: var(--n-chip); color: var(--n-muted); font-size: 11px; }
  .nav { display: inline-flex; align-items: center; gap: 4px; font-size: 11px; color: var(--n-muted); white-space: nowrap; font-variant-numeric: tabular-nums; }
  .scroll { min-height: 0; overflow-y: auto; overflow-x: hidden; display: flex; flex-direction: column; gap: 8px; padding-right: 2px; }
  .scroll > * { flex: none; }
  .context { font-size: 12.5px; line-height: 1.45; color: var(--n-muted); white-space: pre-wrap; word-break: break-word; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .desc { font-size: 13px; word-break: break-word; white-space: pre-wrap; }
  pre { margin: 0; font-family: var(--mono); font-size: 12px; line-height: 1.5; white-space: pre-wrap; overflow-wrap: anywhere; }
  .code { padding: 9px 12px; border-radius: 12px; background: var(--n-chip); max-height: 168px; overflow-y: auto; }
  .cmd { box-shadow: inset 3px 0 0 var(--c); }
  .file { display: flex; align-items: center; gap: 6px; font-family: var(--mono); font-size: 12px; color: var(--n-text); }
  .file span { overflow-wrap: anywhere; }
  .diff { border-radius: 12px; background: var(--n-chip); max-height: 190px; overflow-y: auto; }
  .diff pre { padding: 7px 12px; }
  .diff .old { background: rgba(255, 90, 82, 0.14); }
  .diff .new { background: rgba(52, 208, 88, 0.13); }
  .plantext { padding: 4px 12px; border-radius: 12px; background: var(--n-chip); font-size: 13px; line-height: 1.5; }
  .md :global(pre) { white-space: pre-wrap; font-size: 12px; }
  .md :global(code) { font-family: var(--mono); font-size: 12px; overflow-wrap: anywhere; }
  .md :global(h1), .md :global(h2), .md :global(h3) { font-size: 13.5px; margin: 8px 0 4px; }
  .q { display: flex; flex-direction: column; gap: 7px; }
  .q + .q { margin-top: 8px; padding-top: 12px; border-top: 1px solid var(--n-border); }
  .qtext { font-size: 13.5px; font-weight: 600; line-height: 1.4; word-break: break-word; white-space: pre-wrap; }
  .opts { display: flex; flex-direction: column; gap: 5px; }
  .opt { display: flex; align-items: center; justify-content: flex-start; gap: 10px; width: 100%; height: auto; min-height: 36px; padding: 7px 12px; text-align: left; border: 0; border-radius: 12px; background: var(--n-chip); color: var(--n-text); cursor: pointer; }
  .opt:hover:not(:disabled) { background: color-mix(in srgb, var(--c) 20%, transparent); border: 0; }
  .opt:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--c); }
  .opt.on { background: color-mix(in srgb, var(--c) 24%, transparent); }
  .otext { display: flex; flex-direction: column; min-width: 0; font-size: 13px; white-space: normal; }
  .otext b { font-weight: 600; }
  .otext span { font-size: 12px; color: var(--n-muted); }
  .tick { width: 16px; height: 16px; flex: none; border-radius: 50%; display: grid; place-items: center; border: 1.5px solid var(--n-muted); color: #101014; }
  .tick.sq { border-radius: 5px; }
  .opt.on .tick { background: var(--c); border-color: var(--c); }
  .own { display: flex; align-items: center; gap: 6px; flex: none; }
  .own input { flex: 1; min-width: 0; height: 32px; border: 0; border-radius: 10px; padding: 0 12px; background: var(--n-chip); color: var(--n-text); font-size: 13px; }
  .own input:focus { outline: none; box-shadow: 0 0 0 2px color-mix(in srgb, var(--c) 60%, transparent); }
  .own input::placeholder { color: var(--n-muted); }
  .acts { display: flex; align-items: center; gap: 8px; flex: none; }
  .acts :global(.n-btn) { height: 34px; padding: 0 14px; font-size: 13px; font-weight: 500; }
  .claude :global(.n-btn.go) { background: var(--c); color: #101014; font-weight: 600; }
  .claude :global(.n-btn.go:hover:not(:disabled)) { background: color-mix(in srgb, var(--c) 86%, #fff); }
  .link { border: 0; background: none; padding: 4px 2px; height: auto; color: var(--n-muted); font-size: 12px; cursor: pointer; }
  .link:hover:not(:disabled) { color: var(--n-text); background: none; border: 0; }
  .link:focus-visible { outline: none; box-shadow: 0 0 0 2px var(--c); border-radius: 6px; }
  .note { font-size: 11.5px; color: var(--n-muted); }
  .note.pad { padding: 7px 12px; }
  .note.warn { color: #ff9f43; }
  .scope { flex: none; margin-top: -4px; text-align: right; overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .flash { display: flex; align-items: center; justify-content: center; gap: 8px; padding: 16px; font-weight: 600; font-size: 13.5px; color: #34d058; }
  .flash.bad { color: #ff9f43; }
</style>

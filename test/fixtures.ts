// Writes the Claude Code transcripts in tests/fixtures/projects, and two more
// stores in tests/fixtures/cwd/projects and tests/fixtures/damage/projects
import {mkdirSync, rmSync, writeFileSync} from "node:fs";
import path from "node:path";

const root = path.join(import.meta.dir, "../tests/fixtures/projects");
const cwdRoot = path.join(import.meta.dir, "../tests/fixtures/cwd/projects");
const damageRoot = path.join(
  import.meta.dir,
  "../tests/fixtures/damage/projects",
);
for (const store of [root, cwdRoot, damageRoot]) {
  rmSync(store, {recursive: true, force: true});
}

type Entry = Record<string, unknown>;

let entryCount = 0;
const uuid = () =>
  `e0000000-0000-4000-8000-${String(++entryCount).padStart(12, "0")}`;
const sessionUuid = (prefix: string, n: number) =>
  `${prefix}0000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

/** One transcript's entries, timestamped a minute apart from `start` */
function transcript(
  sessionId: string,
  cwd: string,
  start: string,
  extra: Entry = {},
) {
  const entries: Entry[] = [];
  let clock = Date.parse(start);
  let last: string | null = null;
  const stamp = () => new Date((clock += 60_000)).toISOString();
  const push = (entry: Entry) => {
    entries.push(entry);
    return entry;
  };

  /** A chain entry, parented on the previous one unless `parent` says otherwise */
  const node = (fields: Entry, parent: string | null | undefined = last) => {
    const id = uuid();
    const {message, ...rest} = fields;
    const entry: Entry = {
      parentUuid: parent,
      isSidechain: false,
      ...extra,
      ...rest,
    };
    if (message !== undefined) entry.message = message;
    Object.assign(entry, {
      uuid: id,
      timestamp: stamp(),
      userType: "external",
      cwd,
      sessionId,
      version: "2.1.0",
    });
    push(entry);
    last = id;
    return entry;
  };

  return {
    entries,
    push,
    node,
    get last() {
      return last;
    },
    set last(value: string | null) {
      last = value;
    },
    user: (content: unknown, fields: Entry = {}, parent?: string | null) =>
      node({type: "user", message: {role: "user", content}, ...fields}, parent),
    assistant: (messageId: string, content: Entry[], parent?: string | null) =>
      node(
        {
          type: "assistant",
          message: {
            id: messageId,
            type: "message",
            role: "assistant",
            model: "claude-opus-4-5",
            content,
          },
        },
        parent,
      ),
    result: (
      call: Entry,
      toolUseId: string,
      text: string,
      fields: Entry = {},
      isError = false,
    ) =>
      node(
        {
          type: "user",
          message: {
            role: "user",
            content: [
              {
                type: "tool_result",
                tool_use_id: toolUseId,
                content: text,
                is_error: isError,
              },
            ],
          },
          sourceToolAssistantUUID: call.uuid,
          ...fields,
        },
        call.uuid as string,
      ),
    meta: (fields: Entry) => push({...fields, sessionId}),
  };
}

const text = (value: string) => ({type: "text", text: value});
const toolUse = (id: string, name: string, input: Entry) => ({
  type: "tool_use",
  id,
  name,
  input,
});

function write(project: string, file: string, lines: unknown[], base = root) {
  const target = path.join(base, project, file);
  mkdirSync(path.dirname(target), {recursive: true});
  writeFileSync(
    target,
    lines.map((line) => JSON.stringify(line)).join("\n") + "\n",
  );
}

const ALPHA = "-work-alpha";
const BETA = "-work-beta";

// ─── Beta: names and a large first entry ────────────────────────────────────

{
  const id = sessionUuid("b", 1);
  const t = transcript(id, "/work/beta", "2026-01-01T01:00:00Z");
  t.user("Fix the login bug");
  t.assistant("msg_b1", [text("Fixed the login bug.")]);
  t.meta({type: "ai-title", aiTitle: "Login bug fix"});
  t.meta({type: "custom-title", customTitle: "Renamed session"});
  write(BETA, `${id}.jsonl`, t.entries);
}
{
  const id = sessionUuid("b", 2);
  const t = transcript(id, "/work/beta", "2026-01-01T02:00:00Z");
  t.user("Explain the cache layer");
  t.assistant("msg_b2", [text("The cache layer stores responses.")]);
  t.meta({type: "ai-title", aiTitle: "Cache layer explanation"});
  write(BETA, `${id}.jsonl`, t.entries);
}
{
  const id = sessionUuid("b", 3);
  const t = transcript(id, "/work/beta", "2026-01-01T03:00:00Z");
  const sentence = "Unnamed sessions fall back to their first prompt. ";
  t.user(`${sentence.repeat(3)}\n${sentence.repeat(5)}`);
  t.assistant("msg_b3", [text("Understood.")]);
  write(BETA, `${id}.jsonl`, t.entries);
}
{
  // The first entry's cwd sits past the first 64 KB, behind a pasted image
  const id = sessionUuid("b", 4);
  const t = transcript(id, "/work/beta", "2026-01-01T04:00:00Z");
  t.meta({type: "permission-mode", permissionMode: "default"});
  t.user([
    text("Describe this screenshot"),
    {
      type: "image",
      source: {
        type: "base64",
        media_type: "image/png",
        data: "A".repeat(80_000),
      },
    },
  ]);
  t.assistant("msg_b4", [text("It shows a login form.")]);
  t.meta({type: "ai-title", aiTitle: "Screenshot description"});
  write(BETA, `${id}.jsonl`, t.entries);
}

// ─── Beta: a session started in another project and continued here ───────────

{
  const oldId = sessionUuid("c", 1);
  const newId = sessionUuid("b", 5);
  const old = transcript(oldId, "/work/gamma", "2026-01-01T05:00:00Z");
  old.user("Started in gamma");
  old.assistant("msg_g1", [text("Gamma answer")]);
  old.meta({type: "ai-title", aiTitle: "Moved fixture"});
  const repeated = old.entries.filter((entry) => entry.uuid !== undefined);
  old.meta({
    type: "continued-in",
    timestamp: "2026-01-01T05:30:00.000Z",
    continuedInSessionId: newId,
  });
  write("-work-gamma", `${oldId}.jsonl`, old.entries);

  const next = transcript(newId, "/work/beta", "2026-01-01T06:00:00Z");
  next.meta({type: "ai-title", aiTitle: "Moved fixture"});
  for (const entry of repeated) next.push({...entry, sessionId: newId});
  next.last = repeated.at(-1)!.uuid as string;
  next.user("Continued in beta");
  next.assistant("msg_g2", [text("Beta answer")]);
  write(BETA, `${newId}.jsonl`, next.entries);
}

// ─── Alpha: one thread with branches, parallel calls, extras, a queued prompt

{
  const id = sessionUuid("a", 1);
  const t = transcript(id, "/work/alpha", "2026-01-02T01:00:00Z");
  t.user("First prompt\nwith a second line");
  t.assistant("msg_a1", [
    {type: "thinking", thinking: "Private reasoning", signature: "sig"},
  ]);
  t.assistant("msg_a1", [text("First answer")]);
  const turnEnd = t.node({
    type: "system",
    subtype: "turn_duration",
    durationMs: 1200,
    isMeta: false,
  });

  // Abandoned branch: the user rewound and edited the next prompt
  t.user("Abandoned prompt", {}, turnEnd.uuid as string);
  const abandonedCall = t.assistant("msg_a2", [
    toolUse("toolu_abandoned", "Bash", {command: "ls"}),
  ]);
  t.result(abandonedCall, "toolu_abandoned", "abandoned listing");
  t.node({
    type: "attachment",
    attachment: {type: "output_style", style: "abandoned-style"},
  });
  t.assistant("msg_a3", [text("Abandoned answer")]);

  // Live branch, with two parallel tool calls whose results each hang off their call
  t.user("Second prompt", {}, turnEnd.uuid as string);
  const callA = t.assistant("msg_a4", [
    toolUse("toolu_read", "Read", {file_path: "/work/alpha/notes.md"}),
  ]);
  const callB = t.assistant("msg_a4", [
    toolUse("toolu_bash", "Bash", {command: "make build"}),
  ]);
  t.result(callA, "toolu_read", "line one\nline two");
  t.result(callB, "toolu_bash", "Command failed: make build", {}, true);
  t.node({
    type: "attachment",
    attachment: {
      type: "queued_command",
      prompt: "Queued while busy",
      source_uuid: "f0000000-0000-4000-8000-000000000001",
      commandMode: "prompt",
      origin: {kind: "human"},
    },
    rendered: [{content: "Queued while busy"}],
    renderedRole: "system",
  });
  t.assistant("msg_a5", [text("Final answer")]);
  t.meta({type: "ai-title", aiTitle: "Thread fixture"});
  write(ALPHA, `${id}.jsonl`, t.entries);
}

// ─── Alpha: two compactions ─────────────────────────────────────────────────

{
  const id = sessionUuid("a", 2);
  const t = transcript(id, "/work/alpha", "2026-01-02T02:00:00Z");
  t.user("Before the compactions");
  const answerOne = t.assistant("msg_c1", [text("Answer one")]);
  t.node(
    {
      type: "system",
      subtype: "compact_boundary",
      content: "Conversation compacted",
      logicalParentUuid: answerOne.uuid,
      compactMetadata: {trigger: "manual", preTokens: 1000},
    },
    null,
  );
  t.user("Summary one", {
    isCompactSummary: true,
    isVisibleInTranscriptOnly: true,
  });
  const between = t.user("Between the compactions");
  const answerTwo = t.assistant("msg_c2", [text("Answer two")]);
  // The second compaction keeps the latest turn
  const boundary = t.node(
    {
      type: "system",
      subtype: "compact_boundary",
      content: "Conversation compacted",
      logicalParentUuid: answerTwo.uuid,
    },
    null,
  );
  const summary = t.user("Summary two", {
    isCompactSummary: true,
    isVisibleInTranscriptOnly: true,
  });
  boundary.compactMetadata = {
    trigger: "auto",
    preTokens: 2000,
    preservedSegment: {
      headUuid: between.uuid,
      anchorUuid: summary.uuid,
      tailUuid: answerTwo.uuid,
    },
  };
  t.user("After the compactions");
  t.assistant("msg_c3", [text("Answer three")]);
  t.meta({type: "ai-title", aiTitle: "Compaction fixture"});
  write(ALPHA, `${id}.jsonl`, t.entries);
}

// ─── Alpha: a session continued in a new transcript ─────────────────────────

{
  const oldId = sessionUuid("a", 3);
  const newId = sessionUuid("a", 4);
  const old = transcript(oldId, "/work/alpha", "2026-01-02T03:00:00Z");
  old.user("Old history prompt");
  const spawn = old.assistant("msg_o1", [
    toolUse("toolu_old_agent", "Agent", {
      description: "Old subagent",
      prompt: "Check the old code",
      subagent_type: "general-purpose",
    }),
  ]);
  old.result(spawn, "toolu_old_agent", "Old subagent report");
  old.assistant("msg_o2", [text("Old answer")]);
  old.meta({type: "ai-title", aiTitle: "Continued fixture"});
  const repeated = old.entries.filter((entry) => entry.uuid !== undefined);
  old.meta({
    type: "continued-in",
    timestamp: "2026-01-02T03:30:00.000Z",
    continuedInSessionId: newId,
  });
  write(ALPHA, `${oldId}.jsonl`, old.entries);

  const agentId = "a0000000000000003";
  const sub = transcript(oldId, "/work/alpha", "2026-01-02T03:01:00Z", {
    isSidechain: true,
    agentId,
  });
  sub.user("Check the old code", {}, null);
  sub.assistant("msg_os1", [text("The old code is fine.")]);
  write(ALPHA, `${oldId}/subagents/agent-${agentId}.jsonl`, sub.entries);
  writeFileSync(
    path.join(root, ALPHA, `${oldId}/subagents/agent-${agentId}.meta.json`),
    JSON.stringify({
      agentType: "general-purpose",
      description: "Old subagent",
      toolUseId: "toolu_old_agent",
    }),
  );

  const next = transcript(newId, "/work/alpha", "2026-01-02T04:00:00Z");
  next.meta({type: "ai-title", aiTitle: "Continued fixture"});
  for (const entry of repeated) next.push({...entry, sessionId: newId});
  next.last = repeated.at(-1)!.uuid as string;
  next.user("New history prompt");
  next.assistant("msg_n1", [text("New answer")]);
  write(ALPHA, `${newId}.jsonl`, next.entries);
}

// ─── Alpha: delegation to a subagent, two forks and a workflow ──────────────

// Each subagent starts at its spawning call. The first has the largest ID, so
// start order differs from ID order and from folder order.
{
  const id = sessionUuid("a", 5);
  const contextForkId = "a0000000000000013";
  const spawnedId = "a0000000000000005";
  const forkId = "a0000000000000006";
  const workflowAgentId = "a0000000000000007";
  const runId = "wf_fixture-001";
  const t = transcript(id, "/work/alpha", "2026-01-02T05:00:00Z");
  t.user("Delegate the work");
  const contextForkInput = {
    description: "Context fork task",
    prompt: "Do the context fork task",
  };
  const contextFork = t.assistant("msg_d0", [
    toolUse("toolu_context_fork", "Agent", contextForkInput),
  ]);
  t.result(contextFork, "toolu_context_fork", "Context fork report");
  const spawnInput = {
    description: "Spawned task",
    prompt: "Do the spawned task",
    subagent_type: "general-purpose",
  };
  const spawn = t.assistant("msg_d1", [
    toolUse("toolu_spawn", "Agent", spawnInput),
  ]);
  t.result(spawn, "toolu_spawn", "Spawned report");
  const forkInput = {description: "Forked task", prompt: "Do the forked task"};
  const fork = t.assistant("msg_d2", [
    toolUse("toolu_fork", "Agent", forkInput),
  ]);
  t.result(fork, "toolu_fork", "Fork report");
  const workflow = t.assistant("msg_d3", [
    toolUse("toolu_workflow", "Workflow", {script: "fixture.js"}),
  ]);
  t.result(workflow, "toolu_workflow", "Workflow launched", {
    toolUseResult: {
      status: "async_launched",
      taskId: "wtask0001",
      runId,
      workflowName: "fixture-flow",
      summary: "Fixture run",
    },
  });
  t.assistant("msg_d4", [text("All delegated")]);
  t.meta({type: "ai-title", aiTitle: "Delegation fixture"});
  write(ALPHA, `${id}.jsonl`, t.entries);

  const meta = (agentId: string, fields: Entry, dir = "subagents") =>
    writeFileSync(
      path.join(root, ALPHA, id, dir, `agent-${agentId}.meta.json`),
      JSON.stringify(fields),
    );

  // A fork's transcript opens with a pointer to the parent thread, a record
  // with no uuid or time, then a copy of its spawning call
  const contextForked = transcript(id, "/work/alpha", "2026-01-02T05:01:00Z", {
    isSidechain: true,
    agentId: contextForkId,
  });
  contextForked.push({
    type: "fork-context-ref",
    agentId: contextForkId,
    parentSessionId: id,
    parentLastUuid: contextFork.uuid,
    contextLength: 3,
  });
  const copiedContextFork = contextForked.assistant(
    "msg_d0",
    [toolUse("toolu_context_fork", "Agent", contextForkInput)],
    null,
  );
  contextForked.node(
    {
      type: "user",
      message: {
        role: "user",
        content: [
          {
            type: "tool_result",
            tool_use_id: "toolu_context_fork",
            content: "Forked",
          },
          text("Do the context fork task"),
        ],
      },
    },
    copiedContextFork.uuid as string,
  );
  contextForked.assistant("msg_x1", [text("Context fork answer")]);
  write(
    ALPHA,
    `${id}/subagents/agent-${contextForkId}.jsonl`,
    contextForked.entries,
  );
  meta(contextForkId, {
    agentType: "fork",
    isFork: true,
    description: "Context fork task",
    toolUseId: "toolu_context_fork",
  });

  const spawned = transcript(id, "/work/alpha", "2026-01-02T05:03:00Z", {
    isSidechain: true,
    agentId: spawnedId,
  });
  spawned.user("Do the spawned task", {}, null);
  const subRead = spawned.assistant("msg_s0", [
    toolUse("toolu_sub_read", "Read", {file_path: "/work/alpha/spec.md"}),
  ]);
  const subGrep = spawned.assistant("msg_s0", [
    toolUse("toolu_sub_grep", "Grep", {pattern: "TODO"}),
  ]);
  spawned.result(subRead, "toolu_sub_read", "spec contents");
  spawned.result(subGrep, "toolu_sub_grep", "No matches");
  spawned.assistant("msg_s1", [text("Spawned answer")]);
  write(ALPHA, `${id}/subagents/agent-${spawnedId}.jsonl`, spawned.entries);
  meta(spawnedId, {
    agentType: "general-purpose",
    description: "Spawned task",
    toolUseId: "toolu_spawn",
  });

  // An older fork's transcript opens with a copy of the parent thread under
  // new uuids
  const forked = transcript(id, "/work/alpha", "2026-01-02T05:05:00Z", {
    isSidechain: true,
    agentId: forkId,
  });
  forked.user("Delegate the work", {}, null);
  const copiedSpawn = forked.assistant("msg_d1", [
    toolUse("toolu_spawn", "Agent", spawnInput),
  ]);
  forked.result(copiedSpawn, "toolu_spawn", "Spawned report");
  const copiedFork = forked.assistant("msg_d2", [
    toolUse("toolu_fork", "Agent", forkInput),
  ]);
  forked.node(
    {
      type: "user",
      message: {
        role: "user",
        content: [
          {type: "tool_result", tool_use_id: "toolu_fork", content: "Forked"},
          text("Do the forked task"),
        ],
      },
    },
    copiedFork.uuid as string,
  );
  forked.assistant("msg_f1", [text("Fork answer")]);
  write(ALPHA, `${id}/subagents/agent-${forkId}.jsonl`, forked.entries);
  meta(forkId, {
    agentType: "fork",
    isFork: true,
    description: "Forked task",
    toolUseId: "toolu_fork",
  });

  const runDir = `subagents/workflows/${runId}`;
  const worker = transcript(id, "/work/alpha", "2026-01-02T05:07:00Z", {
    isSidechain: true,
    agentId: workflowAgentId,
  });
  worker.user("Research the fixture", {}, null);
  worker.assistant("msg_w1", [text("Workflow agent answer")]);
  write(
    ALPHA,
    `${id}/${runDir}/agent-${workflowAgentId}.jsonl`,
    worker.entries,
  );
  meta(
    workflowAgentId,
    {agentType: "researcher", workflowPhase: "Research"},
    runDir,
  );
  write(ALPHA, `${id}/${runDir}/journal.jsonl`, [
    {
      type: "started",
      key: "k1",
      agentId: workflowAgentId,
      label: "Research the fixture",
      phase: "Research",
    },
    {
      type: "result",
      key: "k1",
      agentId: workflowAgentId,
      result: "Workflow agent answer",
    },
  ]);
}

// ─── Beta: non-ASCII text ───────────────────────────────────────────────────

// Last, so its entries shift the uuids of no other fixture
{
  const id = sessionUuid("b", 6);
  const t = transcript(id, "/work/beta", "2026-01-01T07:00:00Z");
  // Accented letters in both cases, wide CJK and an emoji outside the BMP
  t.user(
    "Résumé the café notes for the ÉCOLE team 🚀, then translate: キャッシュ層はレスポンスを保存し、読み込みを速くします。",
  );
  t.assistant("msg_b6", [
    text("Voilà, the école team gets the résumé: 漢字とかなの説明 🚀🚀"),
  ]);
  t.meta({type: "ai-title", aiTitle: "Café notes 🚀 キャッシュ層の説明"});
  write(BETA, `${id}.jsonl`, t.entries);
}

// ─── A store whose project the tests can run inside ────────────────────────

// The tests replace @ROOT@ with the directory of their fixture copy, so a
// command can start inside the delta project and find it from its cwd. Its path differs by machine, so it stays out of the main store, whose
// listings print every project's path.
{
  const DELTA = "-sandbox-delta";
  const older = sessionUuid("d", 1);
  const t = transcript(older, "@ROOT@/delta", "2026-01-03T01:00:00Z");
  t.user("Delta first prompt");
  t.assistant("msg_e1", [text("Delta first answer")]);
  write(DELTA, `${older}.jsonl`, t.entries, cwdRoot);

  const newer = sessionUuid("d", 2);
  const u = transcript(newer, "@ROOT@/delta", "2026-01-03T02:00:00Z");
  u.user("Delta latest prompt");
  u.assistant("msg_e2", [text("Delta latest answer")]);
  u.meta({type: "ai-title", aiTitle: "Delta latest"});
  write(DELTA, `${newer}.jsonl`, u.entries, cwdRoot);

  // A session in another project, which a lookup from delta falls back to
  const other = sessionUuid("e", 1);
  const v = transcript(other, "/work/epsilon", "2026-01-03T03:00:00Z");
  v.user("Epsilon prompt mentions Delta");
  v.assistant("msg_e3", [text("Epsilon answer")]);
  v.meta({type: "ai-title", aiTitle: "Epsilon fixture"});
  write("-work-epsilon", `${other}.jsonl`, v.entries, cwdRoot);
}

// ─── Alpha: a resumed workflow run and a message from a subagent ────────────

{
  const id = sessionUuid("a", 6);
  const resumed = "wf_resume-002";
  const killed = "wf_killed-003";
  const t = transcript(id, "/work/alpha", "2026-01-02T06:00:00Z");
  const notice = (taskId: string, status: string) =>
    t.user(
      `<task-notification>\n<task-id>${taskId}</task-id>\n<status>${status}</status>\n<summary>Workflow ${status}</summary>\n</task-notification>`,
    );
  const launch = (
    messageId: string,
    callId: string,
    runId: string,
    taskId: string,
    fields: Entry,
  ) => {
    const call = t.assistant(messageId, [
      toolUse(callId, "Workflow", {script: "review.js"}),
    ]);
    t.result(call, callId, "Workflow launched", {
      toolUseResult: {
        status: "async_launched",
        taskId,
        runId,
        ...fields,
      },
    });
  };

  t.user("Run the review workflow");
  launch("msg_r1", "toolu_review_1", resumed, "wtask0002", {
    workflowName: "review-flow",
  });
  notice("wtask0002", "failed");
  t.assistant("msg_r2", [text("The review failed, resuming it")]);
  // The resume reuses the run under a new task, and its result names no run
  launch("msg_r3", "toolu_review_2", resumed, "wtask0003", {});
  notice("wtask0003", "completed");
  launch("msg_r4", "toolu_audit", killed, "wtask0004", {
    workflowName: "audit-flow",
    summary: "Audit run",
  });
  // The current snapshot's status outranks the notice's
  notice("wtask0004", "completed");
  t.user(
    'Another Claude session sent a message: <agent-message from="a0000000000000010">The audit stopped early</agent-message>',
  );
  t.assistant("msg_r5", [text("Both workflows settled")]);
  t.meta({type: "ai-title", aiTitle: "Workflow resume fixture"});
  write(ALPHA, `${id}.jsonl`, t.entries);

  const files = (relative: string, value: unknown) => {
    const target = path.join(root, ALPHA, id, relative);
    mkdirSync(path.dirname(target), {recursive: true});
    writeFileSync(target, JSON.stringify(value));
  };
  const agent = (
    runId: string,
    agentId: string,
    start: string,
    phase: string,
    answer: string,
  ) => {
    const worker = transcript(id, "/work/alpha", start, {
      isSidechain: true,
      agentId,
    });
    worker.user(`Work on ${phase}`, {}, null);
    worker.assistant(`msg_${agentId}`, [text(answer)]);
    write(
      ALPHA,
      `${id}/subagents/workflows/${runId}/agent-${agentId}.jsonl`,
      worker.entries,
    );
    files(`subagents/workflows/${runId}/agent-${agentId}.meta.json`, {
      agentType: "workflow",
      workflowPhase: phase,
    });
  };

  // The snapshot describes the first launch, so the second launch's notice
  // gives the status, and the journal alone gives the agents
  agent(
    resumed,
    "a0000000000000008",
    "2026-01-02T06:01:00Z",
    "Scan",
    "Scanned",
  );
  agent(resumed, "a0000000000000009", "2026-01-02T06:02:00Z", "Fix", "Fixed");
  write(ALPHA, `${id}/subagents/workflows/${resumed}/journal.jsonl`, [
    {
      type: "started",
      agentId: "a0000000000000008",
      label: "Scan the code",
      phase: "Scan",
    },
    {type: "failed", agentId: "a0000000000000008"},
    {
      type: "started",
      agentId: "a0000000000000008",
      label: "Scan the code",
      phase: "Scan",
    },
    {type: "result", agentId: "a0000000000000008", result: "Scanned"},
    {
      type: "started",
      agentId: "a0000000000000009",
      label: "Fix the findings",
      phase: "Fix",
    },
    {type: "result", agentId: "a0000000000000009", result: "Fixed"},
  ]);
  files(`workflows/${resumed}.json`, {
    taskId: "wtask0002",
    status: "failed",
    workflowName: "review-flow",
    summary: "Review run",
    scriptPath: "/work/alpha/review.js",
    error: "Scan failed",
    totalTokens: 1200,
    phases: [{title: "Scan"}, {title: "Fix"}],
  });

  // The snapshot describes the latest launch: a killed run, whose unfinished
  // agent shows as stopped, with one result a resume reused
  agent(
    killed,
    "a0000000000000010",
    "2026-01-02T06:03:00Z",
    "Audit",
    "Audited",
  );
  write(ALPHA, `${id}/subagents/workflows/${killed}/journal.jsonl`, [
    {
      type: "started",
      agentId: "a0000000000000010",
      label: "Audit the code",
      phase: "Audit",
    },
    {
      type: "started",
      agentId: "a0000000000000011",
      label: "Write the report",
      phase: "Report",
    },
  ]);
  files(`workflows/${killed}.json`, {
    taskId: "wtask0004",
    status: "killed",
    workflowName: "audit-flow",
    scriptPath: "/work/alpha/audit.js",
    result: {findings: 2, notes: ["first", "second"]},
    totalTokens: 3400,
    totalToolCalls: 7,
    durationMs: 65_000,
    phases: [{title: "Audit"}, {title: "Report"}, {title: "Publish"}],
    workflowProgress: [
      {
        type: "workflow_agent",
        agentId: "a0000000000000012",
        label: "Reuse the baseline",
        phaseTitle: "Audit",
        cached: true,
        resultPreview: "Baseline",
      },
      {
        type: "workflow_agent",
        agentId: "a0000000000000010",
        phaseTitle: "Audit",
        model: "claude-sonnet-4-5",
        state: "done",
        tokens: 2100,
        toolCalls: 5,
        durationMs: 40_000,
      },
      {
        type: "workflow_agent",
        agentId: "a0000000000000011",
        phaseTitle: "Report",
        state: "running",
        tokens: 1300,
      },
    ],
  });
}

// ─── Alpha and beta: sessions tied on their last activity ───────────────────

// Their transcripts end at one time, the latest of the store, so only their
// IDs order them, across both projects
{
  const ties: Array<[string, string, string]> = [
    [BETA, "/work/beta", "First tied prompt"],
    [ALPHA, "/work/alpha", "Second tied prompt"],
    [BETA, "/work/beta", "Third tied prompt"],
  ];
  for (const [index, [project, cwd, prompt]] of ties.entries()) {
    const id = sessionUuid("f", index + 1);
    const t = transcript(id, cwd, "2026-01-03T00:00:00Z");
    t.user(prompt);
    t.assistant(`msg_t${index + 1}`, [text("Tied answer")]);
    write(project, `${id}.jsonl`, t.entries);
  }
}

// ─── A store of damaged and unusual transcripts ─────────────────────────────

{
  const DAMAGE = "-work-damage";
  const lines = (entries: Entry[]) =>
    entries.map((entry) => JSON.stringify(entry));
  const writeLines = (file: string, text: string) => {
    const target = path.join(damageRoot, DAMAGE, file);
    mkdirSync(path.dirname(target), {recursive: true});
    writeFileSync(target, text);
  };

  // A malformed line between two linked entries, and an entry with a
  // timestamp of the wrong type
  const malformed = sessionUuid("9", 1);
  const m = transcript(malformed, "/work/damage", "2026-01-04T01:00:00Z");
  m.user("Before the malformed line");
  m.assistant("msg_m1", [text("Answer before")]);
  const before = lines(m.entries);
  m.entries.length = 0;
  m.user("After the malformed line");
  m.assistant("msg_m2", [text("Answer after")]).timestamp = 1767488400000;
  writeLines(
    `${malformed}.jsonl`,
    [...before, '{"type":"user","message":{"role":', ...lines(m.entries)].join(
      "\n",
    ) + "\n",
  );

  // Cut off in the middle of its last line
  const truncated = sessionUuid("9", 2);
  const c = transcript(truncated, "/work/damage", "2026-01-04T02:00:00Z");
  c.user("Prompt before the cut");
  c.assistant("msg_c1", [text("Answer before the cut")]);
  c.user("Prompt cut off");
  const whole = lines(c.entries);
  const cut = whole.pop()!;
  writeLines(
    `${truncated}.jsonl`,
    [...whole, cut.slice(0, Math.floor(cut.length / 2))].join("\n"),
  );

  // A whole last line without its newline
  const open = sessionUuid("9", 3);
  const o = transcript(open, "/work/damage", "2026-01-04T03:00:00Z");
  o.user("Prompt before the open line");
  o.assistant("msg_o1", [text("Answer on the open line")]);
  writeLines(`${open}.jsonl`, lines(o.entries).join("\n"));

  // Two entries off the thread share a uuid, and the second names it as its
  // parent (issue #2)
  const cycle = sessionUuid("9", 4);
  const y = transcript(cycle, "/work/damage", "2026-01-04T04:00:00Z");
  const hello = y.user("Hello");
  const style = {
    type: "attachment",
    attachment: {type: "output_style", style: "plain"},
  };
  const repeated = y.node(style);
  y.node({...style, uuid: undefined}, repeated.uuid as string).uuid =
    repeated.uuid;
  y.assistant("msg_y1", [text("Hi")], hello.uuid as string);
  write(DAMAGE, `${cycle}.jsonl`, y.entries, damageRoot);

  // An entry repeats an earlier uuid under a later entry, so the walk back
  // from the last entry loops
  const loop = sessionUuid("9", 5);
  const l = transcript(loop, "/work/damage", "2026-01-04T05:00:00Z");
  l.user("Looping prompt");
  const answer = l.assistant("msg_l1", [text("Looping answer")]);
  const second = l.user("Second prompt");
  l.push({...answer, parentUuid: second.uuid});
  l.assistant("msg_l2", [text("Last answer")], second.uuid as string);
  write(DAMAGE, `${loop}.jsonl`, l.entries, damageRoot);
}

console.log(`Wrote fixtures to ${root}`);

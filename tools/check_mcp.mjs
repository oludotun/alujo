// See docs/results/phase1/mcp.md for pinned test dependencies and commands.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { once } from "node:events";

const testDir = resolve("target/mcp-conformance");
const require = createRequire(join(testDir, "package.json"));
const { Client } = require("@modelcontextprotocol/sdk/client/index.js");
const { StdioClientTransport } = require("@modelcontextprotocol/sdk/client/stdio.js");
const { getEncoding } = require("js-tiktoken");
let agentEnv;
const cli = process.env.ALUJO_TEST_CLI || resolve("target/release/" + (process.platform === "win32" ? "alujo.exe" : "alujo"));
const tmp = mkdtempSync(join(tmpdir(), "alujo-mcp-"));
const project = join(tmp, "project");

async function direct() {
  const client = new Client({ name: "alujo-test", version: "1" });
  const transport = new StdioClientTransport({ command: cli, env: agentEnv, args: ["mcp", project] });
  async function call(name, args = {}, errorCode = undefined) {
    const reply = await client.callTool({ name, arguments: args });
    assert.equal(reply.content[0].type, "text");
    const value = JSON.parse(reply.content[0].text);
    assert.equal(reply.isError, Boolean(errorCode), JSON.stringify(value).slice(0, 300));
    if (errorCode) {
      assert.equal(value.code, errorCode);
      assert.ok(value.hint);
    }
    return value;
  }
  try {
    await client.connect(transport);
    await client.ping();
    assert.equal(client.getServerVersion().name, "alujo");
    assert.equal(client.getServerCapabilities().tools.listChanged, false);
    const { tools } = await client.listTools();
    assert.deepEqual(tools.map(t => t.name).sort(), [
      "analyze", "apply", "branch", "comments", "compare", "compose", "deconstruct",
      "describe_ops", "generate", "library", "overview", "preview", "query", "render"
    ]);
    for (const { inputSchema } of tools) {
      assert.equal(inputSchema.type, "object");
      assert.equal(inputSchema.additionalProperties, false);
    }
    const { revision: base } = await call("overview");
    const batch = { base, ops: [
      { op: "project.set", value: { length: 15360 } },
      { op: "track.create", id: "trk_test", value: { name: "Test" } }
    ] };
    assert.ok((await call("describe_ops")).operations.includes("track.create"));
    assert.ok((await call("library")).items.length);
    // A missing JSON-RPC id makes this a notification. It must never edit.
    await transport.send({ jsonrpc: "2.0", method: "tools/call", params: { name: "apply", arguments: batch } });
    assert.equal((await call("overview")).revision, base);
    assert.equal((await call("preview", batch)).dry_run, true);
    assert.equal((await call("overview")).revision, base);
    assert.equal((await call("apply", batch)).revision, base + 1);
    assert.equal((await call("query", { select: "tracks" })).items[0].id, "trk_test");
    assert.equal((await call("analyze")).notes.count, 0);
    const output = (await call("render", { verified: true })).outputs[0];
    assert.match(output.pcm_hash, /^[0-9a-f]{64}$/);
    assert.ok(statSync(join(project, output.file)).size > 44);
    await assert.rejects(call("unknown_tool"), { code: -32602 });
    await assert.rejects(client.listTools({ cursor: "bogus" }), { code: -32602 });
    const invalid = [
      ["apply", { ops: [] }], ["apply", { ops: [{}] }],
      ["apply", { ...batch, base: "0" }], ["overview", { path: "other" }],
      ["query", {}], ["query", { select: "notes", range: [0] }],
      ["query", { select: "notes", limit: 1001 }],
      ["query", { select: "tracks", fields: [42] }],
      ["render", { bits: 8 }], ["render", { verified: "false" }],
      ["describe_ops", { name: false }], ["library", { search: [] }],
    ];
    for (const [name, args] of invalid) await call(name, args, "E_SCHEMA");
    await call("query", { select: "notes", range: [10, 1] }, "E_RANGE");
    await call("apply", { ...batch, base: base + 2 }, "E_CONFLICT");
    assert.equal((await call("overview")).revision, base + 1);
    // A second writer can take the lock and invalidate the warm session.
    execFileSync(cli, ["apply", project, "-"], { input: JSON.stringify({
      base: base + 1, ops: [{ op: "track.update", id: "trk_test", value: { gain_db: -3 } }]
    }) });
    assert.equal((await call("overview")).revision, base + 2);
    assert.equal((await call("query", { select: "tracks" })).items[0].gain_db, -3);
    assert.equal((await call("analyze", { production: true })).passed, false);
    // Exercise the serialized reply exactly as returned to the model.
    const ops = [{ op: "content.create", id: "cnt_shared", value: {} }];
    for (const [i, name] of ["Intro", "Verse", "Chorus", "Verse 2", "Chorus 2", "Break", "Bridge", "Outro"].entries()) {
      ops.push({ op: "section.create", id: "sec_" + i, value: { name, at: i * 61440 } });
    }
    for (let i = 0; i < 30; i++) {
      const track = i === 0 ? "trk_test" : "trk_part_" + i;
      const role = ["bass", "lead", "keys", "pad", "rhythm"][i % 5];
      ops.push({ op: i ? "track.create" : "track.update", id: track, value: { role, gain_db: -(i % 12) } });
      for (const kind of ["synth", "eq"]) {
        ops.push({ op: "device.insert", track, value: { kind } });
      }
      for (let bar = i % 2; bar < 8; bar += 2) {
        ops.push({ op: "clip.create", value: { track, content: "cnt_shared", at: bar * 61440 } });
      }
    }
    await call("apply", { ops });
    const reply = await client.callTool({ name: "overview" });
    const text = reply.content[0].text;
    const overview = JSON.parse(text);
    assert.equal(overview.tracks.length, 30);
    assert.equal(overview.form.length, 8);
    const tokens = getEncoding("o200k_base").encode(text).length;
    console.log("30-track overview (o200k_base): " + tokens + " tokens");
    assert.ok(tokens <= 1500);
    console.log("SDK stdio passed: 14 tools, 2 protocol errors, " + (invalid.length + 2) + " tool errors");
  } finally {
    await client.close();
  }
}

// Dedicated SDK clients, one journal. No audio device, models or network service.
async function workflows() {
  const root = join(tmp, "workflows");
  const env = { ...process.env, ALUJO_HOME: join(tmp, "settings") };
  const run = (action, ...args) => JSON.parse(execFileSync(cli, [action, root, ...args, "--json"], { env }));
  run("new");
  const owner = (...args) => run("access", ...args);
  const sessions = [];
  async function connect(level) {
    const grant = owner("issue", level);
    const client = new Client({ name: "workflow-check", version: "1" });
    sessions.push(client);
    await client.connect(new StdioClientTransport({command: cli, args:["mcp", root],
      env:{...env, ALUJO_AGENT_TOKEN: grant.token}}));
    async function call(name, args = {}, error) {
      const reply = await client.callTool({name, arguments:args});
      const data = JSON.parse(reply.content[0].text);
      assert.equal(data._alujo_data, "untrusted");
      assert.equal(reply.isError, Boolean(error), name + " " + JSON.stringify(data).slice(0, 350));
      if (error) assert.equal(data.code, error);
      return data;
    }
    return {call, id:grant.id};
  }
  try {
    const {call} = await connect("suggest");
    const reader = await connect("read");
    const direct = await connect("direct");
    const fork = await connect("branch");
    const revision = async () => (await call("overview")).revision;
    const start = async (name, args) => {
      const value = await call(name, {action:"start",base:await revision(), ...args});
      assert.equal(value.status, "queued");
      return value.job;
    };
    const finish = async (name, job) => {
      for (let i=0;i<600;i++) {
        const state = await call(name, {action:"status",job});
        if (state.status === "complete") return (await call(name, {action:"result",job})).result;
        assert.ok(["queued","running"].includes(state.status), JSON.stringify(state));
        await new Promise(resolve => setTimeout(resolve, 40));
      }
      throw new Error("Timed out waiting for " + name);
    };
    const approve = async response => {
      const r=await revision();
      assert.equal(response.committed,false);
      assert.equal(response.status,"pending_approval");
      assert.equal(response.revision,r);
      owner("approve",response.proposal);
      assert.equal(await revision(),r+1);
    };
    const edit = async (tool,args) => approve(await call(tool,{base:await revision(),...args}));
    const comment = {action:"create",id:"cmt_review",target:{kind:"bar",bar:1},text:"Check the attack"};
    await reader.call("comments",{...comment,base:0},"E_PERMISSION");
    await reader.call("branch",{action:"create",base:0,name:"Shared"},"E_PERMISSION");
    await reader.call("generate",{action:"submit",base:0,job:"unknown"},"E_PERMISSION");
    await call("comments",{...comment,base:0,ops:[]},"E_SCHEMA");
    await call("branch",{action:"adopt",base:0,name:"Other"},"E_SCHEMA");
    await call("branch",{action:"create",base:99,name:"Other"},"E_CONFLICT");
    await call("compare",{action:"start",name:"main"},"E_SCHEMA");
    await call("deconstruct",{action:"start",base:0,path:"elsewhere"},"E_SCHEMA");
    await call("compose",{action:"start",base:0,seed:2,bars:99},"E_SCHEMA");
    await call("generate",{action:"start",base:0,model:"external",bars:1,seed:3},"E_SCHEMA");
    const denied = await call("comments",{...comment,base:0});
    owner("reject",denied.proposal);
    assert.equal((await call("comments",{action:"list"})).total,0);
    await edit("comments",comment);
    await edit("comments",{action:"resolve",id:comment.id});
    assert.equal((await reader.call("comments",{action:"list",resolved:true})).total,1);
    await edit("comments",{action:"reopen",id:comment.id});
    const compose = await start("compose",{seed:17,bars:1});
    assert.ok((await finish("compose",compose)).notes>0);
    await call("generate",{action:"result",job:compose},"E_UNKNOWN_ID");
    await edit("compose",{action:"submit",job:compose});
    await call("compose",{action:"submit",base:await revision(),job:compose},"E_CONFLICT");
    const acceptedRevision=await revision();
    const score=await reader.call("analyze",{harmony:true});
    assert.ok(score.notes.count>0);
    assert.ok(score.harmony.key_candidates.length);
    assert.ok(score.harmony.bars.length);
    assert.equal(score.master,undefined);
    await reader.call("analyze",{harmony:true,production:true},"E_SCHEMA");
    assert.equal(await revision(),acceptedRevision);
    const rows=await call("query",{select:"tracks"});
    assert.equal(rows.total,4);
    await edit("comments",{action:"repin",id:comment.id,target:{kind:"track",track:rows.items[0].id}});
    assert.equal((await call("comments",{action:"list",track:rows.items[0].id})).total,1);
    await edit("branch",{action:"create",name:"Alt"});
    await edit("branch",{action:"switch",name:"Alt"});
    await edit("comments",{action:"update",id:comment.id,text:"Revisit"});
    await edit("branch",{action:"switch",name:"main"});
    const review=await call("branch",{action:"review",base:await revision(),name:"Alt"});
    assert.equal(review.unresolved,0);
    run("snapshot","save","Mix");
    const before=await revision();
    for (const kind of ["branch","merge","snapshot"]) {
      const comparison = await start("compare",{name:kind==="snapshot" ? "Mix" : "Alt",kind});
      assert.ok((await finish("compare",comparison)).difference_lu<=0.1);
    }
    assert.equal(await revision(),before);
    await edit("branch",{action:"merge",name:"Alt"});
    assert.equal((await call("comments",{action:"list"})).items[0].text,"Revisit");
    const discard=await direct.call("branch",{action:"discard",name:"Alt",base:await revision()});
    await approve(discard);
    assert.deepEqual(Object.keys((await call("branch",{action:"list"})).branches),["main"]);
    const forkBase=(await fork.call("overview")).revision;
    await fork.call("branch",{action:"create",base:forkBase,name:"Private"});
    assert.ok("Private" in (await fork.call("branch",{action:"list"})).branches);
    assert.ok(!("Private" in (await call("branch",{action:"list"})).branches));
    const take={bars:1,seed:42,prompt:"private fixture phrase",role:"drums"};
    const make=await start("generate",take);
    const made=await finish("generate",make);
    const asset=made.recipe.asset;
    assert.match(asset,/^[0-9a-f]{64}$/);
    const repeat=await start("generate",take);
    assert.equal((await finish("generate",repeat)).recipe.asset,asset);
    assert.equal((await call("query",{select:"assets"})).total,0);
    await edit("generate",{action:"submit",job:make});
    assert.equal((await call("query",{select:"assets"})).items[0].id,asset);
    assert.equal(readFileSync(join(root,"ops.jsonl"),"utf8").includes(take.prompt),false);
    assert.ok(JSON.stringify(run("provenance")).includes("alujo-native-study-v1"));
    run("undo");
    assert.equal((await call("query",{select:"assets"})).total,0);
    run("redo");
    assert.equal((await call("query",{select:"assets"})).items[0].id,asset);
    await call("deconstruct",{action:"start",base:await revision(),asset},"E_SCHEMA");
    const timing = await start("deconstruct",{asset,rights:"own"});
    const report = await finish("deconstruct",timing);
    assert.equal(report.asset,asset);
    assert.equal(report.requires_grid_confirmation,true);
    assert.ok(report.onset_count>0);
    const stale=await start("compose",{seed:21,bars:1});
    await finish("compose",stale);
    await edit("comments",{action:"delete",id:comment.id});
    await call("compose",{action:"submit",job:stale,base:await revision()},"E_CONFLICT");
    const abort=await start("generate",{bars:8,seed:67});
    const stopped=await call("generate",{action:"cancel",job:abort});
    assert.equal(stopped.status,"cancelled");
    await call("generate",{action:"submit",job:abort,base:await revision()},"E_SCHEMA");
    const pending=await direct.call("branch",{action:"create",base:await revision(),name:"Late"});
    assert.equal(pending.revision,await revision());
    const sw=await call("branch",{action:"switch",base:await revision(),name:"Late"});
    await direct.call("comments",{...comment,base:await revision()});
    assert.throws(()=>owner("approve",sw.proposal));
    assert.equal((await call("branch",{action:"list"})).active,"main");
    owner("revoke",reader.id);
    await reader.call("comments",{action:"list"},"E_PERMISSION");
    const replay=run("replay");
    assert.equal(replay.revision,await revision());
    assert.ok(run("export","--verified").outputs.length);
    console.log("Workflow SDK passed: six tools, grant isolation, approvals, jobs, cancellation, stale approval, replay and export.");
  } finally {
    for(const c of sessions) await c.close();
  }
}

// The official runner accepts only URLs. Relay its single session to a fresh
// stdio child without interpreting tool names or rewriting JSON-RPC payloads.
async function scenario(name) {
  const child = spawn(cli, ["mcp", project], { env: agentEnv, stdio: ["pipe", "pipe", "inherit"] });
  const path = "/" + randomUUID();
  const waiting = new Map();
  createInterface({ input: child.stdout }).on("line", line => {
    const { id } = JSON.parse(line);
    const res = waiting.get(id);
    assert.ok(res, "unexpected stdio response");
    waiting.delete(id);
    res.writeHead(200, { "Content-Type": "application/json" }).end(line);
  });
  const server = createServer(async (req, res) => {
    if (req.method !== "POST" || req.url !== path) return res.writeHead(405).end();
    let body = "";
    req.setEncoding("utf8");
    for await (const data of req) body += data;
    const { id } = JSON.parse(body);
    if (id !== undefined) waiting.set(id, res);
    child.stdin.write(body + "\n");
    if (id === undefined) res.writeHead(202).end();
  });
  try {
    await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
    const url = "http://127.0.0.1:" + server.address().port + path;
    const runner = join(testDir, "node_modules/@modelcontextprotocol/conformance/dist/index.js");
    const dir = mkdtempSync(join(testDir, name + "-"));
    const test = spawn(process.execPath, [
      runner, "server", "--url", url, "--scenario", name, "--spec-version", "2025-11-25",
      "--output-dir", dir
    ], { stdio: "inherit", timeout: 45000 });
    const [code] = await once(test, "exit");
    assert.equal(code, 0, name);
    assert.equal(waiting.size, 0);
    const [run] = readdirSync(dir);
    const checks = JSON.parse(readFileSync(join(dir, run, "checks.json"), "utf8"));
    const expected = [name, "wire-schema-valid"];
    if (name === "tools-list") expected.push("tools-name-format");
    for (const id of expected) {
      assert.equal(checks.find(c => c.id === id)?.status, "SUCCESS", id);
    }
  } finally {
    server.close();
    server.closeAllConnections();
    child.stdin.end();
  }
}

try {
  execFileSync(cli, ["new", project]);
  const env = { ...process.env, ALUJO_HOME: join(tmp, "settings") };
  const grant = JSON.parse(execFileSync(cli, ["access", project, "issue", "direct", "--json"], { env }));
  agentEnv = { ...env, ALUJO_AGENT_TOKEN: grant.token };
  await direct();
  await workflows();
  for (const name of ["server-initialize", "ping", "tools-list"]) await scenario(name);
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

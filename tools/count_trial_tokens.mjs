// Count saved tool payloads, excluding protocol framing, prompts and model reasoning.
import {createRequire} from "node:module";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
const require = createRequire(resolve("target/mcp-conformance/package.json"));
const area = process.argv.includes("--arranged") ? "target/arranged/" : "target/trials/";
const encoding = require("js-tiktoken").getEncoding("o200k_base");
const count = v => encoding.encode(JSON.stringify(v)).length;
console.log("trial,calls,request_tokens,result_tokens");
for (const model of "ab") {
  for (let i = 1; i <= 5; i++) {
    const id = model + i;
    const rows = readFileSync(area + id + "/calls.jsonl", "utf8").trim().split("\n").map(JSON.parse);
    const tokens = key => rows.reduce((n, row) => n + count(row[key]), 0);
    console.log([id, rows.length, tokens("request"), tokens("result")].join(","));
  }
}

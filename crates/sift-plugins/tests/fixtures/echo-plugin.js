// Test fixture plugin for the sift-plugins host tests. Speaks newline-delimited JSON-RPC 2.0
// on stdin/stdout. Behaviour is driven by the `raw` query text so one process exercises many
// cases:
//
//   raw == "hello"   -> one result item
//   raw == "$TEST"   -> one item whose title does NOT contain the raw text (tests that the host
//                       engine does not re-filter plugin items by text)
//   raw == "SLEEP"   -> sleeps 2s before answering (timeout test)
//   raw == "CRASH"   -> exits 1 without answering (crash/restart test)
//   otherwise        -> []
//
// stderr is used to log a line (the host should capture it under the sift_plugins target).

const readline = require("readline");

function respond(id, obj) {
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, ...obj }) + "\n");
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });

process.stderr.write("echo-plugin started\n");

rl.on("line", (line) => {
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  const id = msg.id;
  const method = msg.method;
  const params = msg.params || {};

  if (method === "initialize") {
    respond(id, { result: { ok: true, name: "Echo", categories: ["other"] } });
  } else if (method === "query") {
    const raw = String(params.raw || "");
    if (raw === "CRASH") {
      process.exit(1);
    }
    if (raw === "SLEEP") {
      setTimeout(() => respond(id, { result: { items: [] } }), 2000);
      return;
    }
    if (raw === "hello") {
      respond(id, {
        result: {
          items: [
            {
              id: "echo:hello",
              title: "Hello from echo",
              subtitle: "fixture",
              category: "other",
              icon: { type: "symbol", name: "sparkle" },
              score: 0.9,
              provider: "echo",
              badge: null,
              actions: [],
              preview: { type: "none" },
            },
          ],
        },
      });
    } else if (raw === "$TEST") {
      respond(id, {
        result: {
          items: [
            {
              id: "echo:test",
              title: "Echo Result",
              subtitle: "title does not contain the raw query",
              category: "other",
              icon: { type: "symbol", name: "sparkle" },
              score: 0.8,
              provider: "echo",
              badge: null,
              actions: [
                {
                  id: "echo:test:copy",
                  title: "Copy",
                  kind: { type: "copyText", text: "echo" },
                  isPrimary: false,
                },
                {
                  id: "echo:test:custom",
                  title: "Custom",
                  kind: { type: "custom", handler: "boom" },
                  isPrimary: true,
                },
              ],
              preview: { type: "text", title: "Echo", body: "inline preview" },
            },
          ],
        },
      });
    } else {
      respond(id, { result: { items: [] } });
    }
  } else if (method === "preview") {
    respond(id, {
      result: {
        preview: {
          type: "text",
          title: "Echo preview",
          body: "resolved via preview RPC",
        },
      },
    });
  } else if (method === "action") {
    const message = params.input != null ? "input:" + JSON.stringify(params.input) : "echo action ran";
    respond(id, {
      result: {
        outcome: { status: "executed", message, dismissOverlay: false },
      },
    });
  } else if (method === "shutdown") {
    respond(id, { result: { ok: true } });
    process.exit(0);
  } else {
    respond(id, { error: { code: -32601, message: "unknown method" } });
  }
});

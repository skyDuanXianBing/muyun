// No session or tools. Never pass command handlers, prompt bodies or file
// locations over the pipe. This probe runs in a private empty directory.
import { writeSync } from "node:fs";
export default function (pi) {
  pi.on("session_start", (_event, ctx) => {
    const all = pi.getCommands();
    if (all.length <= 1024) {
      const rows = all.map(({name, description, source}) => ({
        name, source, description: description?.slice(0, 300),
      }));
      writeSync(1, "herdr-commands:" + JSON.stringify(rows) + "\n");
    }
    ctx.shutdown();
  });
}

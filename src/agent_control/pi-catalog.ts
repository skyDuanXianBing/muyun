// Loaded explicitly in an ephemeral, tool-free Pi RPC process. RPC redirects
// console output. Write only the allowlisted projection to the dedicated pipe.
import { writeSync } from "node:fs";
import { getSupportedThinkingLevels } from "@earendil-works/pi-ai/compat";

export default function (pi) {
  pi.on("session_start", (_event, ctx) => {
    const models = ctx.scopedModels.length
      ? ctx.scopedModels.map((entry) => entry.model)
      : ctx.modelRegistry.getAvailable();
    const list = models.slice(0, 1024).map((m) => ({
      provider: m.provider,
      model: m.id,
      current: m.provider === ctx.model?.provider && m.id === ctx.model?.id,
      thinking: m.provider === ctx.model?.provider && m.id === ctx.model?.id ? pi.getThinkingLevel() : undefined,
      contextWindow: Number.isSafeInteger(m.contextWindow) && m.contextWindow > 0 ? m.contextWindow : undefined,
      vision: m.input?.includes("image") === true,
      efforts: getSupportedThinkingLevels(m),
    }));
    writeSync(1, "herdr-models:" + JSON.stringify(list) + "\n");
    ctx.shutdown();
  });
}

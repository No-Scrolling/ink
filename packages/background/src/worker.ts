import { onNativeMessage } from "ink/native";
import { runComputation, runRegisteredTask } from "./index";

declare const __inkPost: (message: string) => void;
export function startWorker() {
  const controller = new AbortController();
  let started = false;
  onNativeMessage("cancel-task", () => controller.abort());
  onNativeMessage("run-compute", message => {
    if (started || typeof message.task !== "string") throw new Error("Invalid worker invocation");
    started = true;
    void runComputation(message.task, message.input)
      .then(value => __inkPost(JSON.stringify({ type: "compute-result", value })))
      .catch(error => __inkPost(JSON.stringify({ type: "compute-error", message: String(error) })));
  });
  onNativeMessage("run-task", message => {
    if (started || typeof message.task !== "string") throw new Error("Invalid worker invocation");
    started = true;
    void runRegisteredTask(message.task, message.input, controller.signal).then(
      result => __inkPost(JSON.stringify({ type: "task-result", result })),
      error => {
        console.error("Background task failed", error);
        __inkPost(JSON.stringify({ type: "task-result", result: { status: "failed", reason: error instanceof Error ? error.name : "unexpected" } }));
      },
    );
  });
  __inkPost(JSON.stringify({ type: "worker-ready" }));
}

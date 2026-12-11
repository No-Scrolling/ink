import { defineCompute } from "@ink/background";

let runs = 0;
export const sum = defineCompute("sum", (count: number) => {
  let total = 0;
  for (let i = 1; i <= count; i++) total += i;
  return { total, runs: ++runs };
});

export const busy = defineCompute("busy", () => {
  for (;;) {
    // Only an interrupted worker runtime can finish this job.
  }
});

import "@ink/network";
import { Stack, Text } from "ink";
import { defineOverlay } from "@ink/overlays";
import { useEffect } from "react";
import { readFixture } from "./errors";
import { origin, records } from "./records";

// A new runtime starts counting again.
let mounts = 0;

function Panel({ label }: { label: string }) {
  if (label === "broken") readFixture("overlay");
  useEffect(() => { mounts++; }, []);
  useEffect(() => {
    void (async () => {
      const reply = await (await fetch(`${origin}/healthy`)).text();
      await records("overlay").add({ label, mounts, reply });
    })();
  }, [label]);
  return <Stack justify="center" align="center"><Text>{label}</Text></Stack>;
}

export const panel = defineOverlay({ id: "contract.panel", component: Panel });

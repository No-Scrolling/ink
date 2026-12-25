import { createElement, useEffect, useMemo, useState } from "ink/internal/react";
import { Button, Field, Image, Stack, useAction } from "ink";
import { NativeError } from "ink/native";
import { useNativeController } from "ink/internal/controller";
import type { FileRef } from "@ink/files";

const previewController = Symbol("previewController");
// An app that only scans codes leaves out what shows a photo, and with it Ink's support for images.
let takesPhotos = false;

export const codeFormats = ["qr", "aztec", "data-matrix", "pdf417", "codabar", "code-39", "code-93", "code-128", "ean-8", "ean-13", "itf", "upc-a", "upc-e"] as const;
export type CodeFormat = typeof codeFormats[number];
export interface CodeScan { text: string; format: CodeFormat; rawBytes: Uint8Array | null }
export interface CapturedPhoto { file: FileRef & { width: number; height: number; mimeType: "image/jpeg" }; capturedAt: number }
interface CameraState<T> {
  status: "idle" | "opening" | "active" | "review" | "ready" | "error";
  ready: boolean;
  value: T | null;
  reviewSource: string | null;
  saving: boolean;
  error: Error | null;
}
function initial<T>(): CameraState<T> { return { status: "idle", ready: false, value: null, reviewSource: null, saving: false, error: null }; }
export function useSession<T>(kind: "photo" | "scanner", decode: (value: unknown) => T, config = "{}") {
  if (kind === "photo") takesPhotos = true;
  const [state, setState] = useState<CameraState<T>>(initial);
  const [previewId, setPreviewId] = useState<number | null>(null);
  const controller = useNativeController("camera");
  useEffect(() => {
    setState(initial());
    setPreviewId(null);
    const fail = (error: unknown) => setState({ ...initial<T>(), status: "error", error: error instanceof Error ? error : new Error(String(error)) });
    return controller.attach({ kind, config: JSON.parse(config) }, value => {
      try {
        if (typeof value !== "object" || value === null || !("status" in value)) throw new NativeError("protocol", "Invalid camera state");
        if ("reviewSource" in value) {
          if (typeof value.reviewSource !== "string") throw new NativeError("protocol", "Invalid photo review source");
          const source = value.reviewSource;
          setState(previous => source ? { ...previous, status: "review", ready: false, reviewSource: source, saving: "saving" in value && value.saving === true }
            : previous.status === "review" ? { ...initial<T>(), status: "active", ready: true } : previous);
          return;
        }
        const status = value.status;
        if (status === "error") {
          if (!("error" in value) || typeof value.error !== "object" || value.error === null
            || !("kind" in value.error) || typeof value.error.kind !== "string"
            || !("message" in value.error) || typeof value.error.message !== "string") throw new NativeError("protocol", "Invalid camera error");
          fail(new NativeError(value.error.kind, value.error.message, "retryable" in value.error && value.error.retryable === true));
        } else if ((status === "ready" || (status === "active" && kind === "scanner" && "value" in value && typeof value.value === "object" && value.value !== null && "rawBytes" in value.value)) && "value" in value) {
          setState({ ...initial<T>(), status, ready: status === "active", value: decode(value.value) });
        } else if (status === "idle" || status === "opening" || status === "active") {
          setState({ ...initial<T>(), status, ready: status === "active" });
        } else throw new NativeError("protocol", "Invalid camera status");
      } catch (error) { fail(error); }
    }, fail, setPreviewId);
  }, [kind, decode, config, controller]);
  const commands = useMemo(() => {
    const call = async (operation: string) => {
      if (!controller.current) throw new NativeError("unavailable", "Camera is not attached");
      await controller.current.call(operation);
    };
    return { capture: () => call("capture"), open: () => call("open"), retake: () => call("retake"), accept: () => call("use-photo") };
  }, [controller]);
  return { kind, state, [previewController]: previewId, ...commands };
}
export function CameraPreview({ controller }: { controller: ReturnType<typeof useSession<CapturedPhoto>> | ReturnType<typeof useSession<CodeScan>> }) {
  const command = useAction((run: () => Promise<void>) => run());
  const { state, [previewController]: previewId } = controller;
  let content;
  if (takesPhotos && state.reviewSource) {
    content = createElement(Stack, { align: "stretch", gap: 47 },
      createElement(Image, { src: state.reviewSource, width: 300, height: 340 }),
      createElement(Button, { disabled: command.status === "pending", onPress: () => command.run(controller.retake) }, "Retake"),
      createElement(Button, { disabled: state.saving || command.status === "pending", onPress: () => command.run(controller.accept) }, state.saving ? "Saving photo…" : "Use photo"));
  } else if (state.status === "ready" && state.value) {
    content = createElement(Stack, { align: "stretch", gap: 47 },
      "text" in state.value ? createElement(Field, { label: "Code" }, state.value.text) : takesPhotos ? createElement(Image, { src: state.value.file.src, width: 300, height: 340 }) : null,
      createElement(Button, { disabled: command.status === "pending", onPress: () => command.run(controller.open) }, controller.kind === "photo" ? "Take another photo" : "Scan again"));
  } else if (state.error) {
    content = createElement(Stack, {}, createElement(Field, { label: "Camera" }, state.error.message),
      createElement(Button, { disabled: command.status === "pending", onPress: () => command.run(controller.open) }, "Try again"));
  } else if (previewId !== null) {
    content = createElement("CameraPreview", { controller: previewId, kind: controller.kind });
  } else content = createElement(Field, { label: "Camera" }, "Connecting...");
  return command.status === "error" ? createElement(Stack, {}, content, createElement(Field, { label: "Camera action" }, command.error.message)) : content;
}

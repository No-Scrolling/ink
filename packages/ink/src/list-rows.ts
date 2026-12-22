export type NativeListItem = { key: string; values: unknown; measurementKey: string | number | null };
export type ListSplice = { index: number; remove: number; items: NativeListItem[] };

// What the renderer needs of a compiled list's rows. Their storage and diffing come
// with the lists, so an app without one does not carry them.
export abstract class ListRows {
  abstract toArray(): NativeListItem[];
  abstract changesSince(previous: ListRows): {
    patch: { keys?: string[]; splices?: ListSplice[] } | undefined;
    changes: NativeListItem[];
    indices: number[];
    reordered: boolean;
    afterRows: NativeListItem[] | undefined;
  };
}

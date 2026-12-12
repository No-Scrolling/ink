import { collectionSource, savedCollection, type Collection, type CollectionOptions } from "ink/internal/collection";
import { callNative } from "ink/native";

/** Open a snapshot by name, or an empty collection on first use. Key and search
 * fields must match. Changes stay local until you call saveCollection. */
export async function openSavedCollection<T extends object>(name: string, options: CollectionOptions<T>): Promise<Collection<T>> {
  return savedCollection(name, options);
}

/** Atomically replace the saved copy. Existing readers keep their version.
 * Use 1–128 ASCII letters, digits, underscores or hyphens for the name. */
export async function saveCollection<T extends object>(name: string, collection: Collection<T>, options: { signal?: AbortSignal } = {}): Promise<void> {
  await callNative("ink.collection", "save", { id: collectionSource(collection).id, name }, options);
}

/** Remove the saved copy without closing open readers. */
export async function deleteSavedCollection(name: string): Promise<void> {
  await callNative("ink.collection", "deleteSaved", { name });
}

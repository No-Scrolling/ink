import Polyglot from "node-polyglot";

const make = (locale: string, phrases: Record<string, unknown>) => new Polyglot({ locale, phrases });

export const checks = {
  english: () => {
    const polyglot = make("en", { hello: "Hello, %{name}", files: "%{smart_count} file |||| %{smart_count} files", menu: { open: "Open" } });
    return [polyglot.t("hello", { name: "Ada" }), polyglot.t("files", 1), polyglot.t("files", 3), polyglot.t("menu.open"), polyglot.t("missing", { _: "fallback %{x}", x: 1 })];
  },
  russian: () => {
    const polyglot = make("ru", { files: "%{smart_count} файл |||| %{smart_count} файла |||| %{smart_count} файлов" });
    return [1, 3, 5, 11, 22].map(count => polyglot.t("files", count));
  },
};

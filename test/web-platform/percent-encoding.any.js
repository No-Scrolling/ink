// The UTF-8 half of url/percent-encoding.window.js, which reads the results from a document.
promise_test(() => fetch("resources/percent-encoding.json").then(response => response.json()).then(units => {
  for (const unit of units) {
    if (typeof unit === "string") continue;
    test(() => {
      const url = new URL(`https://doesnotmatter.invalid/?${unit.input}#${unit.input}`);
      assert_equals(url.hash, `#${unit.output["utf-8"]}`, "fragment");
      assert_equals(url.search, `?${unit.output["utf-8"]}`, "query");
    }, `Input ${unit.input}`);
  }
}), "Loading data…");

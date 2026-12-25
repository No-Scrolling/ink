// Web IDL converts the arguments before `parse` and `canParse` start, so a failing conversion throws.
for (const name of ["parse", "canParse"]) {
  test(() => {
    const failure = new Error("conversion");
    const broken = { toString() { throw failure; } };
    assert_throws_exactly(failure, () => URL[name](broken));
    assert_throws_exactly(failure, () => URL[name]("https://example.com/", broken));
  }, `URL.${name}() throws what a failing conversion throws`);
}

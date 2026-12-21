<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./assets/images/title-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="./assets/images/title-light.png">
  <img src="./assets/images/title-light.png" alt="Ink" width="48">
</picture>
<br><br>
<p>
  <a href="https://github.com/No-Scrolling/ink/releases"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/github/v/release/No-Scrolling/ink?include_prereleases&amp;sort=date&amp;label=release&amp;color=e5e5e5&amp;labelColor=5c5c5c"><source media="(prefers-color-scheme: light)" srcset="https://img.shields.io/github/v/release/No-Scrolling/ink?include_prereleases&amp;sort=date&amp;label=release&amp;color=black"><img src="https://img.shields.io/github/v/release/No-Scrolling/ink?include_prereleases&amp;sort=date&amp;label=release&amp;color=black" alt="Latest Ink release"></picture></a>
  <a href="https://github.com/lightphone/light-sdk/tree/v0.2.7"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/badge/Light%20SDK-0.2.7-e5e5e5?labelColor=5c5c5c"><source media="(prefers-color-scheme: light)" srcset="https://img.shields.io/badge/Light%20SDK-0.2.7-black"><img src="https://img.shields.io/badge/Light%20SDK-0.2.7-black" alt="Light SDK 0.2.7"></picture></a>
  <a href="LICENSE"><picture><source media="(prefers-color-scheme: dark)" srcset="https://img.shields.io/badge/licence-MIT-e5e5e5?labelColor=5c5c5c"><source media="(prefers-color-scheme: light)" srcset="https://img.shields.io/badge/licence-MIT-black"><img src="https://img.shields.io/badge/licence-MIT-black" alt="MIT licence"></picture></a>
</p>

A React and TypeScript framework to create Light Phone III apps. Release builds compile to native code and draw with Ink's Rust/Vulkan renderer.

> [!IMPORTANT]
> Ink is currently under heavy development.

## Install

```sh
curl -fsSL https://ink.noscroll.ing/install.sh | sh
```

Follow the [getting started guide](https://ink.noscroll.ing/get-started) to install Ink and create your first app.

## Example

```tsx
import { useState } from "react";
import { Button, Screen, Stack, Text } from "ink";

export default function Counter() {
  const [count, setCount] = useState(0);

  return (
    <Screen title="Counter" centered>
      <Stack gap={16} align="center">
        <Text size={40}>Count: {count}</Text>
        <Button onPress={() => setCount(value => value + 1)}>
          Increase
        </Button>
      </Stack>
    </Screen>
  );
}
```

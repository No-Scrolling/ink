"use native";
import { useState } from "react";
import { Button, Screen, Stack, Text } from "ink";

export default function Counter() {
  const [count, setCount] = useState(0);
  const [price, setPrice] = useState(4);
  return (
    <Screen title="Counter" centered>
      <Stack gap={16} align="center">
        <Text size={40}>Count: {count}</Text>
        <Text>Total: {count * price + 3}</Text>
        <Button onPress={() => setPrice((value) => value - 1)}>Discount</Button>
        <Button onPress={() => setCount((value) => value + 1)}>Increase</Button>
      </Stack>
    </Screen>
  );
}

import { useState } from "react";
import { Button, Screen, Stack, Text } from "ink";

export default function Counter() {
  const [count, setCount] = useState(0);
  const [price, setPrice] = useState(4);
  const [large, setLarge] = useState(9007199254740991);
  return (
    <Screen title="Counter" centered>
      <Stack gap={16} align="center">
        <Text size={40}>Count: {count}</Text>
        <Text>Total: {count * price + 3}</Text>
        <Text size={16}>{large}</Text>
        <Text size={16}>{large * 1000000}</Text>
        <Button onPress={() => setLarge((value) => value + 1)}>Add one</Button>
        <Button onPress={() => setPrice((value) => value - 1)}>Discount</Button>
        <Button onPress={() => setCount((value) => value + 1)}>Increase</Button>
      </Stack>
    </Screen>
  );
}

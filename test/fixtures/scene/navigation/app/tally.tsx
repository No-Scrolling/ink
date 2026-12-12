"use lazy";

import { useState } from "react";
import { Button, Screen, Text } from "ink";

export default function Tally() {
  const [count, setCount] = useState(0);
  return <Screen title="Tally">
    <Text align="center" onPress={() => setCount(value => value - 1)}>Remaining {count}</Text>
    <Button onPress={() => setCount(value => value + 2)}>Add pair</Button>
    <Button href="/tally">Start another</Button>
  </Screen>;
}

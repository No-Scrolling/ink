import { useEffect, useState } from "react";
import { Button, Screen, Text } from "ink";

export default function Clock() {
  const [seconds, setSeconds] = useState(59);
  useEffect(() => {
    const timer = setInterval(() => setSeconds(value => value + 1), 100);
    return () => clearInterval(timer);
  }, []);
  return <Screen title="Timer">
    <Text>{`Elapsed ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`}</Text>
    <Text>Double {seconds * 2}</Text>
    <Button onPress={() => setSeconds(value => value + 10)}>Skip</Button>
  </Screen>;
}

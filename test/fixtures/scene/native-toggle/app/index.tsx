import { useState } from "react";
import { Button, Screen, Text } from "ink";

export default function Page() {
  const [liked, setLiked] = useState(false);
  const [muted, setMuted] = useState(true);
  const status = liked ? "Saved" : "Missing";
  return (
    <Screen title="Track">
      <Text>Library: {status}</Text>
      <Button onPress={() => setLiked(!liked)}>{liked ? "Unlike" : "Like"}</Button>
      <Text align="center" onPress={() => setMuted(value => !value)}>{!muted ? "Mute" : "Unmute"}</Text>
      <Button onPress={() => setLiked(false)}>Remove</Button>
    </Screen>
  );
}

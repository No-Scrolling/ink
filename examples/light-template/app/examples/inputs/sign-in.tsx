import { useState } from "react";
import { Screen, TextInput } from "ink";

export default function SignIn() {
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  return (
    <Screen title="Sign in">
      <TextInput
        inputMode="plain"
        placeholder="Email"
        value={email}
        onChange={setEmail}
        action="done"
      />
      <TextInput
        inputMode="password"
        placeholder="Password"
        value={password}
        onChange={setPassword}
        action="done"
      />
    </Screen>
  );
}

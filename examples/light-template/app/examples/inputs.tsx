import { Button, Screen } from "ink";

export default function Inputs() {
  return (
    <Screen title="Inputs">
      <Button href="/examples/inputs/text">Text</Button>
      <Button href="/examples/inputs/numpad">Numpad</Button>
      <Button href="/examples/inputs/sign-in">Sign in</Button>
      <Button href="/examples/inputs/affixes">Prefix and suffix</Button>
    </Screen>
  );
}

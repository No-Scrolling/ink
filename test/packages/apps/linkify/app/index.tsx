import { Screen, Text } from "ink";
import { report } from "../../_shared/report";
import { checks } from "./checks";

report(checks);

export default function App() {
  return (
    <Screen>
      <Text>Packages</Text>
    </Screen>
  );
}

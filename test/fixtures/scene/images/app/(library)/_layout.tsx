import { Tabs } from "ink";
import { home, archive } from "ink/icons";

export default function Library() {
  return <Tabs>
    <Tabs.Screen name="saved" icon={home} />
    <Tabs.Screen name="albums" icon={archive} />
  </Tabs>;
}

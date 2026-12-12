import { List, Row, Screen } from "ink";

const albums = Array.from({ length: 200 }, (_, i) => String(i));
export default function Albums() {
  return <Screen title="Other albums">
    <List items={albums} gap={8} keyExtractor={id => id}
      renderItem={id => <Row title={id} image={`https://example.com/album-${id}.png`} />} />
  </Screen>;
}

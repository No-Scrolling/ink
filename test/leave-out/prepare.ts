// Bundles many small apps as a release does. Each has one element or property, because leaving out too
// much only shows in an app which has nothing else that needs what is gone.
import { mkdir, rm, symlink } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { processors, withTurn } from "../turns";

const words = "A long sentence with enough words in it that no screen of this width can show all of it on one line";
const text = (props: string) => `<Text ${props}>${words}</Text>`;
const image = (props: string) => `<Image src="https://ink.invalid/a.jpg" width={300} height={200} ${props} />`;
const rectangle = (props: string) => `<Canvas width={400} height={400}><Rectangle x={20} y={20} width={300} height={300} ${props} /></Canvas>`;
const bars = (props: string, inside = "<Text>Body</Text>") => `<Screen title="Bars" ${props}>${inside}</Screen>`;
const player = (props: string) => `<PlayingScreen title="Song" artists={[{ name: "Singer" }]} playback={playback} ${props} />`;
const input = (props: string) => `<TextInput value="typed" onChange={add} ${props} />`;
const screens = new Set(["Screen", "PlayingScreen", "ConversationScreen", "Confirmation", "Tabs"]);

const views: Record<string, string> = {
  plain: "<Text>Only text</Text>",
  textSize: text("size={18}"), textWidth: text("width={300}"), textWidthOneLine: text("width={300} maxLines={1}"),
  textAlign: text('align="center"'), textJustify: text('align="justify"'), textMaxLines: text("maxLines={2}"),
  textTabular: "<Text tabularNumbers>1117 1171</Text>", textWeight: text('weight="light"'), textLetterSpacing: text("letterSpacing={0.1}"),
  textLineHeight: text("lineHeight={2}"), textScroll: text("scroll"), textStrikethrough: text("strikethrough"),
  textPress: text("onPress={add}"), textLongPress: text("onLongPress={add}"), textDoubleTap: text("onDoubleTap={add}"), textSwipe: text("onSwipe={add}"),
  textLink: `<Text>Some <Text onPress={add}>words to press</Text> inside</Text>`,
  textUrl: text('url="https://ink.invalid"'),
  stackGap: "<Stack gap={40}><Text>One</Text><Text>Two</Text></Stack>",
  stackAxis: '<Stack axis="horizontal"><Text>One</Text><Text>Two</Text></Stack>',
  stackAlign: '<Stack align="end"><Text>One</Text><Text>Longer</Text></Stack>',
  stackJustify: '<Stack axis="horizontal" justify="space-between"><Text>One</Text><Text>Two</Text></Stack>',
  stackPress: "<Stack onPress={add}><Text>One</Text></Stack>", stackHaptic: "<Stack haptic={false} onPress={add}><Text>One</Text></Stack>",
  stackLongPress: "<Stack onLongPress={add}><Text>One</Text></Stack>", stackDoubleTap: "<Stack onDoubleTap={add}><Text>One</Text></Stack>",
  stackSwipe: "<Stack onSwipe={add}><Text>One</Text></Stack>",
  button: "<Button onPress={add}>Press</Button>", buttonLongPress: "<Button onLongPress={add}>Press</Button>",
  buttonDisabled: "<Button disabled onPress={add}>Press</Button>", buttonSelected: "<Button selected onPress={add}>Press</Button>",
  buttonIcon: "<Button icon={settings} onPress={add} />",
  field: '<Field label="Name" onPress={add}>Ink</Field>', fieldDisabled: '<Field label="Name" disabled onPress={add}>Ink</Field>',
  toggle: '<Toggle label="On" value onChange={add} />', toggleSubtitle: '<Toggle label="On" subtitle="More" value={false} onChange={add} />',
  icon: "<Icon name={settings} />", iconSize: "<Icon name={settings} size={90} />", iconTone: '<Icon name={settings} tone="muted" />',
  row: '<Row title="Row" />', rowPress: '<Row title="Row" onPress={add} />', rowLongPress: '<Row title="Row" onLongPress={add} />',
  rowSubtitle: '<Row title="Row" subtitle="Below" />', rowIcons: '<Row title="Row" titleIcon={settings} subtitle="Below" subtitleIcon={settings} />',
  rowImage: '<Row title="Row" image="https://ink.invalid/a.jpg" />', rowSelected: '<Row title="Row" selected />',
  rowMaxLines: `<Row title="${words}" titleMaxLines={1} />`, rowLongTitle: `<Row title="${words}" subtitle="${words}" />`,
  avatar: '<Avatar src="https://ink.invalid/a.jpg" />', avatarUnread: "<Avatar unread />", avatarPress: "<Avatar onPress={add} />",
  image: image(""), imageFit: image('fit="cover"'), imageRotation: image("rotation={90}"), imageBackground: image('background="#404040"'),
  imageCrop: image('fit="cover" zoomable crop={{ zoom: 2, x: 0.5, y: 0.5 }} onCropChange={add}'), imageGuides: image("horizontalGuides={[0.25, 0.5]}"),
  imageOverlay: image('overlay={{ src: "https://ink.invalid/b.png", x: 0, y: 0, width: 0.5, height: 0.5 }}'), imageBleed: image("bleed"),
  imageFillWidth: image("fillWidth"), imageZoomable: image("zoomable"),
  imageZoomableMissing: '<Image src="https://ink.invalid/missing.jpg" width={60} height={200} zoomable />', imageLoop: image("loop"), imagePreload: image('preload={["https://ink.invalid/c.jpg"]}'),
  imagePress: image("onPress={add}"), imagePlayIcon: image("playIcon"), imageVideo: image("videoController={7}"),
  imageSwipe: image("onSwipe={add}"), imageSwipeOneWay: image("onSwipe={add} hasNext={false}"), imageSwipeOtherWay: image("onSwipe={add} hasPrevious={false}"),
  input: input(""), inputFocus: input("autoFocus"), inputPlaceholder: '<TextInput value="" onChange={add} placeholder="Type" />',
  inputAction: input('action="search" onSubmit={add}'), inputMode: input('inputMode="numeric"'), inputPrefix: input('prefix="£"'), inputSuffix: input('suffix="kg"'),
  rectangle: rectangle(""), rectangleFill: rectangle('fill="#404040"'), rectangleStroke: rectangle('stroke="#808080" strokeWidth={6}'),
  rectanglePress: rectangle("onPress={add}"), rectangleLongPress: rectangle("onLongPress={add}"), rectangleDoubleTap: rectangle("onDoubleTap={add}"),
  rectangleSwipe: rectangle("onSwipe={add}"), rectangleDrag: rectangle("onDragStart={add} onDragEnter={add} onDragEnd={add}"),
  canvasRange: "<Canvas width={400} height={100}><CanvasRange x={0} y={0} width={400} height={80} total={100} span={20} initialStart={10} onRangeSeek={add} onRangeStart={add} onRangeCommit={add} /></Canvas>",
  canvasPath: '<Canvas width={400} height={400}><CanvasPath points={[[10, 10], [300, 200]]} /></Canvas>',
  canvasPathStroke: '<Canvas width={400} height={400}><CanvasPath points={[[10, 10], [300, 200]]} stroke="#808080" strokeWidth={9} /></Canvas>',
  canvasText: "<Canvas width={400} height={400}><CanvasText x={50} y={50} width={200} height={90}>Drawn</CanvasText></Canvas>",
  canvasTextStyle: '<Canvas width={400} height={400}><CanvasText x={50} y={50} width={200} height={90} size={40} align="end" colour="#808080" weight="light" tabularNumbers letterSpacing={0.1} lineHeight={2}>Drawn 117</CanvasText></Canvas>',
  canvasIcon: "<Canvas width={400} height={400}><CanvasIcon name={settings} x={50} y={50} size={80} /></Canvas>",
  screen: "<Screen><Text>Body</Text></Screen>", screenTitle: bars(""), screenLongTitle: `<Screen title="${words}"><Text>Body</Text></Screen>`,
  screenBackground: '<Screen background="#404040"><Text>Body</Text></Screen>',
  screenCentered: "<Screen centered><Text>Body</Text></Screen>", screenWide: "<Screen wide><Text>Body</Text></Screen>",
  screenBottomInset: `<Screen bottomInset={false}><Stack gap={400}><Text>1</Text><Text>2</Text><Text>3</Text><Text>4</Text></Stack></Screen>`,
  screenLeft: bars("leftAction={{ icon: settings, onPress: add }}"), screenBack: bars("back={false}"), screenRight: bars("rightAction={{ icon: settings, onPress: add }}"),
  screenActionBar: bars('actionBar={[{ icon: settings, onPress: add }, null, { label: "Act", onPress: add }]}'),
  screenActionBarDisabled: bars('actionBar={[{ label: "Act", disabled: true, onPress: add }]}'),
  screenFooterAction: bars('footerActions={[{ label: "Act", onPress: add }]}'),
  screenFooterActions: bars('footerActions={[{ label: "Act", onPress: add }, { label: "Wait", disabled: true, onPress: add }, { label: "Leave", onPress: add }]}'),
  screenImmersive: bars("immersive"), screenOverlayBars: bars("overlayBars"), screenOverlay: bars("overlay={<Text>Over</Text>}"),
  screenTitlePress: bars("onTitlePress={add}"), screenTitleIcon: bars("titleIcon={settings}"), screenHeader: bars("header={<Text>Pinned</Text>}"),
  screenScrolls: "<Screen><Stack gap={400}><Text>1</Text><Text>2</Text><Text>3</Text><Text>4</Text><Text>5</Text></Stack></Screen>",
  screenScrollBar: '<Screen scrollBar="auto"><Stack gap={400}><Text>1</Text><Text>2</Text><Text>3</Text><Text>4</Text><Text>5</Text></Stack></Screen>',
  list: "<List items={items} keyExtractor={item => item} renderItem={item => <Text>{item}</Text>} />",
  listRows: '<List items={items} gap={30} keyExtractor={item => item} renderItem={item => <Row title={item} subtitle="Below" onPress={() => add(item)} />} />',
  listStacks: '<List items={items} keyExtractor={item => item} renderItem={item => <Stack axis="horizontal" gap={20}><Text maxLines={1}>{item}</Text><Button onPress={() => add(item)}>Go</Button></Stack>} />',
  reorderList: "<ReorderList items={items.slice(0, 5)} keyExtractor={item => item} getLabel={item => item} onChange={add} />",
  playing: player(""), playingImage: player('image="https://ink.invalid/a.jpg" preloadImages={["https://ink.invalid/b.jpg"]}'),
  playingPress: player("onTitlePress={add}"), playingProgress: player("progress={false}"), playingLabels: player('progress={{ startLabel: "Start", endLabel: "End" }}'),
  playingSkip: player('previous={{ kind: "skip", seconds: 10 }} next={{ kind: "skip", seconds: 30, onLongPress: add }}'),
  playingActions: player('actions={[{ icon: settings, onPress: add }, { label: "1x", selected: true, onPress: add }]}'),
  conversation: `<ConversationScreen title="Chat" messages={messages} draft="" onDraftChange={add} onSend={add} />`,
  playingNext: "<PlayingNext />",
  messageImage: '<Message text="Look" timestamp={0} image={{ src: "https://ink.invalid/a.gif", width: 200, height: 100 }} />',
  message: "<Message {...messages[0]} />", messageOutgoing: '<Message text="Sent" timestamp={0} outgoing status="failed" onRetry={add} />',
  confirmation: '<Confirmation title="Delete" confirmLabel="Delete" onConfirm={add}>Sure?</Confirmation>',
  errorState: '<Screen><ErrorState message="Failed" onRetry={add} /></Screen>', loadingState: "<Screen><LoadingState /></Screen>",
  emptyState: '<Screen><EmptyState title="Nothing" description="Yet" action={{ label: "Act", onPress: add }} /></Screen>',
  settingsChoices: '<SettingsChoices value="a" onChange={add} options={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} />',
  linkPreview: '<LinkPreview url="https://ink.invalid" title="A page" />',
  // Elements that only Ink's other packages make.
  pitch: '{createElement("PitchIndicator", { cents: 12 })}', capture: '{createElement("CaptureReadout", { controller: 3, kind: "recorder" })}',
  barcode: '{createElement("Barcode", { value: "12345678", format: "qr", size: 300 })}',
  camera: '{createElement("CameraPreview", { controller: 3, kind: "photo" })}', map: '{createElement("MapView", { controller: 3 })}',
  video: '{createElement("PlayingLayout", { hideControls: false, bleed: true }, createElement("VideoView", { controller: 3, loading: true }), createElement("PlayingProgress", { clock: 3, position: 5000, duration: 60000, showTimes: true, onSeek: add }))}',
  playingLayout: '{createElement("PlayingLayout", { hideControls: false }, createElement("VideoView", { controller: 3 }), createElement("Text", null, "Actions"))}',
  mediaPicker: '{createElement("MediaPickerScreen", { title: "Pick", rightIcon: settings, onRightPress: add }, createElement("MediaGridRow", null, createElement("MediaCell", { src: "ink-media://1", selected: true, dimmed: true, checkIcon: settings, videoIcon: settings, onPress: add })))}',
  // Names that the program does not write out.
  parsed: `<Text {...JSON.parse('{"size":18,"maxLines":1,"letterSpacing":0.1,"onPress":null}')}>${words}</Text>`,
  computed: `<Text {...Object.fromEntries([["max" + "Lines", 1], ["line" + "Height", 2]])}>${words}</Text>`,
  assigned: "<Assigned />", cloned: `{cloneElement(<Text>${words}</Text>, JSON.parse('{"maxLines":1}'))}`,
  rest: `<Rest {...JSON.parse('{"weight":"light"}')}>${words}</Rest>`,
};

const root = resolve(import.meta.dir, "../.."), output = resolve(root, ".test-output/leave-out");
const compiler = resolve(root, "target/ink-dev/ink-compiler");
if (await Bun.spawn(["cargo", "build", "--profile", "ink-dev", "-p", "ink-compiler"], { cwd: root, stdout: "inherit", stderr: "inherit" }).exited) process.exit(1);
await rm(output, { recursive: true, force: true });
const names = Object.keys(views);
let next = 0;
await Promise.all(Array.from({ length: processors }, async () => {
  while (next < names.length) {
    const name = names[next++], view = views[name], directory = resolve(output, name);
    const used = [...new Set(view.match(/<[A-Z]\w+/g)?.map(tag => tag.slice(1)))], whole = screens.has(used[0]) || /Playing|Picker/.test(view);
    const local = used.filter(tag => ["Assigned", "Rest", "PlayingNext"].includes(tag));
    const imports = new Set([...used.filter(tag => !local.includes(tag)), "Text", ...local.includes("PlayingNext") ? ["PlayingScreen"] : [], ...whole ? [] : ["Stack"]]);
    await mkdir(resolve(directory, "app"), { recursive: true });
    await mkdir(resolve(directory, "node_modules"));
    await symlink(resolve(root, "packages/ink"), resolve(directory, "node_modules/ink"));
    await symlink(dirname(Bun.resolveSync("react/package.json", resolve(root, "packages/ink"))), resolve(directory, "node_modules/react"));
    await Bun.write(resolve(directory, "ink.toml"), 'name = "Leave out"\npackage = "dev.ink.leaveout"\n');
    await Bun.write(resolve(directory, "package.json"), '{ "name": "leave-out", "private": true, "dependencies": { "ink": "workspace:*", "react": "19.2.8" } }\n');
    // Types are not what this tests, and checking them would take most of the time.
    await Bun.write(resolve(directory, "tsconfig.json"), '{ "compilerOptions": { "noCheck": true, "noResolve": true, "types": [], "jsx": "react-jsx", "module": "ESNext", "moduleResolution": "bundler", "target": "ES2022", "noEmit": true, "skipLibCheck": true } }\n');
    await Bun.write(resolve(directory, "app/index.tsx"), `import { cloneElement, createElement, useState } from "react";
import { ${[...imports].join(", ")} } from "ink";
import { onNativeMessage } from "ink/native";
${/\bsettings\b/.test(view) ? 'import { settings } from "ink/icons";\n' : ""}
const items = Array.from({ length: 40 }, (_, index) => "Item " + index);
const messages = [{ id: "1", text: "Hello", timestamp: 0, author: "Someone" }, { id: "2", text: "Sent", timestamp: 0, outgoing: true, status: "read" }];
const calls = [];
const playback = { state: { position: 10, duration: 100, playWhenReady: false }, toggle: () => add("toggle"), seek: () => add("seek"), previous: () => add("previous"), next: () => add("next") };
function add(...values) { calls.push(values.map(value => typeof value === "object" ? JSON.stringify(value) : String(value)).join(" ")); }
onNativeMessage("test", () => { setTimeout(() => setTimeout(() => __inkPost({ type: "settled", calls: calls.splice(0) }), 0), 0); });
${local.includes("Assigned") ? `function Assigned() { const props = {}; for (const [name, value] of JSON.parse('[["size",18],["maxLines",1]]')) props[name] = value; return <Text {...props}>${words}</Text>; }` : ""}
${local.includes("Rest") ? "function Rest({ children, ...rest }) { return <Text {...rest}>{children}</Text>; }" : ""}
${local.includes("PlayingNext") ? `function PlayingNext() { const [track, setTrack] = useState(0); return ${player("image={`https://ink.invalid/${track}.jpg`} onTitlePress={() => setTrack(track + 1)}")}; }` : ""}
export default function App() { return ${whole ? view.replace(/^\{(.*)\}$/, "$1") : `<Stack>${view}</Stack>`}; }
`);
    await withTurn(async () => {
      const child = Bun.spawn([compiler, "native", resolve(directory, "ink.toml")], { cwd: root, stdout: "pipe", stderr: "pipe" });
      if (await child.exited) throw new Error(`${name}: ${await new Response(child.stderr).text()}`);
    });
  }
}));
console.log(`${names.length} apps`);

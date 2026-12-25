import { TZDate, tzOffset } from "@date-fns/tz";
import { addHours, format, intlFormat, intlFormatDistance } from "date-fns";
import dayjs from "dayjs";
import timezone from "dayjs/plugin/timezone";
import utc from "dayjs/plugin/utc";
import { DateTime as EffectDateTime, Option } from "effect";
import { DateTime, IANAZone, Info } from "luxon";

dayjs.extend(utc);
dayjs.extend(timezone);

const london = { zone: "Europe/London" };
const time = DateTime.fromISO("2026-05-01T14:05:09", london);

export const checks = {
  luxonZones: () => [time.toUTC(), time.setZone("America/New_York"), time.setZone("Asia/Kolkata")].map(each => each.toISO()),
  // The clocks go forward at 01:00 UTC on 29 March and back at 01:00 UTC on 25 October.
  luxonSummerTime: () => [
    DateTime.fromISO("2026-03-29T00:30", london).plus({ hours: 1 }).toISO(),
    DateTime.fromISO("2026-10-25T00:30", london).plus({ hours: 2 }).toISO(),
    time.isInDST, time.minus({ months: 4 }).isInDST,
  ],
  luxonUnknownZone: () => [IANAZone.isValidZone("Nowhere/Here"), DateTime.fromISO("2026-05-01", { zone: "Nowhere/Here" }).isValid],
  luxonLanguages: () => [
    time.setLocale("fr").toLocaleString(DateTime.DATE_FULL), time.setLocale("de").toLocaleString(DateTime.DATE_FULL),
    time.toFormat("cccc d LLLL yyyy, HH:mm", { locale: "es" }), Info.months("long", { locale: "fr" })[1],
  ],
  luxonParsing: () => DateTime.fromFormat("14 février 2026", "d LLLL yyyy", { locale: "fr", zone: "utc" }).toISODate(),
  luxonRelative: () => [time.plus({ days: 2 }).toRelative({ base: time }), time.minus({ hours: 3 }).toRelative({ base: time, locale: "de" })],
  dayjsZones: () => [
    dayjs.tz("2026-05-01 14:05", "Europe/London").toISOString(),
    dayjs.utc("2026-05-01T13:05:00Z").tz("America/New_York").format("YYYY-MM-DD HH:mm Z"),
    dayjs.utc("2026-12-25T01:00:00Z").tz("Europe/London").format("YYYY-MM-DD HH:mm Z"),
  ],
  dateFnsZones: () => {
    const start = new TZDate(2026, 2, 29, 0, 30, "Europe/London");
    return [format(start, "yyyy-MM-dd HH:mm xxx"), format(addHours(start, 1), "yyyy-MM-dd HH:mm xxx"), tzOffset("Asia/Kolkata", start)];
  },
  dateFnsLanguages: () => [
    intlFormat(new Date("2026-05-01T13:05:09Z"), { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" }, { locale: "de" }),
    intlFormatDistance(new Date("2026-05-01T16:05:09Z"), new Date("2026-05-01T13:05:09Z"), { locale: "en" }),
  ],
  effectZones: () => {
    const zoned = EffectDateTime.makeZonedUnsafe("2026-05-01T13:05:09Z", { timeZone: "America/New_York" });
    return [
      EffectDateTime.formatIsoZoned(zoned), EffectDateTime.toParts(zoned).hour,
      EffectDateTime.format(zoned, { locale: "en-GB", dateStyle: "medium" }), EffectDateTime.format(zoned, { locale: "en-GB", timeStyle: "short" }),
      Option.isNone(EffectDateTime.zoneMakeNamed("Nowhere/Here")),
    ];
  },
};
